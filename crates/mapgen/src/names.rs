//! 이름. 음절을 이어 가상의 지명을 만든다(land-war-plan.md §4의 9번).
//!
//! 실제 지명이나 다른 게임의 명칭을 가져다 쓰지 않는다. 음절을 잇다 보면 우연히 실제
//! 지명이 될 수 있어서(Boston, Milan), 잘 알려진 지명의 목록(`real_names.txt`)에 있는
//! 이름은 만들지 않는다.

use std::collections::BTreeSet;

use sim::SplitMix64;

use crate::choose::pick;
use crate::map::Map;

/// 음절의 첫소리. 빈 것은 모음으로 시작하는 음절이다.
pub(crate) const ONSETS: [&str; 26] = [
    "b", "br", "c", "d", "dr", "f", "g", "gr", "h", "k", "kr", "l", "m", "n", "p", "r", "s", "st",
    "t", "th", "tr", "v", "w", "z", "", "",
];
/// 음절의 가운데소리. 같은 것을 두 번 넣어 자주 나오게 한다.
pub(crate) const VOWELS: [&str; 12] = [
    "a", "e", "i", "o", "u", "a", "e", "o", "ae", "ei", "ou", "ia",
];
/// 음절의 끝소리.
pub(crate) const CODAS: [&str; 13] = [
    "", "", "", "n", "r", "s", "l", "m", "th", "nd", "rk", "st", "ld",
];
/// 낱말 끝에 붙이는 꼬리.
pub(crate) const ENDINGS: [&str; 14] = [
    "", "", "", "", "ford", "mere", "holm", "vale", "wick", "dal", "mar", "stad", "ria", "ton",
];
/// 진영 이름의 둘째 낱말.
const FACTION_KINDS: [&str; 8] = [
    "League",
    "Pact",
    "Union",
    "Federation",
    "Directorate",
    "Commonwealth",
    "Compact",
    "Concord",
];
/// 이름의 가장 긴 길이(글자).
const MAX_LENGTH: usize = 12;

/// 만들지 않는 실제 지명. 소문자.
pub(crate) fn real_names() -> BTreeSet<&'static str> {
    include_str!("real_names.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// 이름을 짓는 것. 한 번 준 이름은 다시 주지 않는다.
pub(crate) struct Namer {
    used: BTreeSet<String>,
    real: BTreeSet<&'static str>,
}

impl Namer {
    pub fn new() -> Self {
        Namer {
            used: BTreeSet::new(),
            real: real_names(),
        }
    }

    /// 목록에서 하나를 고른다.
    fn choose(rng: &mut SplitMix64, list: &[&'static str]) -> &'static str {
        list[pick(rng, list.len())]
    }

    /// 음절 `syllables`개의 낱말(소문자). 끝소리는 마지막 음절에는 늘, 다른 음절에는
    /// 셋에 하나꼴로 붙는다.
    fn word(rng: &mut SplitMix64, syllables: usize) -> String {
        let mut word = String::new();
        for i in 0..syllables {
            word.push_str(Self::choose(rng, &ONSETS));
            word.push_str(Self::choose(rng, &VOWELS));
            if i == syllables - 1 || pick(rng, 3) == 0 {
                word.push_str(Self::choose(rng, &CODAS));
            }
        }
        word
    }

    /// 새 이름 하나: 두세 음절, 짧으면 꼬리가 붙기도 하고, 첫 글자는 대문자다.
    pub fn name(&mut self, rng: &mut SplitMix64) -> String {
        loop {
            let syllables = 2 + pick(rng, 2);
            let mut word = Self::word(rng, syllables);
            if word.len() < 4 {
                continue;
            }
            let ending = Self::choose(rng, &ENDINGS);
            if word.len() < 7 {
                word.push_str(ending);
            }
            let name = capitalize(&word);
            if self.is_free(&name) {
                self.used.insert(name.clone());
                return name;
            }
        }
    }

    /// `name`을 다음 이름으로 줄 수 있는가: 짧고, 처음이고, 잘 알려진 실제 지명이 아니다.
    pub fn is_free(&self, name: &str) -> bool {
        name.len() <= MAX_LENGTH
            && !self.used.contains(name)
            && !self.real.contains(name.to_lowercase().as_str())
    }

    /// 진영의 이름과 키: `Veldora Pact`와 `veldora`.
    pub fn faction(&mut self, rng: &mut SplitMix64) -> (String, String) {
        let base = self.name(rng);
        let kind = Self::choose(rng, &FACTION_KINDS);
        (format!("{base} {kind}"), base.to_lowercase())
    }
}

/// 첫 글자를 대문자로. 이름은 모두 ASCII 소문자로 만든다.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// 프로빈스, 호수, 주, 진영에 키와 이름을 붙인다.
///
/// 키는 번호를 0으로 채운 같은 폭의 글이다(`p0001`, `s01`). 육지 프로빈스는 저마다, 호수는
/// 호수 전체가 이름 하나를 받는다(클라이언트가 이름마다 한 번 적는다). 바다에는 이름이 없다.
pub(crate) fn names(rng: &mut SplitMix64, map: &mut Map, lakes: &[Vec<usize>]) {
    let mut namer = Namer::new();
    let width = map.provinces.len().to_string().len();
    for (i, province) in map.provinces.iter_mut().enumerate() {
        province.key = format!("p{:0width$}", i + 1);
        if province.terrain.is_land() {
            province.name = namer.name(rng);
        }
    }
    for lake in lakes {
        let name = format!("Lake {}", namer.name(rng));
        for &p in lake {
            map.provinces[p].name = name.clone();
        }
    }
    let width = map.states.len().to_string().len();
    for (s, state) in map.states.iter_mut().enumerate() {
        state.key = format!("s{:0width$}", s + 1);
        state.name = namer.name(rng);
    }
    for faction in &mut map.factions {
        (faction.name, faction.key) = namer.faction(rng);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 음절로 `word`(소문자)를 만들 수 있는가: 두세 음절(첫소리 + 가운데소리 + 끝소리),
    /// 또는 일곱 글자 미만의 그런 낱말에 꼬리.
    fn spellable(word: &str) -> bool {
        fn syllables(rest: &str, count: usize) -> bool {
            if rest.is_empty() {
                return (2..=3).contains(&count);
            }
            if count == 3 {
                return false;
            }
            ONSETS.iter().any(|onset| {
                let Some(rest) = rest.strip_prefix(onset) else {
                    return false;
                };
                VOWELS.iter().any(|vowel| {
                    let Some(rest) = rest.strip_prefix(vowel) else {
                        return false;
                    };
                    CODAS.iter().any(|coda| {
                        rest.strip_prefix(coda)
                            .is_some_and(|rest| syllables(rest, count + 1))
                    })
                })
            })
        }
        if word.len() > MAX_LENGTH {
            return false;
        }
        if word.len() >= 4 && syllables(word, 0) {
            return true;
        }
        ENDINGS.iter().filter(|e| !e.is_empty()).any(|ending| {
            word.strip_suffix(ending)
                .is_some_and(|stem| (4..7).contains(&stem.len()) && syllables(stem, 0))
        })
    }

    #[test]
    fn no_real_place_names() {
        let namer = Namer::new();
        let real = real_names();
        let mut can = 0;
        for &name in &real {
            assert!(
                name.chars().all(|c| c.is_ascii_lowercase()),
                "{name:?}: the list holds lower-case letters only"
            );
            assert!(!namer.is_free(&capitalize(name)), "{name:?} would be given");
            if spellable(name) {
                can += 1;
            }
        }
        // 음절로 만들 수 있는 실제 지명들: 목록이 막는다.
        for name in ["boston", "milan", "dover", "berlin", "paris", "london"] {
            assert!(spellable(name) && real.contains(name), "{name}");
        }
        assert!(!spellable("tokyo") && spellable("veldora"));
        assert!(namer.is_free("Veldora"));
        assert!(
            can > 300,
            "{can} of {} real names are spellable",
            real.len()
        );
    }

    #[test]
    fn names_are_new_and_spellable() {
        let mut rng = SplitMix64::new(9);
        let mut namer = Namer::new();
        let mut seen = BTreeSet::new();
        for _ in 0..2_000 {
            let name = namer.name(&mut rng);
            assert!(spellable(&name.to_lowercase()), "{name}");
            assert!(seen.insert(name));
        }
    }

    /// 호수는 칸마다 호수 전체의 이름을 단다. 생성 맵에는 호수가 드물어서(기본 옵션의 시드
    /// 1~12에 없다) 호수를 직접 준다.
    #[test]
    fn lakes_are_named_whole_and_a_closed_bay_is_no_port() {
        use crate::geometry::Point;
        use crate::map::{Province, Terrain};
        let province = |terrain| Province {
            key: String::new(),
            name: String::new(),
            terrain,
            at: Point { x: 0, y: 0 },
            state: None,
            hub: 0,
            factory: 0,
            coast: false,
        };
        let terrains = [
            Terrain::Plains,
            Terrain::Lake,
            Terrain::Lake,
            Terrain::Lake,
            Terrain::Sea,
            Terrain::Lake,
            Terrain::Sea,
        ];
        let mut map = Map {
            name: "lakes".to_string(),
            seed: 1,
            land: 1,
            symmetric: false,
            geo: None,
            geometry: sim::world::MapGeometry {
                spacing: 40,
                vertices: Vec::new(),
                polygons: Vec::new(),
            },
            width: 100,
            height: 100,
            provinces: terrains.map(province).to_vec(),
            edges: Vec::new(),
            states: Vec::new(),
            factions: Vec::new(),
            armies: Vec::new(),
            divisions: Vec::new(),
            edges_of: vec![Vec::new(); terrains.len()],
            seas_of: Vec::new(),
            open_seas: Vec::new(),
        };
        names(&mut SplitMix64::new(1), &mut map, &[vec![1, 2, 3], vec![5]]);
        let name = |p: usize| map.provinces[p].name.as_str();
        assert!(name(1).starts_with("Lake ") && name(5).starts_with("Lake ") && name(1) != name(5));
        assert_eq!((name(2), name(3)), (name(1), name(1)));
        assert_eq!((name(4), name(6)), ("", ""), "sea cells get no name");
        assert!(!name(0).is_empty());

        // 항구인지는 닿은 바다가 다른 바다로 이어지는가로 가리고, 막힌 바다는 앞바다로 맨 나중에 고른다.
        map.seas_of = vec![Vec::new(); terrains.len()];
        map.open_seas = vec![false; terrains.len()];
        map.seas_of[0] = vec![4];
        assert!(!map.is_harbor(0));
        assert_eq!(map.roadstead(0), Some(4));
        map.seas_of[0] = vec![4, 6];
        map.open_seas[6] = true;
        assert!(map.is_harbor(0));
        assert_eq!(map.roadstead(0), Some(6));
    }
}
