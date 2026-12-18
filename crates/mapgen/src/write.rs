//! 맵과 시나리오를 데이터 디렉토리에 안전하게 쓴다.
//!
//! 지키는 것:
//!
//! - **손으로 쓴 파일은 덮어쓰지 않는다.** 무엇이든 만들거나 쓰기 전에 두 파일을 모두 보고,
//!   생성기가 쓴 표시([`GENERATED_MARK`])가 없는 파일이 하나라도 있으면 거부한다.
//! - **서버가 읽지 못하는 것은 쓰지 않는다.** 다 만든 글을 임시 디렉토리에 규칙과 함께 놓고
//!   서버의 로더([`data::load`])로 읽어 본 뒤에야 데이터 디렉토리에 손을 댄다.
//! - **파일이 없거나 반쯤 쓰인 순간이 없다.** 새 글은 자리 옆의 새 파일에 다 써서 디스크에
//!   내린 뒤 이름을 바꿔 덮는다.
//! - **옛 맵과 새 시나리오, 새 맵과 옛 시나리오가 짝을 이루지 않는다.** 옛 맵의 사본을 먼저
//!   디스크에 내려 두고, 시나리오를 넣다가 실패하면 그 사본으로 맵을 되돌린다(옛 맵이
//!   없었으면 새 맵을 지운다). 되돌리기마저 실패하면 사본을 오류가 알리는 이름으로 남기고
//!   새 맵을 지운다.
//! - **단계마다 디렉토리의 항목을 디스크에 내린 뒤 다음 단계로 간다.** 그래서 도중에 꺼져도
//!   잘해야 "새 맵과 옛 시나리오"가 두 이름 바꾸기 사이에만 생길 수 있고, 그때도 사본
//!   (`maps/.<이름>.yaml.*.tmp.old`)에 옛 맵이 있다. 사본은 시나리오의 이름 바꾸기가 디스크에
//!   내려진 뒤에 지운다.
//!
//! 테스트는 [`Disk`]를 바꿔 끼워 단계 하나를 실패시키거나 단계의 순서를 지켜본다.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use data::LoadError;

use crate::map::Map;
use crate::yaml::GENERATED_MARK;

/// 맵과 시나리오 말고 서버가 데이터 디렉토리에서 읽는 파일들.
const RULE_FILES: [&str; 3] = ["rules.yaml", "units.yaml", "commanders.yaml"];

/// 쓰기가 실패한 까닭.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// 데이터 디렉토리의 이름이 파일의 첫 줄(YAML 주석)에 들어갈 수 없다.
    #[error(
        "the data directory {0:?} cannot go in the files' first line; choose one without line breaks or characters YAML cannot read"
    )]
    BadDirectory(PathBuf),
    /// 손으로 쓴 파일이 그 자리에 있다.
    #[error(
        "{0} was not written by sandtable-mapgen; refusing to overwrite it (choose another --name)"
    )]
    NotGenerated(PathBuf),
    /// 다 만든 맵과 시나리오를 서버의 로더가 거부한다.
    #[error("the server cannot read this map, so nothing was written: {0}")]
    Unreadable(String),
    /// 파일 시스템의 오류.
    #[error("{}: {source}", path.display())]
    Io {
        /// 다루던 파일이나 디렉토리.
        path: PathBuf,
        /// 운영체제가 알린 오류.
        source: io::Error,
    },
    /// 임시 파일의 이름을 정하지 못했다.
    #[error("no free temporary name next to {}", .0.display())]
    NoTemporaryName(PathBuf),
    /// 시나리오를 넣지 못했고, 옛 맵을 되돌리지도 못해 사본으로 남겼다.
    #[error("{cause}; the old map could not be put back and is kept at {}: {error}", backup.display())]
    OldMapKept {
        /// 처음의 실패.
        cause: Box<WriteError>,
        /// 옛 맵의 사본.
        backup: PathBuf,
        /// 되돌리기의 오류.
        error: io::Error,
    },
    /// 시나리오를 넣지 못했고, 옛 시나리오와 맞지 않는 새 맵을 지우지도 못했다.
    #[error("{cause}; the new map at {} does not match the scenario and could not be removed: {error}", map.display())]
    NewMapLeft {
        /// 처음의 실패.
        cause: Box<WriteError>,
        /// 남은 새 맵.
        map: PathBuf,
        /// 지우기의 오류.
        error: io::Error,
    },
    /// 두 파일은 자리에 있지만, 시나리오의 이름 바꾸기를 디스크에 내렸는지 모른다.
    #[error("the new files are in place but may not be on disk yet: {error}{}", kept_note(.backup))]
    NotFlushed {
        /// 디렉토리를 디스크에 내리지 못한 오류.
        error: io::Error,
        /// 남겨 둔 옛 맵의 사본.
        backup: Option<PathBuf>,
    },
}

fn kept_note(backup: &Option<PathBuf>) -> String {
    match backup {
        Some(path) => format!("; the old map is kept at {}", path.display()),
        None => String::new(),
    }
}

/// `path`를 다루다 난 오류를 [`WriteError::Io`]로 바꾸는 함수. `map_err(io(&path))`로 쓴다.
fn io(path: &Path) -> impl FnOnce(io::Error) -> WriteError + '_ {
    move |source| WriteError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// 쓰기의 단계 가운데 테스트가 바꿔 끼우는 것. 메서드마다 실제로 하는 기본 구현이 있어서,
/// 테스트는 바꾸고 싶은 것만 다시 구현한다. 보통은 [`RealDisk`]를 쓴다.
pub trait Disk {
    /// 파일의 정보(권한)를 읽는다. 두 파일을 확인할 때 한 번씩만 부른다.
    fn metadata(&mut self, path: &Path) -> io::Result<fs::Metadata> {
        fs::metadata(path)
    }
    /// 파일의 내용을 디스크에 내린다.
    fn sync_file(&mut self, file: &File, _path: &Path) -> io::Result<()> {
        file.sync_all()
    }
    /// 이름을 바꿔 `to`를 덮는다.
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
    /// 디렉토리의 항목(이름 바꾸기 따위)을 디스크에 내린다.
    fn sync_dir(&mut self, dir: &Path) -> io::Result<()> {
        sync_dir(dir)
    }
}

/// 실제로 쓰는 [`Disk`].
pub struct RealDisk;

impl Disk for RealDisk {}

/// 디렉토리를 열어 디스크에 내린다. 그럴 수 없는 파일 시스템이면 그냥 둔다.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    if cfg!(windows) {
        // 윈도우에서 디렉토리는 읽기 전용으로만 열리고, 그런 핸들은 내릴 수 없다.
        return Ok(());
    }
    match File::open(dir)?.sync_all() {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        other => other,
    }
}

/// `r`이 YAML 주석 한 줄 안에 들어갈 수 없는가: 줄바꿈이거나, YAML이 읽지 않는 글자.
/// NEL, LS, PS는 YAML 1.1(옛 Go 로더)이 줄바꿈으로 친다. 러스트 로더(YAML 1.2)는 아니지만,
/// 두 로더가 모두 읽게 거부한다.
pub fn breaks_comment(r: char) -> bool {
    match r {
        '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => true,
        '\t'
        | ' '..='~'
        | '\u{a0}'..='\u{d7ff}'
        | '\u{e000}'..='\u{fffd}'
        | '\u{10000}'..='\u{10ffff}' => false,
        _ => true,
    }
}

/// 쓸 파일 하나.
struct Target {
    path: PathBuf,
    text: String,
    /// 그 자리에 이미 있던 파일(생성기가 쓴 것).
    old: Option<OldFile>,
}

struct OldFile {
    permissions: Permissions,
    contents: Vec<u8>,
}

/// 끝날 때 지울 파일들: 이름을 바꾸지 못한 새 파일과 옛 맵의 사본. 오류로 일찍 돌아가도
/// `Drop`이 지운다(옛 Go의 `defer`와 같은 일).
struct Leftovers(Vec<PathBuf>);

impl Leftovers {
    /// `path`는 지우지 않고 남긴다(옛 맵의 유일한 사본일 때).
    fn keep(&mut self, path: &Path) {
        self.0.retain(|p| p != path);
    }
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        for path in &self.0 {
            // 이름을 바꾼 새 파일은 이미 없다. 지우지 못한 것은 어쩔 수 없다.
            let _ = fs::remove_file(path);
        }
    }
}

/// `map`의 두 파일을 데이터 디렉토리 `dir`에 쓴다([모듈 설명](self)의 약속을 지킨다).
pub fn write(map: &Map, dir: &Path) -> Result<(), WriteError> {
    write_with(map, dir, &mut RealDisk)
}

/// [`write()`]와 같고, 단계 몇 개를 `disk`로 한다(테스트).
pub fn write_with(map: &Map, dir: &Path, disk: &mut impl Disk) -> Result<(), WriteError> {
    // 디렉토리는 첫 줄의 주석에 들어간다. 줄바꿈은 주석을 일찍 끝내고, YAML이 읽지 않는
    // 글자나 UTF-8이 아닌 이름은 파일을 읽을 수 없게 만든다.
    if dir.to_str().is_none_or(|d| d.chars().any(breaks_comment)) {
        return Err(WriteError::BadDirectory(dir.to_path_buf()));
    }
    let file_name = format!("{}.yaml", map.name);
    let mut targets = [
        Target {
            path: dir.join("maps").join(&file_name),
            text: map.map_yaml(dir),
            old: None,
        },
        Target {
            path: dir.join("scenarios").join(&file_name),
            text: map.scenario_yaml(dir),
            old: None,
        },
    ];
    // 무엇이든 건드리기 전에 둘 다 본다. 있던 것은 여기서만 본다: 아래의 단계는 이것을
    // 따르므로, 나중에 다시 본 것과 어긋날 일이 없다.
    for target in &mut targets {
        let contents = match fs::read(&target.path) {
            Ok(contents) => contents,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io(&target.path)(e)),
        };
        if !contents.starts_with(GENERATED_MARK.as_bytes()) {
            return Err(WriteError::NotGenerated(target.path.clone()));
        }
        let permissions = disk
            .metadata(&target.path)
            .map_err(io(&target.path))?
            .permissions();
        target.old = Some(OldFile {
            permissions,
            contents,
        });
    }
    try_loading(map, &targets, dir)?;
    for target in &targets {
        let parent = target.path.parent().expect("파일은 디렉토리 안에 있다");
        fs::create_dir_all(parent).map_err(io(parent))?;
    }

    let mut leftovers = Leftovers(Vec::new());
    // 새 글을 자리 옆의 새 파일에 다 써서 디스크에 내린다. 바꿔 넣는 파일은 옛 권한을 그대로
    // 받고, 새 파일은 0644에서 umask를 뺀 권한이다(옛 Go 생성기의 `os.WriteFile(…, 0644)`처럼).
    let mut fresh = Vec::new();
    for target in &targets {
        let (file, path) = create_temporary(&target.path)?;
        leftovers.0.push(path.clone());
        let permissions = target.old.as_ref().map(|old| &old.permissions);
        fill(disk, file, &path, target.text.as_bytes(), permissions)?;
        fresh.push(path);
    }
    let [map_target, scenario_target] = &targets;
    let (map_path, scenario_path) = (&map_target.path, &scenario_target.path);
    let maps_dir = map_path.parent().expect("파일은 디렉토리 안에 있다");
    let scenarios_dir = scenario_path.parent().expect("파일은 디렉토리 안에 있다");

    // 옛 맵의 사본을 디스크에 내려 둔다. 아직 아무것도 바꾸지 않았다.
    let mut backup = None;
    if let Some(old) = &map_target.old {
        let path = PathBuf::from(format!("{}.old", fresh[0].display()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io(&path))?;
        leftovers.0.push(path.clone());
        fill(disk, file, &path, &old.contents, Some(&old.permissions))?;
        disk.sync_dir(maps_dir).map_err(io(maps_dir))?;
        backup = Some(path);
    }

    // 맵을 바꾸지 못하면 옛 맵이 그대로 있다.
    disk.rename(&fresh[0], map_path).map_err(io(map_path))?;
    // 맵의 이름 바꾸기를 디스크에 내린 뒤에 시나리오를 바꾼다: 옛 맵과 새 시나리오는 없다.
    // 둘 중 하나가 실패하면 맵을 되돌린다.
    let failed = match disk.sync_dir(maps_dir) {
        Err(e) => Some(io(maps_dir)(e)),
        Ok(()) => disk
            .rename(&fresh[1], scenario_path)
            .map_err(io(scenario_path))
            .err(),
    };
    if let Some(cause) = failed {
        return Err(undo_map(
            cause,
            map_path,
            backup.as_deref(),
            &mut leftovers,
            disk,
        ));
    }
    // 시나리오의 이름 바꾸기를 디스크에 내린 뒤에 옛 맵의 사본을 지운다.
    if let Err(error) = disk.sync_dir(scenarios_dir) {
        if let Some(path) = &backup {
            leftovers.keep(path);
        }
        return Err(WriteError::NotFlushed { error, backup });
    }
    Ok(())
}

/// 쓸 글 `targets`를 서버의 로더로 읽어 본다. 로더는 디렉토리를 읽으므로, 데이터 디렉토리
/// `dir`의 규칙과 함께 임시 디렉토리에 놓고 읽는다. 임시 디렉토리는 끝날 때 지워진다.
fn try_loading(map: &Map, targets: &[Target; 2], dir: &Path) -> Result<(), WriteError> {
    let trial = tempfile::tempdir().map_err(io(&std::env::temp_dir()))?;
    let trial = trial.path();
    for file in RULE_FILES {
        let path = dir.join(file);
        let contents = fs::read(&path).map_err(io(&path))?;
        let copy = trial.join(file);
        fs::write(&copy, contents).map_err(io(&copy))?;
    }
    for target in targets {
        let inside = target.path.strip_prefix(dir).expect("dir 안의 파일이다");
        let copy = trial.join(inside);
        let parent = copy.parent().expect("파일은 디렉토리 안에 있다");
        fs::create_dir_all(parent).map_err(io(parent))?;
        fs::write(&copy, &target.text).map_err(io(&copy))?;
    }
    data::load(trial, &map.name).map_err(|error| {
        WriteError::Unreadable(match error {
            // 곧 없어질 임시 디렉토리의 이름은 빼고 알린다.
            LoadError::Parse { path, reason } => {
                let inside = path.strip_prefix(trial).unwrap_or(&path);
                format!("{}: {reason}", inside.display())
            }
            other => other.to_string(),
        })
    })?;
    Ok(())
}

/// 시나리오를 넣지 못했을 때 맵을 되돌린다: 옛 맵의 사본을 새 맵 위로 되돌린다. 옛 맵이
/// 없었거나 되돌리지 못하면(그때 사본은 남긴다) 새 맵을 지운다. 새 맵이 옛 시나리오와 함께
/// 읽히는 일이 없게 하려는 것이다. 돌려주는 오류는 처음의 실패에 뒤처리의 실패를 덧붙인 것이다.
fn undo_map(
    cause: WriteError,
    map_path: &Path,
    backup: Option<&Path>,
    leftovers: &mut Leftovers,
    disk: &mut impl Disk,
) -> WriteError {
    let mut cause = cause;
    if let Some(backup) = backup {
        match disk.rename(backup, map_path) {
            Ok(()) => return cause,
            Err(error) => {
                leftovers.keep(backup); // 옛 맵의 유일한 사본이다
                cause = WriteError::OldMapKept {
                    cause: Box::new(cause),
                    backup: backup.to_path_buf(),
                    error,
                };
            }
        }
    }
    match fs::remove_file(map_path) {
        Ok(()) => cause,
        Err(e) if e.kind() == io::ErrorKind::NotFound => cause,
        Err(error) => WriteError::NewMapLeft {
            cause: Box::new(cause),
            map: map_path.to_path_buf(),
            error,
        },
    }
}

/// `path` 옆에 새 임시 파일을 만든다. 이름은 `.<파일 이름>.<프로세스 번호>.<n>.tmp`이다.
/// 새 파일의 권한은 0644에서 umask를 뺀 것이다(윈도우에서는 기본값).
fn create_temporary(path: &Path) -> Result<(File, PathBuf), WriteError> {
    let dir = path.parent().expect("파일은 디렉토리 안에 있다");
    let base = path
        .file_name()
        .expect("파일에는 이름이 있다")
        .to_string_lossy();
    for n in 0..100 {
        let candidate = dir.join(format!(".{base}.{}.{n}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o644);
        }
        match options.open(&candidate) {
            Ok(file) => return Ok((file, candidate)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(&candidate)(e)),
        }
    }
    Err(WriteError::NoTemporaryName(path.to_path_buf()))
}

/// 막 만든 파일 `file`에 `data`를 쓰고, `permissions`가 있으면 그 권한을 umask와 상관없이
/// 그대로 주고, 디스크에 내린다. 파일은 여기서 닫힌다(값으로 받았으므로 함수가 끝나면 버려진다).
fn fill(
    disk: &mut impl Disk,
    mut file: File,
    path: &Path,
    data: &[u8],
    permissions: Option<&Permissions>,
) -> Result<(), WriteError> {
    file.write_all(data).map_err(io(path))?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions.clone())
            .map_err(io(path))?;
    }
    disk.sync_file(&file, path).map_err(io(path))
}
