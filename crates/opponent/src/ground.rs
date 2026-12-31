//! 뷰에서 읽은 땅: 이어진 우리 땅, 국경, 보이는 적의 힘, 칸 사이의 거리.
//!
//! 방침이 쓰는 셈만 있고 판단은 없다. 거리는 칸 수로 센다.

use alloc::collections::{BinaryHeap, VecDeque};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Reverse;

use sim::{FactionId, ProvinceId};
use staff::Map;
use staff::objectives::hostile;
use view::{DivisionView, View};

/// 이웃끼리 이어진 우리 땅 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    /// 칸. 번호 순이다.
    pub cells: Vec<ProvinceId>,
    /// 그 가운데 적지와 맞댄 칸. 번호 순이다.
    pub border: Vec<ProvinceId>,
}

/// 사단의 힘: 병력에 조직력의 비율을 곱한 것. 힘이 다 찬 보병 하나가 10,000이다. 종류마다의 공격력은 보지
/// 않는다.
pub(crate) fn power(map: &Map, d: &DivisionView) -> i64 {
    let unit = &map.unit_types[d.unit_type.index()];
    i64::from(d.strength) * i64::from(d.org) / i64::from(unit.max_org)
}

/// 다 찼을 때의 힘.
pub(crate) fn full_power(map: &Map, d: &DivisionView) -> i64 {
    i64::from(map.unit_types[d.unit_type.index()].max_strength)
}

/// 한 진영이 지금 보는 땅.
pub(crate) struct Ground<'a> {
    pub map: &'a Map,
    pub view: &'a View,
    pub us: FactionId,
    /// 칸마다 보이는 적 사단의 힘. 후퇴하는 사단은 세지 않는다.
    pub foes: Vec<i64>,
    /// 칸마다 이어진 우리 땅([`Ground::pieces`])의 번호.
    pub piece_of: Vec<Option<usize>>,
    /// 이어진 우리 땅. 가장 번호가 작은 칸의 순서다.
    pub pieces: Vec<Piece>,
}

impl<'a> Ground<'a> {
    pub fn new(map: &'a Map, view: &'a View, us: FactionId) -> Self {
        let cells = view.provinces.len();
        let mut foes = vec![0; cells];
        for d in &view.divisions {
            if hostile(us, Some(d.faction)) && !d.retreating {
                foes[d.province.index()] += power(map, d);
            }
        }
        let mut ground = Self {
            map,
            view,
            us,
            foes,
            piece_of: vec![None; cells],
            pieces: Vec::new(),
        };
        ground.find_pieces();
        ground
    }

    fn find_pieces(&mut self) {
        for start in (0..self.view.provinces.len()).map(ProvinceId::from_index) {
            if self.piece_of[start.index()].is_some() || !self.ours(start) || !self.open(start) {
                continue;
            }
            let id = self.pieces.len();
            let mut cells: Vec<_> = self
                .spread([start], |p| self.ours(p))
                .into_iter()
                .map(|(p, _)| p)
                .collect();
            cells.sort_unstable();
            for p in &cells {
                self.piece_of[p.index()] = Some(id);
            }
            let faces = |&p: &ProvinceId| self.neighbors(p).any(|q| self.hostile(q));
            let border = cells.iter().copied().filter(faces).collect();
            self.pieces.push(Piece { cells, border });
        }
    }

    pub fn owner(&self, p: ProvinceId) -> Option<FactionId> {
        self.view.provinces[p.index()].controller
    }

    pub fn ours(&self, p: ProvinceId) -> bool {
        self.owner(p) == Some(self.us)
    }

    pub fn hostile(&self, p: ProvinceId) -> bool {
        hostile(self.us, self.owner(p))
    }

    /// 들어갈 수 있는 칸인가.
    pub fn open(&self, p: ProvinceId) -> bool {
        self.map.provinces[p.index()].passable
    }

    pub fn factory(&self, p: ProvinceId) -> i64 {
        i64::from(self.view.provinces[p.index()].factory)
    }

    /// 이 칸에서 보급이 나오는가: 허브나 생산 시설이 있다. 누구의 것이든 보인다.
    pub fn is_source(&self, p: ProvinceId) -> bool {
        let p = &self.view.provinces[p.index()];
        sim::is_source(p.hub, p.factory)
    }

    /// 걸어 들어갈 수 있는 이웃.
    pub fn neighbors(&self, p: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        let roads = self.map.provinces[p.index()].roads.iter();
        roads.filter(|road| road.cost.is_some()).map(|road| road.to)
    }

    /// 바다인가.
    pub fn sea(&self, p: ProvinceId) -> bool {
        self.map.provinces[p.index()].sea
    }

    /// 배로 이어진 이웃. 땅이면 앞바다이고, 바다이면 이웃한 바다와 해안이다.
    pub fn lanes(&self, p: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        self.map.provinces[p.index()]
            .lanes
            .iter()
            .map(|lane| lane.to)
    }

    /// 이 항구의 앞바다 가운데 다른 바다로 나갈 수 있는 곳. 막힌 바다에는 군함이 오지 못한다.
    pub fn waters(&self, port: ProvinceId) -> impl Iterator<Item = ProvinceId> + '_ {
        self.lanes(port)
            .filter(|&sea| self.lanes(sea).any(|p| self.sea(p)))
    }

    /// 항구인가: 바다에 닿은 허브다. 누구의 것이든 허브는 보인다.
    pub fn is_port(&self, p: ProvinceId) -> bool {
        self.map.is_harbor(p) && self.view.provinces[p.index()].hub > 0
    }

    /// 우리 땅이 그 나라의 땅과 맞닿아 있는가.
    pub fn borders(&self, nation: FactionId) -> bool {
        let border = self.pieces.iter().flat_map(|piece| &piece.border);
        let mut beyond = border.flat_map(|&p| self.neighbors(p));
        beyond.any(|q| self.owner(q) == Some(nation))
    }

    /// 우리의 사단. 번호 순이다.
    pub fn troops(&self) -> impl Iterator<Item = &'a DivisionView> + '_ {
        let us = self.us;
        self.view.divisions.iter().filter(move |d| d.faction == us)
    }

    /// `seeds`에서 `allowed`인 칸으로 퍼지며 닿는 칸과 거리. 가까운 순이다. 조건에 맞지 않는 시작점은 뺀다.
    pub fn spread(
        &self,
        seeds: impl IntoIterator<Item = ProvinceId>,
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> Vec<(ProvinceId, u32)> {
        self.spread_within(seeds, u32::MAX, allowed)
    }

    /// [`Ground::spread`]와 같되 `most`칸까지만 퍼진다. 가까운 곳만 볼 때 나라 전체를 훑지 않는다.
    pub fn spread_within(
        &self,
        seeds: impl IntoIterator<Item = ProvinceId>,
        most: u32,
        allowed: impl Fn(ProvinceId) -> bool,
    ) -> Vec<(ProvinceId, u32)> {
        let mut seen = vec![false; self.view.provinces.len()];
        let mut reached = Vec::new();
        let mut queue = VecDeque::new();
        for p in seeds {
            if allowed(p) && !core::mem::replace(&mut seen[p.index()], true) {
                queue.push_back((p, 0));
            }
        }
        while let Some((p, hops)) = queue.pop_front() {
            reached.push((p, hops));
            if hops == most {
                continue;
            }
            for q in self.neighbors(p) {
                if allowed(q) && !core::mem::replace(&mut seen[q.index()], true) {
                    queue.push_back((q, hops + 1));
                }
            }
        }
        reached
    }

    /// 적지 `allowed` 안에서 `entries`부터의 길. 적이 지키는 칸은 사단 하나마다 한 칸을 더 돌아가는 만큼
    /// 비싸다: 약한 곳을 지나는 길을 고른다.
    pub fn ways(&self, entries: &[ProvinceId], allowed: impl Fn(ProvinceId) -> bool) -> Ways {
        const CELL: i64 = 10;
        const GUARD: i64 = 1000; // 힘 10,000(사단 하나)이 한 칸의 값이 되게
        let price = |p: ProvinceId| CELL + self.foes[p.index()] / GUARD;
        let mut ways = Ways {
            cost: vec![None; self.view.provinces.len()],
            from: vec![None; self.view.provinces.len()],
        };
        let mut heap = BinaryHeap::new();
        for &p in entries {
            if allowed(p) {
                heap.push(Reverse((price(p), p, None)));
            }
        }
        while let Some(Reverse((cost, p, from))) = heap.pop() {
            if ways.cost[p.index()].is_some() {
                continue;
            }
            ways.cost[p.index()] = Some(cost);
            ways.from[p.index()] = from;
            for q in self.neighbors(p) {
                if ways.cost[q.index()].is_none() && allowed(q) {
                    heap.push(Reverse((cost + price(q), q, Some(p))));
                }
            }
        }
        ways
    }

    /// `area`와 거기 맞닿은 칸에 보이는 적의 힘. 우리 칸에 들어와 싸우는 적도 센다.
    pub fn foes_at(&self, area: &[ProvinceId]) -> i64 {
        let mut cells: Vec<_> = area
            .iter()
            .flat_map(|&p| self.neighbors(p).chain([p]))
            .collect();
        cells.sort_unstable();
        cells.dedup();
        cells.iter().map(|p| self.foes[p.index()]).sum()
    }
}

/// [`Ground::ways`]의 답.
pub(crate) struct Ways {
    /// 칸마다의 값. 닿지 않으면 없다.
    pub cost: Vec<Option<i64>>,
    from: Vec<Option<ProvinceId>>,
}

impl Ways {
    /// 들어가는 칸부터 `to`까지.
    pub fn path(&self, to: ProvinceId) -> Vec<ProvinceId> {
        let mut path = vec![to];
        let mut at = to;
        while let Some(before) = self.from[at.index()] {
            path.push(before);
            at = before;
        }
        path.reverse();
        path
    }
}
