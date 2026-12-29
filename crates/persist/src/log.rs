//! 명령 로그(persistence.md §3).
//!
//! 파일은 매직 8바이트 뒤에 헤더 틀 하나, 그 뒤에 레코드 틀이 이어진다. 매직은 `LIMIT`이 있으면 `STLOG2`,
//! 없으면 `STLOG1`로 시작한다. 레코드는 셋이다.
//!
//! | 종류 | 본문 | 언제 |
//! |---|---|---|
//! | `COMMANDS`(1) | 틱, 명령 목록 | 명령이 있는 틱만. 그 틱의 `step` **전에** |
//! | `HASH`(2) | 틱, 상태 해시 | `hash_interval`틱마다 |
//! | `LIMIT`(3) | 틱, 판의 제한 시간 | 첫 틱을 돌리기 전에 한 번. 호스트가 판을 끝내면 그 틱으로 한 번 더 |

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sim::{Command, Decoder, Encoder, Hash};

use crate::dir::sync_parent;
use crate::error::PersistError;
use crate::frame;

/// 명령 로그 파일의 맨 앞 8바이트. 새 로그는 이것으로 만든다.
const MAGIC: &[u8; 8] = b"STLOG1\n\0";
/// `LIMIT` 레코드가 있는 로그의 맨 앞 8바이트. [`MAGIC`]과 숫자 하나만 다르다.
///
/// `LIMIT`을 모르는 앞의 빌드는 그 레코드를 망가진 것으로 보고, 뒤에 레코드가 얼마 없으면 크래시의 흔적으로 여겨
/// 거기서부터 잘라 낸다. 머리가 다르면 아무것도 쓰기 전에 거부한다.
const MAGIC_WITH_LIMIT: &[u8; 8] = b"STLOG2\n\0";
/// 두 머리에서 다른 숫자의 자리.
const DIGIT_AT: usize = 5;

/// 헤더 본문의 가장 긴 길이(64KiB). 방 이름과 시나리오 이름이 몇백 바이트를 넘을 일이 없어
/// 넉넉하다. 이 상한이 있어 [`read_header`]가 로그의 앞부분만 읽을 수 있다.
pub const MAX_HEADER_LEN: usize = 64 << 10;

/// `COMMANDS` 레코드의 종류 번호.
pub(crate) const COMMANDS: u8 = 1;
/// `HASH` 레코드의 종류 번호.
const HASH: u8 = 2;
/// `LIMIT` 레코드의 종류 번호.
const LIMIT: u8 = 3;

/// 로그가 무엇의 기록인가. 같은 규칙 코드, 같은 데이터, 같은 시드로만 다시 돌릴 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// 로그를 쓴 규칙 코드의 번호([`sim::SIM_VERSION`]).
    pub sim_version: u32,
    /// 방의 이름.
    pub match_id: String,
    /// 시나리오의 이름.
    pub scenario: String,
    /// 방의 시드.
    pub seed: u64,
    /// 세계의 데이터 해시.
    pub data_hash: Hash,
}

impl Header {
    fn encode(&self) -> Vec<u8> {
        let Header {
            sim_version,
            match_id,
            scenario,
            seed,
            data_hash,
        } = self;
        let mut e = Encoder::new();
        e.u32(*sim_version);
        e.str(match_id);
        e.str(scenario);
        e.u64(*seed);
        e.hash(data_hash);
        e.into_bytes()
    }

    /// 새 로그 파일의 전부: 매직과 헤더의 틀.
    fn new_file(&self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        frame::append(&mut bytes, &self.encode());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Header> {
        let mut d = Decoder::new(bytes);
        let header = Header {
            sim_version: d.u32().ok()?,
            match_id: d.str().ok()?,
            scenario: d.str().ok()?,
            seed: d.u64().ok()?,
            data_hash: d.hash().ok()?,
        };
        d.finish().ok()?;
        Some(header)
    }
}

/// 로그의 레코드 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// 한 틱의 명령. 그 틱의 `step`에 넣은 순서 그대로다.
    Commands {
        /// 명령을 적용한 틱.
        tick: u64,
        /// 명령.
        commands: Vec<Command>,
    },
    /// 한 틱이 끝난 뒤의 상태 해시.
    Hash {
        /// 틱.
        tick: u64,
        /// 상태 해시.
        hash: Hash,
    },
    /// 이 판의 실제 제한 시간. 호스트가 고를 수 있어 헤더의 데이터 해시에는 들지 않는다.
    ///
    /// 제한 시간이 이 레코드의 틱과 같으면 호스트가 그 틱에서 판을 끝낸 것이다. 그런 것은 처음에 적은 것 뒤에 하나
    /// 더 온다.
    Limit {
        /// 적을 때의 틱. 새 판이면 0이고, 이 레코드가 없던 옛 판이면 이어 돌리기 시작한 틱이다.
        tick: u64,
        /// 이 틱을 마치면 끝난다. 없으면 제한이 없다.
        limit: Option<u64>,
    },
}

impl Record {
    /// 레코드의 틱.
    pub fn tick(&self) -> u64 {
        match self {
            Record::Commands { tick, .. }
            | Record::Hash { tick, .. }
            | Record::Limit { tick, .. } => *tick,
        }
    }

    /// 오류 문구에 쓰는 종류의 이름.
    pub fn kind(&self) -> &'static str {
        match self {
            Record::Commands { .. } => "COMMANDS",
            Record::Hash { .. } => "HASH",
            Record::Limit { .. } => "LIMIT",
        }
    }

    /// 본문: 종류, 틱, 그리고 종류마다의 내용.
    pub(crate) fn encode(&self) -> Vec<u8> {
        match self {
            Record::Commands { tick, commands } => commands_payload(*tick, commands),
            Record::Hash { tick, hash } => hash_payload(*tick, hash),
            Record::Limit { tick, limit } => limit_payload(*tick, *limit),
        }
    }

    /// 본문을 읽는다. 모양이 틀리거나 남는 바이트가 있으면 `None`이다.
    pub(crate) fn decode(payload: &[u8]) -> Option<Record> {
        let mut d = Decoder::new(payload);
        let kind = d.u8().ok()?;
        let tick = d.u64().ok()?;
        let record = match kind {
            COMMANDS => {
                let count = d.read_len(Command::MIN_BYTES).ok()?;
                let commands = (0..count)
                    .map(|_| Command::decode(&mut d))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Record::Commands { tick, commands }
            }
            HASH => Record::Hash {
                tick,
                hash: d.hash().ok()?,
            },
            LIMIT => Record::Limit {
                tick,
                limit: Some(d.u64().ok()?).filter(|&ticks| ticks != 0),
            },
            _ => return None,
        };
        d.finish().ok()?;
        Some(record)
    }
}

/// `COMMANDS` 레코드의 본문. 명령을 [`Record`]로 옮겨 담지 않고 바로 쓰려고 따로 둔다.
pub(crate) fn commands_payload(tick: u64, commands: &[Command]) -> Vec<u8> {
    let mut e = Encoder::new();
    e.u8(COMMANDS);
    e.u64(tick);
    e.write_len(commands.len());
    for command in commands {
        command.encode(&mut e);
    }
    e.into_bytes()
}

/// `HASH` 레코드의 본문.
fn hash_payload(tick: u64, hash: &Hash) -> Vec<u8> {
    let mut e = Encoder::new();
    e.u8(HASH);
    e.u64(tick);
    e.hash(hash);
    e.into_bytes()
}

/// `LIMIT` 레코드의 본문. 제한이 없으면 0을 적는다.
fn limit_payload(tick: u64, limit: Option<u64>) -> Vec<u8> {
    let mut e = Encoder::new();
    e.u8(LIMIT);
    e.u64(tick);
    e.u64(limit.unwrap_or(0));
    e.into_bytes()
}

/// `bytes`의 맨 앞에서 레코드 하나를 읽어 (레코드, 나머지)를 돌려준다.
fn read_record(bytes: &[u8]) -> Option<(Record, &[u8])> {
    let (payload, rest) = frame::split(bytes)?;
    Some((Record::decode(payload)?, rest))
}

/// 읽어 들인 로그.
#[derive(Debug)]
pub struct LogContents {
    /// 헤더.
    pub header: Header,
    /// 읽힌 레코드. 파일에 적힌 순서.
    pub records: Vec<Record>,
    /// 온전한 앞부분의 길이(바이트). 끝이 잘렸으면 파일보다 짧다.
    pub valid_len: u64,
    /// 그 뒤의 읽히지 않는 끝의 길이(바이트). 0이면 온전하다.
    pub torn_bytes: u64,
    /// 머리가 `LIMIT`이 있는 로그의 것인가.
    pub marked: bool,
}

/// 로그 파일의 헤더만 읽는다. 레코드가 망가진 로그에서도 무엇의 로그인지는 알 수 있다.
///
/// 로그는 끝없이 커질 수 있으므로(persistence.md §8) 파일 전체가 아니라 헤더가 차지할 수
/// 있는 가장 긴 앞부분만 읽는다. 헤더의 본문은 [`MAX_HEADER_LEN`]을 넘을 수 없다: 만들 때
/// ([`CommandLog::create`])도, 읽을 때([`read_log`])도 그보다 긴 헤더를 거부한다. 그래서 이
/// 앞부분만으로 [`read_log`]와 같은 함수로 해석할 수 있고, 오류도 늘 같다.
pub fn read_header(path: &Path) -> Result<Header, PersistError> {
    let io = |e| PersistError::io(path, e);
    let mut bytes = Vec::new();
    // `take`는 읽는 쪽에 상한을 씌운다. 파일이 더 길어도 그만큼에서 멈춘다.
    File::open(path)
        .map_err(io)?
        .take(header_read_limit())
        .read_to_end(&mut bytes)
        .map_err(io)?;
    Ok(split_header(path, &bytes)?.0)
}

/// 레코드가 하나도 없는 새 로그의 모양([`new_log`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewLog {
    /// 헤더까지 다 쓰였다.
    Whole,
    /// 헤더를 쓰다 말았다. 뒤가 잘렸거나, 파일의 길이만 남고 내용이 0이다.
    Torn,
}

/// `path`의 파일에 든 것이 [`CommandLog::create`]가 `header`로 쓰는 것뿐인지 본다. 시드는 달라도 된다.
/// 레코드가 있거나 다른 판의 로그면, 또는 무엇인지 모르면 `None`이다.
///
/// 지워도 잃을 것이 없는 로그를 가려내는 데 쓴다. 그래서 조금이라도 다르면 `None`이다.
pub fn new_log(path: &Path, header: &Header) -> Result<Option<NewLog>, PersistError> {
    let io = |e| PersistError::io(path, e);
    let size = header.new_file().len();
    let mut bytes = Vec::new();
    // 한 바이트 더 읽어, 헤더 뒤에 무엇이 있는지도 본다.
    let limit = u64::try_from(size + 1).expect("헤더는 64KiB 남짓이다");
    File::open(path)
        .map_err(io)?
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() > size {
        return Ok(None);
    }
    // 시드는 파일에 적힌 대로 믿고 나머지를 견준다. 거기까지 쓰이지 않은 바이트는 0으로 본다.
    // 시드 뒤에는 데이터 해시(32)와 체크섬(4)이 있다([`Header::encode`]).
    let mut seed = [0; 8];
    let seed_at = size - 4 - 32 - seed.len();
    for (to, from) in seed.iter_mut().zip(bytes.iter().skip(seed_at)) {
        *to = *from;
    }
    let seed = u64::from_le_bytes(seed);
    let want = Header {
        seed,
        ..header.clone()
    }
    .new_file();
    if bytes == want {
        return Ok(Some(NewLog::Whole));
    }
    let zeros = bytes.iter().rev().take_while(|&&b| b == 0).count();
    let written = &bytes[..bytes.len() - zeros];
    Ok(want.starts_with(written).then_some(NewLog::Torn))
}

/// [`read_header`]가 읽는 앞부분의 길이: 매직, 틀의 길이 칸, 가장 긴 본문, 체크섬.
fn header_read_limit() -> u64 {
    let len = MAGIC.len() + 4 + MAX_HEADER_LEN + 4;
    u64::try_from(len).expect("64KiB 남짓은 u64에 들어간다")
}

/// 매직과 헤더를 읽고, 헤더와 그 뒤(레코드들)를 돌려준다.
///
/// 돌려주는 "그 뒤"는 `bytes`의 일부를 빌린 것이다. 수명 `'a`는 그 빌림이 `bytes`보다
/// 오래 살 수 없다는 표시다.
fn split_header<'a>(path: &Path, bytes: &'a [u8]) -> Result<(Header, &'a [u8]), PersistError> {
    let known = [MAGIC, MAGIC_WITH_LIMIT];
    let rest = known.iter().find_map(|m| bytes.strip_prefix(m.as_slice()));
    let rest = rest.ok_or_else(|| {
        // 숫자만 모르는 것이면 우리보다 새 빌드가 쓴 로그다.
        let mut ours = *MAGIC;
        let digit = bytes.get(DIGIT_AT).filter(|d| d.is_ascii_digit());
        ours[DIGIT_AT] = *digit.unwrap_or(&0);
        match bytes.starts_with(&ours) {
            true => PersistError::NewerLog(path.to_path_buf()),
            false => PersistError::NotALog(path.to_path_buf()),
        }
    })?;
    frame::split(rest)
        .filter(|(payload, _)| payload.len() <= MAX_HEADER_LEN)
        .and_then(|(payload, rest)| Some((Header::decode(payload)?, rest)))
        .ok_or_else(|| PersistError::CorruptHeader(path.to_path_buf()))
}

/// 로그 파일을 읽는다.
///
/// 크래시는 로그의 끝을 망가뜨릴 수 있다. 그러면 거기서 읽기를 멈추고, 온전한 앞부분의
/// 길이를 [`LogContents::valid_len`]에 적는다. 그 밖의 곳이 망가졌으면 오류다. 거기서
/// 자르면 그 뒤의 멀쩡한 레코드를 말없이 버리게 되기 때문이다(`is_torn_tail`).
pub fn read_log(path: &Path) -> Result<LogContents, PersistError> {
    let bytes = fs::read(path).map_err(|e| PersistError::io(path, e))?;
    let (header, mut rest) = split_header(path, &bytes)?;
    // 구버전 명령의 본문은 현재 인코딩으로 읽을 수 없다. open이 정상 레코드를
    // 잘린 꼬리로 처리해 버리기 전에 거부한다. 헤더만 읽는 read_header는 허용한다.
    if header.sim_version != sim::SIM_VERSION {
        return Err(PersistError::SimVersion {
            log: header.sim_version,
            build: sim::SIM_VERSION,
        });
    }
    let mut records = Vec::new();
    while !rest.is_empty() {
        let Some((record, next)) = read_record(rest) else {
            if !is_torn_tail(rest) {
                return Err(PersistError::CorruptRecord {
                    path: path.to_path_buf(),
                    offset: bytes.len() - rest.len(),
                });
            }
            break;
        };
        records.push(record);
        rest = next;
    }
    let length = |bytes: usize| u64::try_from(bytes).expect("파일 길이는 u64에 들어간다");
    Ok(LogContents {
        header,
        records,
        valid_len: length(bytes.len() - rest.len()),
        torn_bytes: length(rest.len()),
        marked: bytes.starts_with(MAGIC_WITH_LIMIT),
    })
}

/// `bytes`(레코드가 읽히지 않는 곳에서 시작한다)가 크래시가 남긴 로그의 끝인가.
///
/// 방은 `HASH` 레코드를 쓴 직후 로그를 `fsync`하고, 그것이 끝나야 다음 레코드를 쓴다.
/// 그래서 "`HASH` 뒤에 또 레코드"가 읽힌다면 그 `HASH`와 그 앞은 디스크에 있던 것이고,
/// 망가진 곳은 크래시의 흔적이 아니다. 그런 짝이 없으면 크래시가 남길 수 있는 모양이다:
/// 쓰던 레코드, 순서 없이 내려 쓴 페이지(마지막 `HASH`만 닿고 앞의 것은 닿지 않은 경우),
/// 파일 시스템이 자리만 잡고 채우지 않은 0.
///
/// 망가진 곳 뒤의 모든 바이트 위치에서 레코드를 읽어 본다. 느리지만 복구 때 한 번뿐이다.
fn is_torn_tail(bytes: &[u8]) -> bool {
    let mut hash_seen = false;
    let mut at = 1;
    while at < bytes.len() {
        let Some((record, rest)) = read_record(&bytes[at..]) else {
            at += 1;
            continue;
        };
        if hash_seen {
            return false;
        }
        hash_seen = matches!(record, Record::Hash { .. });
        at = bytes.len() - rest.len();
    }
    true
}

/// 덧붙여 쓰는 명령 로그.
#[derive(Debug)]
pub struct CommandLog {
    file: File,
    path: PathBuf,
    /// 레코드를 틀에 넣을 때 다시 쓰는 버퍼.
    buffer: Vec<u8>,
    /// 머리가 [`MAGIC_WITH_LIMIT`]인가.
    marked: bool,
}

/// [`CommandLog::open`]의 결과: 이어 쓸 로그와, 이미 있던 내용.
#[derive(Debug)]
pub struct OpenedLog {
    /// 이어 쓸 로그.
    pub log: CommandLog,
    /// 헤더.
    pub header: Header,
    /// 이미 있던 레코드.
    pub records: Vec<Record>,
    /// 망가진 끝에서 잘라 낸 바이트 수. 0이면 자르지 않았다.
    pub torn_bytes: u64,
}

impl CommandLog {
    /// 새 로그를 만든다. 파일이 이미 있으면 실패한다. 파일의 내용과 이름이 모두 디스크에 닿은 뒤에
    /// 돌아온다.
    /// 헤더의 본문이 [`MAX_HEADER_LEN`]보다 길면(방 이름이나 시나리오 이름이 터무니없이
    /// 길면) 파일을 만들지 않고 거부한다.
    pub fn create(path: &Path, header: &Header) -> Result<CommandLog, PersistError> {
        if header.encode().len() > MAX_HEADER_LEN {
            return Err(PersistError::HeaderTooLarge(path.to_path_buf()));
        }
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| PersistError::io(path, e))?;
        let mut log = CommandLog {
            file,
            path: path.to_path_buf(),
            buffer: Vec::new(),
            marked: false,
        };
        log.file
            .write_all(&header.new_file())
            .map_err(|e| PersistError::io(path, e))?;
        log.sync()?;
        sync_parent(path)?;
        Ok(log)
    }

    /// 있는 로그를 읽고, 망가진 끝을 잘라 낸 뒤 이어 쓰게 연다.
    pub fn open(path: &Path) -> Result<OpenedLog, PersistError> {
        let contents = read_log(path)?;
        let io = |e| PersistError::io(path, e);
        let mut file = OpenOptions::new().write(true).open(path).map_err(io)?;
        let size = file.metadata().map_err(io)?.len();
        file.set_len(contents.valid_len).map_err(io)?;
        file.seek(SeekFrom::Start(contents.valid_len)).map_err(io)?;
        Ok(OpenedLog {
            log: CommandLog {
                file,
                path: path.to_path_buf(),
                buffer: Vec::new(),
                marked: contents.marked,
            },
            header: contents.header,
            records: contents.records,
            // 열고 읽는 사이에 다른 프로그램이 파일을 줄였으면 뺄셈이 음수가 된다. 그때는 0이다.
            torn_bytes: size.saturating_sub(contents.valid_len),
        })
    }

    /// 레코드 하나를 덧붙인다. 운영체제에 넘기기까지 하고, 디스크에 닿기를 기다리지는 않는다.
    pub fn append(&mut self, record: &Record) -> Result<(), PersistError> {
        if matches!(record, Record::Limit { .. }) {
            self.mark()?;
        }
        self.append_payload(&record.encode())
    }

    /// 한 틱의 명령을 적는다. 그 틱을 돌리기 **전에** 부른다.
    pub fn append_commands(&mut self, tick: u64, commands: &[Command]) -> Result<(), PersistError> {
        self.append_payload(&commands_payload(tick, commands))
    }

    /// 한 틱이 끝난 뒤의 상태 해시를 적는다.
    pub fn append_hash(&mut self, tick: u64, hash: Hash) -> Result<(), PersistError> {
        self.append_payload(&hash_payload(tick, &hash))
    }

    /// 이 판의 실제 제한 시간을 적는다. 첫 틱을 돌리기 **전에** 부른다. 호스트가 틱 T에서 판을 끝내면 `(T, Some(T))`로
    /// 한 번 더 부른다.
    ///
    /// 그보다 먼저 머리를 바꿔 디스크에 내린다([`CommandLog::mark`]). 도중에 꺼지면 앞의 머리이거나, `LIMIT`이
    /// 아직 없는 새 머리다. 어느 쪽이든 온전한 로그이고, 다음에 이어 돌릴 때 다시 적는다.
    pub fn append_limit(&mut self, tick: u64, limit: Option<u64>) -> Result<(), PersistError> {
        self.mark()?;
        self.append_payload(&limit_payload(tick, limit))
    }

    /// 머리를 `LIMIT`이 있는 로그의 것으로 바꾸고 디스크에 내린다. 숫자 한 바이트만 제자리에서 고친다. 이미 그것이면
    /// 아무것도 하지 않는다.
    pub fn mark(&mut self) -> Result<(), PersistError> {
        if self.marked {
            return Ok(());
        }
        let at = u64::try_from(DIGIT_AT).expect("머리는 8바이트다");
        let digit = &MAGIC_WITH_LIMIT[DIGIT_AT..=DIGIT_AT];
        self.file
            .seek(SeekFrom::Start(at))
            .and_then(|_| self.file.write_all(digit))
            .and_then(|()| self.file.sync_all())
            .and_then(|()| self.file.seek(SeekFrom::End(0)))
            .map_err(|e| PersistError::io(&self.path, e))?;
        self.marked = true;
        Ok(())
    }

    /// 레코드를 모두 지우고 `header`만 남긴다. `header`는 이 로그의 것이다. 한 틱도 돌지 않은 판에만 쓴다.
    pub fn clear(&mut self, header: &Header) -> Result<(), PersistError> {
        let len = u64::try_from(header.new_file().len()).expect("헤더는 64KiB 남짓이다");
        self.file
            .set_len(len)
            .and_then(|()| self.file.seek(SeekFrom::Start(len)))
            .map_err(|e| PersistError::io(&self.path, e))?;
        self.sync()
    }

    fn append_payload(&mut self, payload: &[u8]) -> Result<(), PersistError> {
        if payload.len() > frame::MAX_PAYLOAD {
            // 읽을 때 망가진 레코드로 볼 것이다. 그런 기록을 남기느니 쓰지 못했다고 알린다.
            return Err(PersistError::io(&self.path, ErrorKind::FileTooLarge.into()));
        }
        self.buffer.clear();
        frame::append(&mut self.buffer, payload);
        // `self.file`은 고치며, `self.buffer`는 읽으며 빌린다. 서로 다른 필드라 함께 빌릴 수 있다.
        self.file
            .write_all(&self.buffer)
            .map_err(|e| PersistError::io(&self.path, e))
    }

    /// 쓴 것이 디스크에 닿을 때까지 기다린다(`fsync`).
    pub fn sync(&mut self) -> Result<(), PersistError> {
        self.file
            .sync_all()
            .map_err(|e| PersistError::io(&self.path, e))
    }
}
