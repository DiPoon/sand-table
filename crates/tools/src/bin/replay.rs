//! `sandtable-replay`: 방의 명령 로그를 틱 0부터 다시 돌려, 기록된 해시와 스냅샷을 모두
//! 대조한다(persistence.md §6). 어긋나면 처음 어긋난 틱을 알리고 1로 끝난다.
//!
//! ```sh
//! sandtable-replay --dir var/default
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use persist::LimitFrom;

/// 명령줄 옵션.
#[derive(Debug, Parser)]
#[command(
    name = "sandtable-replay",
    about = "Replays a match from its command log and checks every recorded hash and snapshot"
)]
struct Options {
    /// Data directory
    #[arg(long, default_value = "data")]
    data: PathBuf,
    /// Match directory (contains commands.log)
    #[arg(long, default_value = "var/default")]
    dir: PathBuf,
}

fn main() -> ExitCode {
    let options = Options::parse();
    // 로그의 헤더에서 시나리오를 알아내야 세계를 읽을 수 있다. 헤더만 읽으므로 레코드가
    // 망가진 로그도 여기서는 통과하고, 아래의 검증이 어디가 망가졌는지 알린다.
    let header = match persist::read_header(&options.dir.join(persist::LOG_FILE)) {
        Ok(header) => header,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let world = match data::load(&options.data, &header.scenario) {
        Ok(world) => world,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    println!(
        "match {:?}, scenario {:?}, seed {}",
        header.match_id, header.scenario, header.seed
    );
    match persist::verify_dir(world, &options.dir) {
        Ok(report) => {
            println!(
                "OK: {} records replayed to tick {}, {} hashes and {} snapshots verified, final hash {}",
                report.records,
                report.last_tick,
                report.hashes,
                report.snapshots,
                &report.final_hash.to_string()[..16]
            );
            if report.stopped {
                println!("the host ended the match at tick {}", report.last_tick);
            }
            if report.torn_bytes > 0 {
                println!(
                    "note: the last {} bytes of the log do not read, so nothing after tick {} was \
                     checked; the server cuts them off when it opens the match",
                    report.torn_bytes, report.last_tick
                );
            }
            let used = match report.limit_from {
                LimitFrom::Log => None,
                LimitFrom::File => Some("the time-limit file"),
                LimitFrom::Scenario => Some("the scenario"),
            };
            if let Some(used) = used {
                println!(
                    "note: this log does not say the time limit of the match; that of {used} was \
                     used and could not be checked"
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}
