//! 방에 직접 접속한 사람: 들은 것을 적어 두고, 루프가 하듯이 일을 시킨다.

// 테스트 파일마다 따로 컴파일되고, 저마다 일부만 쓴다.
#![allow(dead_code)]

use server::message::{ErrorCode, Outgoing, Status};
use server::outbox::{self, OUTBOX_CAPACITY, Queue};
use server::room::{ClientId, Event, Room};
use server::shelf::Kept;
use tokio::sync::oneshot;

/// 접속 하나와, 마지막으로 들은 것.
pub struct Person {
    pub id: ClientId,
    pub queue: Queue,
    pub token: String,
    /// `Welcome`이 말한 지도와 나라의 키.
    pub at: Option<(String, String)>,
    /// 마지막 `Welcome`이 돌려준 계획.
    pub kept: Option<Kept>,
    pub welcomes: usize,
    /// 마지막 `Welcome` 뒤에 온 스냅샷의 칸의 수. 아직 오지 않았으면 `None`이다.
    pub provinces: Option<usize>,
    pub status: Option<Status>,
    pub errors: Vec<(ErrorCode, bool)>,
}

impl Person {
    /// 진영 `faction`을 잡으려고 들어온다. `map`이 있으면 그 지도를 정해 온다.
    pub fn hello(room: &mut Room, id: u64, name: &str, faction: &str, map: Option<&str>) -> Person {
        Person::knock(room, id, name, faction, map, "", false)
    }

    /// 대전의 상대를 찾으러 온다.
    pub fn versus(room: &mut Room, id: u64, token: &str) -> Person {
        Person::knock(room, id, &format!("p{id}"), "", None, token, true)
    }

    /// 토큰을 가지고 진영 `faction`으로 돌아온다.
    pub fn back(room: &mut Room, id: u64, name: &str, faction: &str, token: &str) -> Person {
        Person::knock(room, id, name, faction, None, token, false)
    }

    fn knock(
        room: &mut Room,
        id: u64,
        name: &str,
        faction: &str,
        map: Option<&str>,
        token: &str,
        versus: bool,
    ) -> Person {
        let (outbox, queue) = outbox::channel(OUTBOX_CAPACITY);
        let (dropped, _) = oneshot::channel();
        handle(
            room,
            Event::Join {
                client: ClientId(id),
                name: name.into(),
                faction: faction.into(),
                token: token.into(),
                scenario: map.map(Into::into),
                versus,
                outbox,
                dropped,
            },
        );
        let mut person = Person {
            id: ClientId(id),
            queue,
            token: String::new(),
            at: None,
            kept: None,
            welcomes: 0,
            provinces: None,
            status: None,
            errors: Vec::new(),
        };
        person.read();
        person
    }

    pub fn join(room: &mut Room, id: u64, faction: &str) -> Person {
        let person = Person::hello(room, id, faction, faction, None);
        assert_eq!(person.errors, []);
        person
    }

    pub fn read(&mut self) {
        while let Ok(message) = self.queue.try_recv() {
            match message {
                Outgoing::Welcome {
                    map,
                    faction,
                    token,
                    status,
                    kept_plans,
                    ..
                } => {
                    let key = map.world.factions[faction.index()].key.clone();
                    self.at = Some((map.scenario().into(), key));
                    self.kept = kept_plans;
                    self.token = token;
                    self.status = Some(status);
                    self.welcomes += 1;
                    self.provinces = None;
                }
                Outgoing::Snapshot { view, .. } => self.provinces = Some(view.provinces.len()),
                Outgoing::Status(status) => self.status = Some(status),
                Outgoing::Error(error) => self.errors.push((error.code, error.fatal)),
                Outgoing::Delta(_) | Outgoing::CommandResult { .. } => {}
            }
        }
    }

    /// 지금 앉은 지도와 나라.
    pub fn at(&mut self) -> (&str, &str) {
        self.read();
        let (map, faction) = self.at.as_ref().unwrap();
        (map, faction)
    }

    pub fn status(&mut self) -> &Status {
        self.read();
        self.status.as_ref().unwrap()
    }

    pub fn error(&mut self) -> Option<(ErrorCode, bool)> {
        self.read();
        self.errors.pop()
    }
}

/// 루프가 하듯이 일 하나를 시키고, 디스크를 쓰는 일이 남았으면 그것까지 한다.
pub fn handle(room: &mut Room, event: Event) {
    room.handle(event);
    if room.map_wanted() {
        room.change_map().unwrap();
    } else if room.rematch_wanted() {
        room.rematch().unwrap();
    } else if room.limit_unsaved() {
        room.save_time_limit().unwrap();
    }
    room.settle();
}
