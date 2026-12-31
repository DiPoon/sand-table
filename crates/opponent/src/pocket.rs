//! 끊긴 적 치기: 우리 땅에 닿은, 보급이 끊긴 적의 땅을 찾아 거기만 친다(docs/opponents.md §3).
//!
//! 끊긴 적은 조직력을 되찾지 못하므로(economy.md §6) 풀려나기 전에 친다. 다른 공세와 상관없이 따로 벌인다.
//!
//! 끊겼는지는 플레이어처럼 지도로 안다: 칸의 주인과 허브와 생산 시설은 모두에게 보인다. 상대의 재고나 보급
//! 상태는 뷰에 없고, 거기 선 적은 시야에 든 것만 센다.

use alloc::vec::Vec;

use sim::{FactionId, ProvinceId};

use crate::ground::Ground;
use crate::offensive::{self, Budget, Goal, Plan};
use crate::organize::Corps;
use crate::tuning;

/// 우리 땅에 닿은 끊긴 적의 땅 하나: 한 나라의 이어진 땅인데 허브도 생산 시설도 없다.
struct Pocket {
    owner: FactionId,
    /// 맞닿은 이어진 우리 땅([`Ground::pieces`])과, 거기서 걸어 들어가는 칸.
    gates: Vec<(usize, ProvinceId)>,
}

/// `at`과 이어진 같은 주인의 땅.
fn land_of(ground: &Ground, at: ProvinceId) -> Vec<ProvinceId> {
    let owner = ground.owner(at);
    let land = ground.spread([at], |p| ground.open(p) && ground.owner(p) == owner);
    land.into_iter().map(|(p, _)| p).collect()
}

fn pockets(ground: &Ground) -> Vec<Pocket> {
    let mut gates: Vec<_> = (ground.pieces.iter().enumerate())
        .flat_map(|(piece, land)| land.border.iter().map(move |&p| (piece, p)))
        .flat_map(|(piece, p)| ground.neighbors(p).map(move |q| (piece, q)))
        .filter(|&(_, q)| ground.open(q) && ground.hostile(q))
        .collect();
    gates.sort_unstable();
    gates.dedup();
    let mut pockets = Vec::new();
    while let Some(&(_, first)) = gates.first() {
        let mut land = land_of(ground, first);
        land.sort_unstable();
        let (here, rest) = gates
            .into_iter()
            .partition(|(_, p)| land.binary_search(p).is_ok());
        gates = rest;
        if let Some(owner) = ground.owner(first)
            && !land.iter().any(|&p| ground.is_source(p))
        {
            pockets.push(Pocket { owner, gates: here });
        }
    }
    pockets
}

/// `area`에 남은 적의 칸이 모두 아직 끊겨 있는가. 다시 이어졌으면 여느 적이다.
pub(crate) fn is_cut(ground: &Ground, area: &[ProvinceId]) -> bool {
    let mut left = area.iter().filter(|&&p| ground.hostile(p));
    left.all(|&p| !land_of(ground, p).iter().any(|&q| ground.is_source(q)))
}

/// 보이는 적이 선, 끊긴 적의 땅 하나를 칠 계획. 여럿이면 갇힌 사단이 많고 크게 앞서는 것을 고른다. `taken`은 다른
/// 공세가 벌써 맡은 칸인가다. 없으면 `None`이다.
///
/// 문턱은 남의 나라를 칠 때와 같되, 남는 군이 다른 국경을 견디는지는 따지지 않는다. 보내는 몫은 그대로 절반까지다.
pub(crate) fn plan(
    ground: &Ground,
    corps: &[Corps],
    taken: impl Fn(ProvinceId) -> bool,
) -> Option<Plan> {
    let pockets = pockets(ground);
    let sides = pockets.iter().flat_map(|pocket| {
        let sides = pocket.gates.chunk_by(|a, b| a.0 == b.0);
        sides.map(move |gates| (pocket.owner, gates))
    });
    offensive::best(sides.filter_map(|(owner, gates)| {
        let piece = gates[0].0;
        let theirs = |p: ProvinceId| ground.open(p) && ground.owner(p) == Some(owner) && !taken(p);
        let land = ground.spread(gates.iter().map(|g| g.1), theirs);
        let near = land.into_iter().take(tuning::HOME_AREA);
        let mut area: Vec<_> = near.map(|(p, _)| p).collect();
        area.sort_unstable();
        let troops = ground.view.divisions.iter().filter(|d| d.faction == owner);
        let trapped = troops.filter(|d| area.binary_search(&d.province).is_ok());
        let trapped = i64::try_from(trapped.count()).unwrap_or(i64::MAX);
        if trapped == 0 {
            return None;
        }
        let budget = Budget {
            share: tuning::SHARE,
            enough: tuning::ENOUGH_RATIO,
            guard: 0,
        };
        let force = offensive::muster(ground, corps, piece, &area, budget)?;
        let ahead = offensive::ratio(force.striking(), ground.foes_at(&area));
        (ahead >= tuning::START_RATIO).then(|| Plan {
            goal: Goal::Pocket,
            corps: force.corps,
            task: offensive::with_border(ground, corps, piece, &area),
            power: force.power,
            lone: force.lone,
            walk: force.walk,
            worth: trapped.saturating_mul(ahead.min(tuning::OVERWHELM_RATIO)),
            area,
        })
    }))
}
