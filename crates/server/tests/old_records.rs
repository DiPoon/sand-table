//! 전에 남긴 기록이 전과 같은 해시로 되살아나는가(persistence.md §5). 명령은 여기 적고, 해시는 그
//! 기록을 남긴 엔진이 낸 것을 상수로 둔다.
//!
//! 로그는 버전이나 데이터 해시가 다르면 열지 않는다. 그래서 `SIM_VERSION`을 올리거나 여기서 쓰는
//! 지도를 바꾸면 이 검사도 실패한다. 그때는 맞춰 고치지 않고 지운다: 지킬 기록이 없어진 것이다.

// 테스트 파일이다. 실패하면 그 자리에서 멈추는 것이 맞으므로 unwrap을 허용한다.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use persist::{CommandLog, Header, LOG_FILE, Record, verify_dir};
use server::room::{Room, RoomConfig};
use sim::{Command, DivisionId, Hash, Order, ProvinceId, UnitTypeId, World};

/// 독일과 이탈리아가 프랑스의 취리히(`p0048`)를 함께 쳐, 61틱에 이탈리아가 차지하고 독일군이 남는다.
/// 62틱에 이탈리아가 거기서 사단을 만들라고 한다. 이슈 #51을 고치기 전의 엔진은 그 칸이 교전 중이
/// 아니라고 보고 받았다. 해시는 그 엔진의 것이다.
fn raised_beside_an_enemy(world: &World) -> Vec<Record> {
    let at = |key: &str| {
        let index = world.provinces.iter().position(|p| p.key == key).unwrap();
        ProvinceId::from_index(index)
    };
    let go = |division: u32, key: &str| Command {
        faction: world.initial_divisions[usize::try_from(division).unwrap() - 1].faction,
        order: Order::Move {
            division: DivisionId(division),
            destination: at(key),
        },
    };
    let infantry = world.unit_types.iter().position(|u| u.key == "infantry");
    let raise = Command {
        faction: go(169, "p0048").faction,
        order: Order::Raise {
            at: at("p0048"),
            unit_type: UnitTypeId(infantry.unwrap().try_into().unwrap()),
            army: None,
            count: 1,
        },
    };
    let orders = |tick, commands| Record::Commands { tick, commands };
    let hash = |tick, hex| Record::Hash {
        tick,
        hash: hash(hex),
    };
    vec![
        orders(1, vec![go(64, "p1057"), go(82, "p1057"), go(169, "p3038")]),
        hash(
            24,
            "4cb046ee2c5af24d88f6ddf54442c542e356b5eb1fc5b75180c831334ed4ca7d",
        ),
        orders(35, vec![go(111, "p0048")]),
        orders(41, vec![go(169, "p0048")]),
        orders(42, vec![go(105, "p0048")]),
        hash(
            48,
            "9a30e81cda2ee3c9d8d57d4ca1fd740aa5dce73c8c0fe3cb782853de8f099539",
        ),
        orders(62, vec![raise]),
        hash(
            72,
            "8335b8ef1e3190036c60d7ffe72d6fb77031505635f9b1531bb770750b092e68",
        ),
    ]
}

/// 16진수로 적은 해시.
fn hash(hex: &str) -> Hash {
    Hash(std::array::from_fn(|i| {
        u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()
    }))
}

/// 마지막 해시가 마지막 명령보다 뒤인 로그도, 해시를 적기 전에 서버가 꺼져 마지막 명령으로 끝나는
/// 로그도 전과 같은 상태로 열린다. 뒤의 것은 견줄 해시가 없어, 달라져도 복구가 알아채지 못한다.
#[test]
fn a_match_recorded_before_issue_51_comes_back_as_it_was() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let world = data::load(&data, "europe").unwrap();
    let home = tempfile::tempdir().unwrap();
    let whole = raised_beside_an_enemy(&world);
    let cut = &whole[..whole.len() - 1];
    let at_62 = "c2f776fa24681833d5dd5ad21262ace8b803b14635f1f7c2eca1064c0221dd25";
    let at_72 = "8335b8ef1e3190036c60d7ffe72d6fb77031505635f9b1531bb770750b092e68";
    for (records, tick, want) in [(&whole[..], 72, hash(at_72)), (cut, 62, hash(at_62))] {
        let dir = home.path().join(tick.to_string());
        std::fs::create_dir(&dir).unwrap();
        let header = Header {
            sim_version: 9,
            match_id: "m".into(),
            scenario: "europe".into(),
            seed: 42,
            data_hash: world.data_hash(),
        };
        let mut log = CommandLog::create(&dir.join(LOG_FILE), &header).unwrap();
        for record in records {
            log.append(record).unwrap();
        }
        drop(log);

        let report = verify_dir(world.clone(), &dir).unwrap();
        assert_eq!((report.last_tick, report.final_hash), (tick, want));
        let room = Room::open(RoomConfig {
            id: "m".into(),
            world: world.clone(),
            seed: 42,
            dir: Some(dir),
            hash_interval: 24,
            snapshot_interval: 720,
            speeds: vec![Duration::from_secs(3600)],
        })
        .unwrap();
        assert_eq!((room.state().tick, room.state().hash()), (tick, want));
    }
}
