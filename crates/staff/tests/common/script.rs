//! 사람 대신 계획을 세우는 각본. 자기 뷰와 참모의 계획만 보고, 시드가 같으면 같은 명령을 낸다.

use sim::{
    Build, Command, CommanderId, FactionId, Membership, ProvinceId, Stance, UnitTypeId, World,
};
use staff::{Army, Order, Staff, Task, Wait};
use view::View;

use super::worlds::Dice;

/// 무엇을 자주 시키는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    /// 군단마다 본토 섬멸. 마치면 다시 건다.
    Mainland,
    /// 군단 셋을 야전군으로 묶어 본토 섬멸.
    Field,
    /// 야전군의 전선과 지역 점령, 담당 구간.
    Sectors,
    /// 작전의 종류와 조작을 모두 섞는다.
    Everything,
    /// 우리 땅을 눌러 거는 소탕. 주변의 포위 지역을 계속 친다.
    Sweep,
}

pub struct Script {
    faction: FactionId,
    dice: Dice,
    mood: Mood,
    /// 군단장을 앉히는 명령. 서버로 바로 가므로 참모의 명령과 따로 모은다.
    seats: Vec<sim::Order>,
}

impl Script {
    pub fn new(faction: FactionId, seed: u64, mood: Mood) -> Self {
        let salt = u64::from(faction.get()) * 0x9E37_79B9;
        Self {
            faction,
            dice: Dice::new(seed.wrapping_mul(7919) ^ salt),
            mood,
            seats: Vec::new(),
        }
    }

    fn ours(&self, view: &View, p: ProvinceId) -> bool {
        view.provinces[p.index()].controller == Some(self.faction)
    }

    /// (아군 접경 칸, 그 너머의 적지).
    fn border(&self, world: &World, view: &View) -> Vec<(ProvinceId, ProvinceId)> {
        (0..view.provinces.len())
            .map(ProvinceId::from_index)
            .filter(|&p| self.ours(view, p))
            .flat_map(|p| world.province(p).edges.iter().map(move |e| (p, e.to)))
            .filter(|&(_, q)| world.passable(q) && !self.ours(view, q))
            .collect()
    }

    /// `from`에서 가까운 칸들.
    fn patch(&mut self, world: &World, from: ProvinceId, size: usize) -> Vec<ProvinceId> {
        let mut area = vec![from];
        let mut next = 0;
        while area.len() < size && next < area.len() {
            for edge in &world.province(area[next]).edges {
                if world.passable(edge.to) && !area.contains(&edge.to) && self.dice.roll(4) != 0 {
                    area.push(edge.to);
                }
            }
            next += 1;
        }
        area
    }

    fn task(&mut self, world: &World, view: &View) -> Option<Task> {
        let border = self.border(world, view);
        let &(ours, hostile) = self.dice.pick(&border)?;
        match (self.mood, self.dice.roll(10)) {
            (Mood::Mainland | Mood::Field, _) => Some(Task::Destroy(hostile)),
            (Mood::Sweep, _) => Some(Task::Destroy(ours)),
            (Mood::Sectors, 0..6) | (_, 0..2) => Some(Task::Front(ours)),
            (Mood::Sectors, _) | (_, 2..6) => {
                let size = 1 + self.dice.roll(9);
                Some(Task::Occupy(self.patch(world, hostile, size)))
            }
            (_, 6) => Some(Task::Destroy(ours)),
            _ => Some(Task::Destroy(hostile)),
        }
    }

    /// 계획을 고치는 명령.
    pub fn orders(&mut self, world: &World, view: &View, staff: &mut Staff) -> Vec<Order> {
        let armies: Vec<Army> = staff.armies().cloned().collect();
        let (fields, corps): (Vec<_>, Vec<_>) = armies.into_iter().partition(|a| a.field);
        let mut out = Vec::new();
        if matches!(self.mood, Mood::Field | Mood::Sectors) {
            match fields.first() {
                None => {
                    if let Some(first) = corps.first() {
                        out.push(Order::CreateField { army: first.id });
                    }
                }
                Some(field) => {
                    for c in corps.iter().take(3).filter(|c| c.parent.is_none()) {
                        out.push(Order::AttachCorps {
                            army: c.id,
                            field: Some(field.id),
                        });
                    }
                }
            }
        }
        for army in corps.iter().chain(&fields) {
            let led = army.parent.is_some() && self.mood != Mood::Everything;
            if !led && !army.active() && self.dice.roll(12) == 0 {
                self.launch(world, view, army, &mut out);
            }
        }
        if self.mood != Mood::Everything && self.dice.roll(60) != 0 {
            if self.mood == Mood::Sectors && self.dice.roll(25) == 0 {
                self.adjust(world, view, &corps, &fields, &mut out);
            }
            return out;
        }
        // 한 틱에 여러 번 고칠 때도 있다.
        while self.dice.roll(6) == 0 {
            self.adjust(world, view, &corps, &fields, &mut out);
        }
        out
    }

    /// 쉬는 조직에 작전을 걸고 실행한다.
    fn launch(&mut self, world: &World, view: &View, army: &Army, out: &mut Vec<Order>) {
        let id = army.id;
        if army.queue.is_empty()
            && army.wait != Some(Wait::Paused)
            && let Some(task) = self.task(world, view)
        {
            out.push(Order::Queue {
                army: id,
                order_id: army.last_order_id + 1,
                task,
            });
        }
        out.push(Order::Start { army: id });
    }

    /// 조작 하나.
    fn adjust(
        &mut self,
        world: &World,
        view: &View,
        corps: &[Army],
        fields: &[Army],
        out: &mut Vec<Order>,
    ) {
        let all: Vec<&Army> = corps.iter().chain(fields).collect();
        let Some(&army) = self.dice.pick(&all) else {
            return;
        };
        let id = army.id;
        let place = |dice: &mut Dice| ProvinceId::from_index(dice.roll(view.provinces.len()));
        let own: Vec<_> = view.divisions.iter().filter(|d| d.own.is_some()).collect();
        let division = self.dice.pick(&own).map(|d| d.id);
        match self.dice.roll(24) {
            0..3 => {
                if let Some(task) = self.task(world, view) {
                    out.push(Order::Queue {
                        army: id,
                        order_id: army.last_order_id + 1,
                        task,
                    });
                }
            }
            3 => {
                let order = self.dice.pick(&army.order_ids).copied();
                let task = self.task(world, view);
                if let Some((order_id, task)) = order.zip(task) {
                    out.push(Order::Replace {
                        army: id,
                        order_id,
                        task,
                    });
                }
            }
            4..7 => out.push(Order::Start { army: id }),
            7 => out.push(Order::Stop { army: id }),
            8 => out.push(Order::Cancel { army: id }),
            9 | 10 => out.push(Order::MoveArmy {
                army: id,
                destination: place(&mut self.dice),
            }),
            11 => out.push(Order::MoveArmyNext {
                army: id,
                destination: place(&mut self.dice),
            }),
            12 => out.push(Order::CreateField { army: id }),
            13 | 14 => {
                let field = self.dice.pick(fields).map(|f| f.id);
                out.push(Order::AttachCorps { army: id, field });
            }
            15 => {
                if self.dice.roll(3) == 0 {
                    out.push(Order::DisbandField { army: id });
                }
            }
            16 => {
                let member: Vec<_> = corps.iter().filter(|c| c.parent == Some(id)).collect();
                let member = self.dice.pick(&member).map(|c| c.id);
                let border = self.border(world, view);
                if let Some(&(province, _)) = self.dice.pick(&border) {
                    out.push(Order::AssignSector {
                        army: id,
                        province,
                        corps: member,
                    });
                }
            }
            17 | 18 => {
                let stance = match self.dice.roll(3) {
                    0 => Stance::Cautious,
                    1 => Stance::Balanced,
                    _ => Stance::Aggressive,
                };
                if !army.field {
                    let people = world.commanders.iter().enumerate();
                    let fits = people.filter(|(_, c)| c.stance == stance);
                    let mut fits = fits.map(|(index, _)| CommanderId::from_index(index));
                    let seated = |id| view.armies.iter().any(|a| a.commander == Some(id));
                    self.seats.push(sim::Order::SetCommander {
                        army: army.named(),
                        commander: fits.find(|&id| !seated(id)),
                    });
                }
            }
            19 => {
                let divisions: Vec<_> = (0..1 + self.dice.roll(3))
                    .filter_map(|_| self.dice.pick(&own).map(|d| d.id))
                    .collect();
                let to = match self.dice.roll(5) {
                    0 => Membership::Independent,
                    1 => Membership::New,
                    _ => Membership::Corps(army.named()),
                };
                out.push(Order::Assign { divisions, to });
            }
            20..23 => {
                if let Some(division) = division {
                    out.push(Order::Move {
                        division,
                        destination: place(&mut self.dice),
                    });
                }
            }
            _ => {
                if let Some(division) = division {
                    out.push(Order::MoveNext {
                        division,
                        destination: place(&mut self.dice),
                    });
                }
            }
        }
    }

    /// 모아 둔, 군단장을 앉히는 명령.
    pub fn seats(&mut self) -> Vec<Command> {
        let faction = self.faction;
        let seats = self.seats.drain(..);
        seats.map(|order| Command { faction, order }).collect()
    }

    /// 참모를 거치지 않는 명령: 군단장을 앉히고, 이따금 사단을 만들고 생산 시설을 짓는다.
    pub fn works(&mut self, world: &World, view: &View) -> Vec<Command> {
        let mut works = self.seats();
        if self.dice.roll(30) != 0 {
            return works;
        }
        let hubs: Vec<_> = (0..view.provinces.len())
            .filter(|&p| view.provinces[p].own.is_some() && view.provinces[p].hub > 0)
            .map(ProvinceId::from_index)
            .collect();
        let corps: Vec<_> = view.armies.iter().map(|a| a.id.since(a.founded)).collect();
        let Some(&at) = self.dice.pick(&hubs) else {
            return works;
        };
        let order = if self.dice.roll(3) == 0 {
            sim::Order::Build {
                facility: Build::Factory,
                provinces: vec![at],
                level: view.provinces[at.index()].factory + 1,
                by: None,
            }
        } else {
            // 군함은 항구에서만 만든다. 여기서는 육지의 유닛만 고른다.
            let land = world.unit_types.iter().filter(|u| !u.naval).count();
            let unit = self.dice.roll(land);
            sim::Order::Raise {
                at,
                unit_type: UnitTypeId(u16::try_from(unit).unwrap()),
                army: self.dice.pick(&corps).copied(),
                count: 1,
                by: None,
            }
        };
        works.push(Command {
            faction: self.faction,
            order,
        });
        works
    }
}
