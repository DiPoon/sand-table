//! 파일을 쓰는 방식(`src/write.rs`의 약속): 손으로 쓴 파일을 덮어쓰지 않고, 단계마다 디스크에
//! 내리고, 어디서 실패해도 옛 맵과 시나리오가 한 쌍으로 남는다.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use mapgen::earth::{self, Geography};
use mapgen::write::{Disk, write_with};
use mapgen::{GENERATED_MARK, Map, Options, WriteError};

/// 이름이 `pair`인 작은 맵. 시드가 다르면 내용이 다르다.
fn pair(seed: u64) -> Map {
    common::make(&Options {
        seed,
        name: "pair".to_string(),
        land: 60,
        ..Options::default()
    })
}

struct Paths {
    map: PathBuf,
    scenario: PathBuf,
}

fn paths(dir: &Path) -> Paths {
    Paths {
        map: dir.join("maps").join("pair.yaml"),
        scenario: dir.join("scenarios").join("pair.yaml"),
    }
}

/// `dir/maps`의 옛 맵 사본(`*.old`).
fn copies(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir.join("maps"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "old"))
        .collect()
}

/// 두 파일을 한 번 쓰고, 그 내용을 돌려준다.
fn written_once(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    common::copy_rules(dir);
    pair(1).write(dir).unwrap();
    let p = paths(dir);
    (fs::read(&p.map).unwrap(), fs::read(&p.scenario).unwrap())
}

#[test]
fn hand_written_files_are_kept() {
    let map = common::make(&Options {
        name: "mine".to_string(),
        land: 60,
        ..Options::default()
    });
    // maps/와 scenarios/가 아직 없는 데이터 디렉토리.
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    common::copy_rules(dir);
    map.write(dir).unwrap();
    // 자기가 쓴 파일 위에 다시 쓰는 것은 된다.
    map.write(dir).unwrap();
    // 손으로 쓴 시나리오가 있으면 맵을 건드리기 전에 멈춘다.
    let hand = "map: mine\nfactions: []\n";
    let earlier = format!("{GENERATED_MARK} earlier\n");
    fs::write(dir.join("scenarios/mine.yaml"), hand).unwrap();
    fs::write(dir.join("maps/mine.yaml"), &earlier).unwrap();
    let error = map.write(dir).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("was not written by sandtable-mapgen"),
        "{error}"
    );
    assert_eq!(
        fs::read_to_string(dir.join("maps/mine.yaml")).unwrap(),
        earlier
    );
    // 아무것도 만들지 않는다: 없던 maps/도.
    let bare = tempfile::tempdir().unwrap();
    let bare = bare.path();
    fs::create_dir_all(bare.join("scenarios")).unwrap();
    fs::write(bare.join("scenarios/mine.yaml"), hand).unwrap();
    assert!(matches!(map.write(bare), Err(WriteError::NotGenerated(_))));
    assert!(!bare.join("maps").exists(), "made maps/ before refusing");
}

/// 서버의 로더가 읽지 못하는 맵은, 지어낸 것이든 실제 땅의 것이든 쓰지 않는다. 있던 파일은
/// 그대로이고, 새로 만든 파일도 디렉토리도 없다.
#[test]
fn a_map_the_server_cannot_read_is_not_written() {
    let geo = Geography::read(&common::data_dir(), "europe").unwrap();
    let real = earth::generate(&geo, "europe", 1, &common::rules()).unwrap();
    for good in [pair(1), real] {
        let written = tempfile::tempdir().unwrap();
        common::copy_rules(written.path());
        good.write(written.path()).unwrap();
        let bare = tempfile::tempdir().unwrap();
        common::copy_rules(bare.path());

        // 시나리오가 YAML이 아니다.
        let mut not_yaml = good.clone();
        not_yaml.factions[0].key = "north: west".to_string();
        // YAML이지만 로더의 한도를 넘는다.
        let mut too_many = good.clone();
        for n in 0..=sim::Army::MAX_CORPS {
            let mut army = good.armies[0].clone();
            army.key = format!("more{n}");
            too_many.armies.push(army);
        }
        // 맵이 틀렸다.
        let mut no_distance = good.clone();
        no_distance.edges[0].distance = 0;
        let file = Path::new("scenarios").join(format!("{}.yaml", good.name));
        let cases = [
            (not_yaml, format!("{}: ", file.display())),
            (too_many, "armies, more than 9".to_string()),
            (no_distance, "distance".to_string()),
        ];
        for (bad, why) in cases {
            for dir in [written.path(), bare.path()] {
                let before = common::contents(dir);
                let error = bad.write(dir).expect_err(&why).to_string();
                assert!(
                    error.contains("the server cannot read this map") && error.contains(&why),
                    "{why}: {error}"
                );
                assert!(common::contents(dir) == before, "{why}: files changed");
            }
        }
    }
}

/// 서버가 읽을 규칙이 그 디렉토리에 다 있어야 한다.
#[test]
fn the_server_rules_are_needed() {
    let dir = tempfile::tempdir().unwrap();
    common::copy_rules(dir.path());
    let commanders = dir.path().join("commanders.yaml");
    fs::remove_file(&commanders).unwrap();
    let error = pair(1).write(dir.path()).unwrap_err().to_string();
    assert!(error.contains(&commanders.display().to_string()), "{error}");
    assert!(!dir.path().join("maps").exists());
}

/// 단계를 지켜보는 디스크: 무엇을 디스크에 내렸고, 어떤 순서로 이름을 바꾸고 디렉토리를
/// 내렸는지 적는다.
struct Watcher {
    dir: PathBuf,
    old_map: Vec<u8>,
    synced: Vec<PathBuf>,
    steps: Vec<String>,
    problems: Vec<String>,
}

impl Disk for Watcher {
    fn sync_file(&mut self, file: &File, path: &Path) -> io::Result<()> {
        self.synced.push(path.to_path_buf());
        file.sync_all()
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let name = from.file_name().unwrap().to_string_lossy().to_string();
        if !self.synced.iter().any(|p| p == from) {
            self.problems
                .push(format!("{name} is renamed before it is on disk"));
        }
        if !paths(&self.dir).map.exists() {
            self.problems.push(format!("no map as {name} is renamed"));
        }
        match copies(&self.dir).as_slice() {
            [copy] if self.synced.contains(copy) => {
                if fs::read(copy).unwrap() != self.old_map {
                    self.problems
                        .push("the copy is not the old map".to_string());
                }
            }
            other => self
                .problems
                .push(format!("copies on disk as {name} is renamed: {other:?}")),
        }
        let folder = to.parent().unwrap().file_name().unwrap().to_string_lossy();
        self.steps.push(format!("rename {folder}"));
        fs::rename(from, to)
    }

    fn sync_dir(&mut self, dir: &Path) -> io::Result<()> {
        let folder = dir.file_name().unwrap().to_string_lossy();
        self.steps.push(format!("flush {folder}"));
        if copies(&self.dir).len() != 1 {
            self.problems.push(format!(
                "{folder} is flushed after the copy of the old map went"
            ));
        }
        mapgen::write::sync_dir(dir)
    }
}

/// 파일마다 이름을 바꾸기 전에 디스크에 있고, 맵은 한순간도 없지 않고, 무엇이든 바꾸기 전에
/// 옛 맵의 사본이 디스크에 있고, 단계마다 디렉토리를 내린 뒤 다음 단계로 간다. 사본은 마지막
/// 디렉토리를 내린 뒤에 지운다.
#[test]
fn the_steps_go_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (old_map, _) = written_once(dir);
    let mut watcher = Watcher {
        dir: dir.to_path_buf(),
        old_map,
        synced: Vec::new(),
        steps: Vec::new(),
        problems: Vec::new(),
    };
    write_with(&pair(2), dir, &mut watcher).unwrap();
    assert_eq!(watcher.problems, Vec::<String>::new());
    // 사본의 항목, 그다음 이름 바꾸기마다, 다음 단계 전에 디스크에.
    let want = [
        "flush maps",
        "rename maps",
        "flush maps",
        "rename scenarios",
        "flush scenarios",
    ];
    assert_eq!(watcher.steps, want);
    assert!(copies(dir).is_empty(), "the copy of the old map is left");
}

/// 정해진 단계 하나를 실패시키는 디스크.
#[derive(Default)]
struct Failing {
    /// 이 파일로 바꾸는 이름 바꾸기가 실패한다.
    rename_to: Option<PathBuf>,
    /// 사본(`*.old`)을 되돌리는 이름 바꾸기가 실패한다.
    rename_backup: bool,
    /// 맵의 이름을 바꾼 뒤의 디렉토리 내리기가 실패한다.
    flush_after_map: bool,
    /// 두 파일을 확인한 뒤의 정보 읽기가 실패한다(확인은 시나리오가 마지막이다).
    metadata_after: Option<PathBuf>,
    renamed_map: bool,
    checked: bool,
}

impl Disk for Failing {
    fn metadata(&mut self, path: &Path) -> io::Result<fs::Metadata> {
        if self.checked {
            return Err(io::Error::other("stat failed"));
        }
        if self.metadata_after.as_deref() == Some(path) {
            self.checked = true;
        }
        fs::metadata(path)
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if self.rename_to.as_deref() == Some(to) {
            return Err(io::Error::other("held open"));
        }
        if self.rename_backup && from.extension().is_some_and(|e| e == "old") {
            return Err(io::Error::other("held open"));
        }
        self.renamed_map |= to.parent().unwrap().ends_with("maps");
        fs::rename(from, to)
    }

    fn sync_dir(&mut self, dir: &Path) -> io::Result<()> {
        if self.flush_after_map && self.renamed_map {
            return Err(io::Error::other("flush failed"));
        }
        mapgen::write::sync_dir(dir)
    }
}

/// `disk`로 다른 맵을 쓰다 실패하면, 옛 쌍이 그대로이고 남은 파일이 없다.
fn fails_keeping_the_old_pair(disk: &mut Failing, dir: &Path) {
    let before = (
        fs::read(paths(dir).map).unwrap(),
        fs::read(paths(dir).scenario).unwrap(),
    );
    assert!(
        write_with(&pair(2), dir, disk).is_err(),
        "the write succeeded"
    );
    let after = (
        fs::read(paths(dir).map).unwrap(),
        fs::read(paths(dir).scenario).unwrap(),
    );
    assert!(before == after, "the old pair is not as it was");
    for sub in ["maps", "scenarios"] {
        let left: Vec<_> = fs::read_dir(dir.join(sub)).unwrap().collect();
        assert_eq!(left.len(), 1, "left behind in {sub}/");
    }
}

/// 시나리오의 이름을 바꾸지 못하면 옛 맵을 되돌린다.
#[test]
fn a_failed_rename_keeps_the_old_pair() {
    let dir = tempfile::tempdir().unwrap();
    written_once(dir.path());
    let mut disk = Failing {
        rename_to: Some(paths(dir.path()).scenario),
        ..Failing::default()
    };
    fails_keeping_the_old_pair(&mut disk, dir.path());
}

/// 맵의 이름 바꾸기를 디스크에 내리지 못하면 시나리오는 해 보지 않고 옛 쌍을 되돌린다.
#[test]
fn a_failed_flush_keeps_the_old_pair() {
    let dir = tempfile::tempdir().unwrap();
    written_once(dir.path());
    let mut disk = Failing {
        flush_after_map: true,
        ..Failing::default()
    };
    fails_keeping_the_old_pair(&mut disk, dir.path());
}

/// 있던 것은 확인할 때 한 번만 본다. 나중에 다시 보다 실패하는 일이 있어도, 시나리오의 이름
/// 바꾸기마저 실패할 때 옛 맵을 잃지 않는다.
#[test]
fn the_old_map_survives_a_later_metadata_failure() {
    let dir = tempfile::tempdir().unwrap();
    written_once(dir.path());
    let mut disk = Failing {
        rename_to: Some(paths(dir.path()).scenario),
        metadata_after: Some(paths(dir.path()).scenario),
        ..Failing::default()
    };
    fails_keeping_the_old_pair(&mut disk, dir.path());
}

/// 옛 맵을 되돌리지도 못하면 사본의 이름으로 남기고 오류가 그 자리를 알린다. 새 맵은 옛
/// 시나리오와 함께 읽히지 않게 지운다.
#[test]
fn a_failed_put_back_keeps_the_old_map() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (old_map, old_scenario) = written_once(dir);
    let mut disk = Failing {
        rename_to: Some(paths(dir).scenario),
        rename_backup: true,
        ..Failing::default()
    };
    let error = write_with(&pair(2), dir, &mut disk)
        .unwrap_err()
        .to_string();
    let backups = copies(dir);
    assert_eq!(
        backups.len(),
        1,
        "backups of the old map: {backups:?} ({error})"
    );
    assert_eq!(
        fs::read(&backups[0]).unwrap(),
        old_map,
        "the backup is not the old map"
    );
    assert!(error.contains(&backups[0].display().to_string()), "{error}");
    assert!(
        !paths(dir).map.exists(),
        "the new map is left next to the old scenario"
    );
    assert_eq!(fs::read(paths(dir).scenario).unwrap(), old_scenario);
}

/// 시나리오도 그 디렉토리도 쓸 수 없으면(자리에서 바꾸지도, 옆에 새로 만들지도 못한다) 맵도
/// 바꾸지 않는다.
#[cfg(unix)]
#[test]
fn an_unwritable_scenario_keeps_the_old_pair() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (old_map, _) = written_once(dir);
    let scenarios = dir.join("scenarios");
    fs::set_permissions(paths(dir).scenario, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&scenarios, fs::Permissions::from_mode(0o555)).unwrap();
    let result = pair(2).write(dir);
    fs::set_permissions(&scenarios, fs::Permissions::from_mode(0o755)).unwrap();
    if result.is_ok() {
        eprintln!("the directory is writable anyway (running as root?); nothing to check");
        return;
    }
    assert_eq!(
        fs::read(paths(dir).map).unwrap(),
        old_map,
        "the map was replaced"
    );
    assert_eq!(
        fs::read_dir(dir.join("maps")).unwrap().count(),
        1,
        "left behind in maps/"
    );
}

/// 새 파일은 0644에서 umask를 뺀 권한이고(옛 Go 생성기와 같다), 바꿔 넣는 파일은 옛 권한을 그대로
/// 지닌다. umask는 셸로 바꿔서 실행 파일을 돌린다.
#[cfg(unix)]
#[test]
fn written_files_keep_or_follow_permissions() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    common::copy_rules(dir);
    let run = |umask: &str| {
        let status = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "umask {umask} && exec \"$0\" --land 60 --data \"$1\" >/dev/null"
            ))
            .arg(env!("CARGO_BIN_EXE_sandtable-mapgen"))
            .arg(dir)
            .status()
            .unwrap();
        assert!(status.success());
    };
    let p = paths(dir);
    let files = [
        p.map.with_file_name("generated.yaml"),
        p.scenario.with_file_name("generated.yaml"),
    ];
    let modes = || {
        files
            .each_ref()
            .map(|f| fs::metadata(f).unwrap().permissions().mode() & 0o777)
    };
    run("077");
    assert_eq!(modes(), [0o600, 0o600], "new files under umask 077");
    for f in &files {
        fs::remove_file(f).unwrap();
    }
    // 기준이 0644인지 0666인지는 umask 002가 가른다.
    run("002");
    assert_eq!(modes(), [0o644, 0o644], "new files under umask 002");
    for f in &files {
        fs::set_permissions(f, fs::Permissions::from_mode(0o664)).unwrap();
    }
    run("022");
    assert_eq!(
        modes(),
        [0o664, 0o664],
        "replaced files keep their permissions"
    );
}
