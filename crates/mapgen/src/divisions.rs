//! 처음 배치. 진영마다 보병을 국경을 따라, 기갑을 수도 둘레에 둔다
//! (land-war-plan.md §4의 10번).

use crate::map::{Division, Map, Unit};

/// 진영마다 보병 사단의 수.
pub const INFANTRY_EACH: usize = 24;
/// 진영마다 기갑 사단의 수.
pub const ARMOR_EACH: usize = 6;

/// 처음 사단을 놓는다. 쓰는 유닛 타입(`infantry`, `armor`)은 `data/units.yaml`에 있어야
/// 한다(`Rules::check`).
pub(crate) fn divisions(map: &mut Map) {
    for f in 0..map.factions.len() {
        // 국경: 다른 진영의 육지와 간선으로 이어진 이 진영의 육지. 번호 순.
        let border: Vec<usize> = map
            .land_provinces()
            .filter(|&p| map.faction_of(p) == Some(f))
            .filter(|&p| map.neighbours(p).any(|(_, n)| map.faction_of(n) != Some(f)))
            .collect();
        // 국경을 따라 고르게 펼친다. 국경이 사단보다 짧으면 한 프로빈스에 여럿을 두어,
        // 어느 진영이나 같은 수로 시작한다.
        if !border.is_empty() {
            for k in 0..INFANTRY_EACH {
                map.divisions.push(Division {
                    faction: f,
                    unit: Unit::Infantry,
                    name: format!("{} Infantry", ordinal(k + 1)),
                    at: border[k * border.len() / INFANTRY_EACH],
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
            });
        }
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
