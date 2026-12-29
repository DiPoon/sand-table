//! 견주는 판의 세계.

use std::path::Path;

use sim::testkit::{add_army, add_division, armor, breakthrough, grid, plain_commanders, plains};
use sim::{FactionId, SplitMix64, TerrainId, UnitTypeId, World};

/// 레포의 시나리오.
pub fn scenario(name: &str) -> World {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    data::load(&data, name).unwrap()
}

pub struct Dice(pub SplitMix64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        Self(SplitMix64::new(seed))
    }

    /// 0부터 `n` − 1까지.
    pub fn roll(&mut self, n: usize) -> usize {
        usize::try_from(self.0.next_u64() % u64::try_from(n.max(1)).unwrap()).unwrap()
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        items.get(self.roll(items.len()))
    }
}

/// 작은 무작위 지도: 크기, 바다와 언덕, 국경, 진영의 수(2나 3), 군단과 사단이 시드마다 다르다.
pub fn random(seed: u64) -> World {
    let mut dice = Dice::new(seed ^ 0x5745_4156);
    let factions = 2 + usize::from(dice.roll(4) == 0);
    let (width, height) = (factions * (2 + dice.roll(3)), 3 + dice.roll(5));
    let mut world = grid(width, height, factions, 0);
    world.scenario = format!("random-{seed}");
    let mut sea = plains();
    sea.passable = false;
    let mut hills = plains();
    hills.move_cost = 1500;
    hills.defense_bonus = 200;
    world.terrains.extend([sea, hills]);
    world.unit_types.extend([armor(), breakthrough()]);
    world.commanders = plain_commanders();
    let cells = world.provinces.len();
    for p in 0..cells {
        match dice.roll(10) {
            0 => {
                world.provinces[p].terrain = TerrainId(1);
                world.provinces[p].hub = 0;
                world.provinces[p].factory = 0;
                world.initial_control[p] = None;
            }
            1 | 2 => world.provinces[p].terrain = TerrainId(2),
            // 국경을 흐트러뜨리고 처음부터 갇힌 땅을 만든다.
            3 => world.initial_control[p] = Some(FactionId::from_index(dice.roll(factions))),
            _ => {}
        }
    }
    // 바다에 놓인 철도를 걷는다.
    for p in 0..cells {
        let wet = world.provinces[p].terrain == TerrainId(1);
        for i in 0..world.provinces[p].edges.len() {
            let to = world.provinces[p].edges[i].to;
            if wet || world.provinces[to.index()].terrain == TerrainId(1) {
                world.provinces[p].edges[i].rail = None;
            }
        }
    }
    for f in 0..factions {
        let own: Vec<usize> = (0..cells)
            .filter(|&p| world.initial_control[p] == Some(FactionId::from_index(f)))
            .collect();
        if dice.roll(4) != 0 {
            // 없어진 수도의 몫이다. 뽑고 버려서, 이어지는 난수와 지도를 전과 같게 둔다.
            let _ = dice.pick(&own);
        }
        for c in 0..2 + dice.roll(3) {
            let corps = add_army(&mut world, f, &format!("{f}-{c}"));
            for _ in 0..1 + dice.roll(6) {
                let Some(&at) = dice.pick(&own) else { continue };
                add_division(&mut world, f, at, Some(corps));
                let unit = u16::try_from(dice.roll(3)).unwrap();
                world.initial_divisions.last_mut().unwrap().unit_type = UnitTypeId(unit);
            }
        }
        if let Some(&at) = dice.pick(&own) {
            add_division(&mut world, f, at, None);
        }
    }
    world
}
