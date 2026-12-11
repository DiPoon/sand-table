//! 처음 배치. 진영마다 보병과 돌파사단을 국경을 따라, 기갑을 수도 둘레에 둔다
//! (land-war-plan.md §4의 10번, m2-plan.md §10). 그리고 진영마다 군 셋으로 묶고
//! (operations-plan.md §5.1), 군의 정원에서 진영의 인력 풀과 장비 비축을 센다.

use std::collections::BTreeMap;

use crate::map::{Army, Division, Map, Unit};
use crate::options::Rules;

/// 진영마다 국경에 서는 사단(보병과 돌파)의 수.
pub const BORDER_EACH: usize = 24;
/// 국경의 사단 가운데 돌파사단의 수. 군마다 하나다.
pub const BREAKTHROUGH_EACH: usize = ARMIES_EACH;
/// 진영마다 기갑 사단의 수.
pub const ARMOR_EACH: usize = 6;
/// 진영마다 군의 수. 국경의 사단과 기갑이 이 수로 나누어떨어진다.
pub const ARMIES_EACH: usize = 3;
/// 진영의 인력 풀과 장비 비축: 그 진영 군의 정원 합의 몇 ‰인가(m2-plan.md §10, 버림).
pub const RESERVE_SHARE: i64 = 200;

/// 한 군의 국경 자리 가운데 돌파사단이 서는 자리(0부터): 넷째. 보병 사이에 선다.
const BREAKTHROUGH_SLOT: usize = 3;

/// 처음 사단을 놓고 군으로 묶은 뒤, 진영의 인력 풀과 장비 비축을 채운다. 쓰는 유닛
/// 타입(`infantry`, `breakthrough`, `armor`)은 `data/units.yaml`에 있어야 한다(`Rules::check`).
///
/// 군은 진영마다 [`ARMIES_EACH`]개다. 국경의 사단은 서 있는 국경 프로빈스를 국경을 따라 줄
/// 세운 순서(시뮬레이션의 전선과 같은 방법, [`sim::line_up`])대로 늘어놓고 차례로 끊어 묶는다.
/// 그래야 한 군이 국경의 이어진 구간에 선다. 국경 목록은 프로빈스 번호 순이라 지리적인
/// 순서가 아니다(operations-plan.md §9). 군마다 넷째 자리에는 보병 대신 돌파사단이 선다.
/// 기갑은 차례로 나눈다. 사단을 놓는 자리와 순서는 군이 없을 때와 같다.
pub(crate) fn divisions(map: &mut Map, rules: &Rules) {
    for f in 0..map.factions.len() {
        let first_army = map.armies.len();
        for k in 0..ARMIES_EACH {
            map.armies.push(Army {
                key: format!("a{}", first_army + k + 1),
                faction: f,
                name: format!("{} Army", ordinal(k + 1)),
            });
        }
        // 국경: 이 진영의 것이 아닌 프로빈스(다른 진영의 육지, 바다, 호수)와 간선으로 이어진
        // 이 진영의 육지. 해안도 든다. 번호 순.
        let border: Vec<usize> = map
            .land_provinces()
            .filter(|&p| map.faction_of(p) == Some(f))
            .filter(|&p| map.neighbours(p).any(|(_, n)| map.faction_of(n) != Some(f)))
            .collect();
        // 국경을 따라 고르게 펼친다. 국경이 사단보다 짧으면 한 프로빈스에 여럿을 두어,
        // 어느 진영이나 같은 수로 시작한다.
        if !border.is_empty() {
            let sites: Vec<usize> = (0..BORDER_EACH)
                .map(|k| border[k * border.len() / BORDER_EACH])
                .collect();
            // 국경을 따라 선 순서에서 몇 번째인가.
            let order = sim::line_up(&border, |p| {
                map.neighbours(p).map(|(_, n)| n).collect::<Vec<_>>()
            });
            let rank = |p: usize| {
                order
                    .iter()
                    .position(|&q| q == p)
                    .expect("사단이 선 곳은 국경이다")
            };
            // 자리 번호를 (줄 세운 순번, 번호) 순으로 늘어놓고 차례로 끊는다. 끊은 구간마다
            // 넷째 자리에는 돌파사단이 선다.
            let mut along: Vec<usize> = (0..BORDER_EACH).collect();
            along.sort_by_key(|&k| (rank(sites[k]), k));
            let mut army_of = [0; BORDER_EACH];
            let mut unit_of = [Unit::Infantry; BORDER_EACH];
            for (n, &k) in along.iter().enumerate() {
                army_of[k] = first_army + n * ARMIES_EACH / BORDER_EACH;
                if n % (BORDER_EACH / ARMIES_EACH) == BREAKTHROUGH_SLOT {
                    unit_of[k] = Unit::Breakthrough;
                }
            }
            // 이름은 종류마다 자리 번호 순으로 센다. 보병은 돌파사단이 선 자리를 건너뛴다.
            let (mut infantry, mut breakthrough) = (0, 0);
            for (k, &at) in sites.iter().enumerate() {
                let name = match unit_of[k] {
                    Unit::Breakthrough => {
                        breakthrough += 1;
                        format!("{} Breakthrough", ordinal(breakthrough))
                    }
                    _ => {
                        infantry += 1;
                        format!("{} Infantry", ordinal(infantry))
                    }
                };
                map.divisions.push(Division {
                    faction: f,
                    unit: unit_of[k],
                    name,
                    at,
                    army: army_of[k],
                });
            }
        }
        // 수도와, 수도와 이어진 이 진영의 육지에 돌아가며.
        let capital = map.factions[f].capital;
        let mut around = vec![capital];
        around.extend(
            map.neighbours(capital)
                .map(|(_, n)| n)
                .filter(|&n| map.faction_of(n) == Some(f)),
        );
        for k in 0..ARMOR_EACH {
            map.divisions.push(Division {
                faction: f,
                unit: Unit::Armor,
                name: format!("{} Armored", ordinal(k + 1)),
                at: around[k % around.len()],
                army: first_army + k * ARMIES_EACH / ARMOR_EACH,
            });
        }
    }
    reserves(map, rules);
}

/// 진영마다 인력 풀과 장비 비축을 채운다: 그 진영 사단들의 정원 합의 [`RESERVE_SHARE`]‰
/// (버림). 처음 사단은 가득 찬 채 시작하므로 풀과 비축은 군 밖에 쌓아 둔 예비다(m2-plan.md §6.6).
fn reserves(map: &mut Map, rules: &Rules) {
    for (f, faction) in map.factions.iter_mut().enumerate() {
        let mut manpower = 0;
        // 모든 장비 종류를 0으로 넣고 시작한다. 시나리오에는 0인 종류도 쓴다.
        let mut equipment: BTreeMap<String, i64> = rules
            .unit_types
            .values()
            .flat_map(|c| c.equipment.keys())
            .map(|key| (key.clone(), 0))
            .collect();
        for d in map.divisions.iter().filter(|d| d.faction == f) {
            let complement = &rules.unit_types[d.unit.key()];
            manpower += complement.manpower;
            for (key, n) in &complement.equipment {
                *equipment.entry(key.clone()).or_default() += n;
            }
        }
        faction.manpower = manpower * RESERVE_SHARE / 1000;
        faction.stockpile = equipment
            .into_iter()
            .map(|(key, n)| (key, n * RESERVE_SHARE / 1000))
            .collect();
    }
}

/// 영어 서수: 1st, 2nd, 3rd, 4th, 11th, 12th, 13th, 21st.
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinals() {
        let got: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111, 112]
            .into_iter()
            .map(ordinal)
            .collect();
        assert_eq!(
            got,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st",
                "111th", "112th"
            ]
        );
    }
}
