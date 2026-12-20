//! 누가 먼저 받는가: 줄의 차례를 서버의 "받는 차례"에 옮겨 적는다(economy.md §7).
//!
//! 서버의 차례는 자리의 목록이다. 회복의 두 줄은 부류의 자리이고, 직접 시킨 일은 짓고 만드는 네 부류의
//! 자리이며, 목록이 시킨 일은 저마다 제자리를 받는다. 플레이어가 따로 앞세운 것("회복 먼저", "먼저")은
//! 늘 맨 앞이다.
//!
//! 이슈 #43의 2단계에서 수송대가 들어오면 이 파일을 갈아 끼운다.

use alloc::vec;
use alloc::vec::Vec;

use sim::{Claimant, Order};
use view::View;

use super::{AutoWork, Line, Production};

/// 한 틱에 옮기는 자리의 수. 줄 하나를 끌면 그 줄의 일이 모두 자리를 옮긴다. 방이 쌓아 두는 명령의
/// 한도(256) 안에 두고, 남은 것은 다음 틱에 옮긴다.
const MOST_MOVES: usize = 100;

impl Production {
    /// 서버의 차례를 목록의 차례로 고치는 명령을 낸다. 이미 맞으면 내지 않는다.
    pub(super) fn line_up(&mut self, view: &View, out: &mut Vec<Order>) {
        let given = &view.faction.order;
        let mut now = match given.is_empty() {
            true => Claimant::AUTOMATIC.to_vec(),
            false => given.clone(),
        };
        // 플레이어가 앞세운 일은 늘 부류들보다 앞이다. 그 뒤에 남은 모르는 자리는 이 참모의 기억이 없는
        // 때의 목록이 준 것이다. 거두면 직접 시킨 일이 된다.
        let classes = now.iter().position(|c| c.is_class()).unwrap_or(0);
        for &claimant in &now[classes..] {
            if let Claimant::Work(id) = claimant
                && self.auto(id).is_none()
                && !self.released.iter().any(|&(known, _)| known == id)
            {
                self.release(id, view.tick, out);
            }
        }
        // 자리를 거두라고 시킨 일과 거두라고 시킨 일은 이미 없는 것으로 본다.
        let released = |c: &Claimant| {
            let mut released = self.released.iter();
            released.any(|&(id, _)| *c == Claimant::Work(id))
                || matches!(*c, Claimant::Work(id) if self.is_withdrawn(id))
        };
        now.retain(|c| !released(c));
        let wanted = self.wanted(&now);
        out.extend(moves(&now, &wanted));
    }

    /// 서버의 차례가 되어야 할 모양.
    fn wanted(&self, now: &[Claimant]) -> Vec<Claimant> {
        let auto = |c: &Claimant| matches!(*c, Claimant::Work(id) if self.auto(id).is_some());
        let mut wanted: Vec<Claimant> = now
            .iter()
            .copied()
            .filter(|c| !c.is_class() && !auto(c))
            .collect();
        for &(line, _) in &self.list.lines {
            // 이 줄을 막는 철도를 푸는 일이 먼저다.
            let ahead = self.own.iter().filter(|o| self.ahead_of(o) == Some(line));
            wanted.extend(ahead.map(|o| Claimant::Work(o.id)));
            match line {
                Line::Fighting => wanted.push(Claimant::Fighting),
                Line::Resting => wanted.push(Claimant::Resting),
                // 네 부류 사이의 차례는 있던 대로 둔다.
                Line::Manual => wanted.extend(now.iter().copied().filter(|c| {
                    c.is_class() && !matches!(c, Claimant::Fighting | Claimant::Resting)
                })),
                Line::Stock => {} // 받는 것이 없다. 아래의 줄을 멈춰 지킨다
                Line::Front | Line::Connect | Line::Rails | Line::Factories | Line::Raise => {
                    let works = self.own.iter().filter(|o| o.line == line);
                    let works =
                        works.filter(|o| self.ahead_of(o).is_none() && o.withdrawn.is_none());
                    wanted.extend(works.map(|o| Claimant::Work(o.id)));
                }
            }
        }
        wanted
    }
}

impl Production {
    /// 이 일이 먼저 받는 위의 줄. 그사이에 플레이어가 그 줄을 철도의 줄 아래로 옮겼으면 없다.
    fn ahead_of(&self, own: &AutoWork) -> Option<Line> {
        let place = |line| self.list.lines.iter().position(|l| l.0 == line);
        let held_up = own.ahead.filter(|_| own.withdrawn.is_none())?;
        (place(held_up) < place(own.line)).then_some(held_up)
    }
}

/// `now`를 `wanted`로 바꾸는 가장 적은 옮기기. 서로의 앞뒤가 이미 맞는 것 가운데 가장 긴 줄은 두고,
/// 나머지를 뒤에서부터 제자리 앞에 넣는다.
fn moves(now: &[Claimant], wanted: &[Claimant]) -> Vec<Order> {
    if now == wanted {
        return Vec::new();
    }
    let place = |c: &Claimant| now.iter().position(|n| n == c);
    let places: Vec<Option<usize>> = wanted.iter().map(place).collect();
    // 자리가 커지기만 하는 가장 긴 부분열. `longest[i]`는 i에서 끝나는 것의 길이와 그 앞의 것이다.
    let mut longest: Vec<(usize, Option<usize>)> = vec![(0, None); wanted.len()];
    for i in 0..wanted.len() {
        if places[i].is_none() {
            continue;
        }
        let before = (0..i).filter(|&j| places[j].is_some() && places[j] < places[i]);
        let best = before.max_by_key(|&j| longest[j].0);
        longest[i] = (best.map_or(1, |j| longest[j].0 + 1), best);
    }
    let mut kept = vec![false; wanted.len()];
    let mut at = (0..wanted.len())
        .filter(|&i| places[i].is_some())
        .max_by_key(|&i| longest[i].0);
    while let Some(i) = at {
        kept[i] = true;
        at = longest[i].1;
    }
    (0..wanted.len())
        .rev()
        .filter(|&i| !kept[i])
        .take(MOST_MOVES)
        .map(|i| Order::Prioritize {
            who: wanted[i],
            before: wanted.get(i + 1).copied(),
        })
        .collect()
}
