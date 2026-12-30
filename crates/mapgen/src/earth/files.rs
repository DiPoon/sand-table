//! 지리 자료(`data/geo/<이름>/`)를 읽는다.
//!
//! 자료는 두 가지다. `data/geo/extract.py`가 공개 원자료에서 뽑은 것(격자 넷, 도시, 강,
//! 경위선)과 사람이 정한 표(`setup.yaml`: 나라의 묶음, 해협, 습지, 시설, 군단)다. 뽑은 것은
//! 이미 평면에 투영한 실제 km라, 생성기는 삼각함수 없이 정수만으로 읽는다. 사람이 쓰는 표의
//! 위도와 경도는 경위선의 표([`Graticule`])에서 이웃한 네 점 사이를 나눠 옮긴다.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use sim::Army;

use crate::earth::cut::Cut;
use crate::economy::MAX_FACTORY;
use crate::geometry::{Point, divide_rounded};
use crate::options::{MAX_SPACING, MIN_SPACING, NAME_RULE, valid_name};

/// 바다와 호수의 번호(`region.pgm`). 그 뒤는 [`Frame::regions`]의 차례다.
pub(crate) const SEA: u16 = 0;
pub(crate) const LAKE: u16 = 1;

/// 지리 자료를 읽지 못한 까닭.
#[derive(Debug, thiserror::Error)]
pub enum GeoError {
    /// 지리 자료의 이름이 `geo/` 아래의 이름이 아니다.
    #[error("--geo {0:?}: {NAME_RULE}")]
    BadName(String),
    /// 파일을 읽지 못했다.
    #[error("{}: {reason}", path.display())]
    Read {
        /// 읽던 파일.
        path: PathBuf,
        /// 운영체제가 알린 오류.
        reason: std::io::Error,
    },
    /// 파일의 모양이 다르다.
    #[error("{}: {reason}", path.display())]
    Parse {
        /// 읽던 파일.
        path: PathBuf,
        /// 무엇이 다른가.
        reason: String,
    },
    /// 표의 내용이 서로 맞지 않는다.
    #[error("setup.yaml: {0}")]
    Setup(String),
}

/// 지도 하나의 지리 자료.
#[derive(Debug, Clone)]
pub struct Geography {
    /// 디렉토리의 이름.
    pub(crate) name: String,
    pub(crate) frame: Frame,
    /// 육지의 몫. 0(물)~200(땅).
    pub(crate) land: Grid,
    /// 0은 바다, 1은 호수, 2부터는 [`Frame::regions`]의 차례.
    pub(crate) region: Grid,
    /// 한 칸 안의 높낮이(10m 단위).
    pub(crate) relief: Grid,
    /// 나무의 몫(100분의 몇).
    pub(crate) trees: Grid,
    /// 도시. 사람이 많은 순.
    pub(crate) cities: Vec<City>,
    /// 강. 큰 것부터.
    pub(crate) rivers: Vec<Stream>,
    pub(crate) setup: Setup,
}

/// 격자 하나. 왼쪽 위에서 오른쪽으로, 아래로.
#[derive(Debug, Clone)]
pub(crate) struct Grid {
    pub width: usize,
    pub height: usize,
    pub values: Vec<u16>,
}

/// `frame.yaml`: 지도의 범위와 격자의 뜻. 길이는 모두 실제 km다.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub width: i64,
    pub height: i64,
    /// 격자 한 칸의 km.
    pub pixel: i64,
    /// `[나라의 부호, 행정구역의 부호, 이름]`.
    pub regions: Vec<(String, String, String)>,
    /// `[이름, x, y]`.
    pub lakes: Vec<(String, i64, i64)>,
    pub graticule: Graticule,
}

/// 위도와 경도가 정수인 점들의 자리.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Graticule {
    pub south: i64,
    pub west: i64,
    pub rows: Vec<Vec<[i64; 2]>>,
}

/// 한 항구의 처음 군함이 이보다 많지 않다.
const MAX_FLEET: u32 = 50;

/// 도시 하나: `[영어 이름, 한국어 이름, 나라의 부호, 인구, x, y]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(from = "(String, String, String, i64, i64, i64)")]
pub(crate) struct City {
    /// 영어 이름. `setup.yaml`이 이것으로 가리킨다.
    pub key: String,
    /// 한국어 이름.
    pub name: String,
    /// 나라의 부호.
    pub country: String,
    /// 실제 km.
    pub at: Point,
}

impl From<(String, String, String, i64, i64, i64)> for City {
    fn from((key, name, country, _people, x, y): (String, String, String, i64, i64, i64)) -> Self {
        City {
            key,
            name,
            country,
            at: Point { x, y },
        }
    }
}

/// 강의 한 구간: `[등급(작을수록 크다), 이름, [x, y, x, y, …]]`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Stream(pub i64, pub String, pub Vec<i64>);

/// `setup.yaml`: 사람이 정한 것.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setup {
    /// 자료를 다른 지도에서 잘라 쓴다. 적지 않으면 같은 폴더의 자료 전체다.
    pub cut: Option<Cut>,
    pub scale: Scale,
    pub countries: Vec<Country>,
    pub straits: Vec<Strait>,
    pub marshes: Vec<Marsh>,
    /// 자료에 없는 마을. 칸에 이름을 붙이는 데만 쓴다.
    #[serde(default)]
    pub towns: Vec<Town>,
    /// 자료의 이름 → 지도에 적을 이름.
    pub names: BTreeMap<String, String>,
}

/// 실제 거리와 지도의 거리. 실제 `real` km가 지도의 `map` km이고, 이웃한 칸의 간격이다.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scale {
    pub map: i64,
    pub real: i64,
}

/// 나라 하나.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Country {
    /// 시나리오에서 이 나라를 가리키는 열쇠. 지도의 이름과 같은 글자만 쓴다([`valid_name`]).
    pub id: String,
    pub name: String,
    /// 사람이 없을 때 상대가 이 나라를 이끄는 방침.
    pub policy: data::Policy,
    /// 이 나라가 가진 땅: 나라의 부호(`POL`)나 행정구역의 부호(`RU-KGD`). 행정구역이 먼저다.
    pub land: Vec<String>,
    /// 중심 도시. 철도가 여기서 뻗고, 허브가 가장 크다. `factories`에 있어야 한다.
    pub center: String,
    /// 도시마다 생산 시설의 레벨. 이 도시들에는 허브도 놓인다.
    pub factories: BTreeMap<String, u32>,
    /// 처음 군단이 서는 국경들.
    pub corps: Vec<Border>,
    /// 항구마다 그 앞바다에 있는 처음 군함의 수. 바다에 닿은 도시라야 하고, 거기에 허브가 놓인다.
    #[serde(default)]
    pub fleet: BTreeMap<String, u32>,
}

/// 군단이 서는 국경.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Border {
    /// 마주 보는 나라.
    pub facing: String,
    /// 군단의 수.
    pub count: usize,
    /// 이 도시가 있는 땅덩어리의 국경이다. 적지 않으면 중심 도시다. 바다 건너에도 땅이 있는 나라는 같은
    /// 나라와 여러 곳에서 맞닿는다.
    pub near: Option<String>,
    /// 바다 건너의 나라를 마주 보고 해안에 선다. 그 나라에 닿은 바다가 닿는 칸들이다.
    #[serde(default)]
    pub overseas: bool,
}

/// 좁은 해협. 두 자리에 육지 칸이 하나씩, 그 가운데에 바다 칸이 하나 놓인다. 바다 칸은 양쪽 바다를 잇는다.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Strait {
    pub name: String,
    pub between: [Degrees; 2],
    /// 그 두 칸의 이름.
    pub names: [String; 2],
}

/// 습지: 자리와 반지름(실제 km).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Marsh {
    pub name: String,
    pub at: Degrees,
    pub radius: i64,
}

/// 표에 적는 마을 하나.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Town {
    pub name: String,
    pub at: Degrees,
}

/// `51.15N 1.1E`처럼 적은 자리. 1/1,000도로 읽는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Degrees {
    pub north: i64,
    pub east: i64,
}

impl TryFrom<String> for Degrees {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let bad = || format!("{text:?}: write a place as \"51.15N 1.1E\"");
        let (lat, lon) = text.split_once(' ').ok_or_else(bad)?;
        let read = |word: &str, plus: char, minus: char| -> Option<i64> {
            let sign = match word.chars().last()? {
                c if c == plus => 1,
                c if c == minus => -1,
                _ => return None,
            };
            let number = &word[..word.len() - 1];
            let (whole, part) = number.split_once('.').unwrap_or((number, ""));
            let digits = |t: &str| t.chars().all(|c| c.is_ascii_digit());
            if whole.is_empty() || !digits(whole) || !digits(part) || part.len() > 3 {
                return None;
            }
            let thousandths: i64 = format!("{part:0<3}").parse().ok()?;
            Some(sign * (whole.parse::<i64>().ok()? * 1000 + thousandths))
        };
        Ok(Degrees {
            north: read(lat, 'N', 'S').ok_or_else(bad)?,
            east: read(lon, 'E', 'W').ok_or_else(bad)?,
        })
    }
}

impl Graticule {
    /// 위도와 경도의 자리(실제 km). 표에 없는 곳이면 `None`.
    ///
    /// 둘레의 네 점 사이를 나눈다. 1도 안에서 투영이 굽은 만큼(1km 안쪽)만 다르다.
    pub fn place(&self, at: Degrees) -> Option<Point> {
        let (north, east) = (at.north - self.south * 1000, at.east - self.west * 1000);
        let corner = |row: i64, column: i64| -> Option<[i64; 2]> {
            let row = self.rows.get(usize::try_from(row).ok()?)?;
            row.get(usize::try_from(column).ok()?).copied()
        };
        let (row, up) = (north.div_euclid(1000), north.rem_euclid(1000));
        let (column, right) = (east.div_euclid(1000), east.rem_euclid(1000));
        let corners = [
            (corner(row, column)?, (1000 - up) * (1000 - right)),
            (corner(row, column + 1)?, (1000 - up) * right),
            (corner(row + 1, column)?, up * (1000 - right)),
            (corner(row + 1, column + 1)?, up * right),
        ];
        let blend = |k: usize| {
            let sum: i64 = corners.iter().map(|(c, weight)| c[k] * weight).sum();
            round(sum, 1_000_000)
        };
        Some(Point {
            x: blend(0),
            y: blend(1),
        })
    }
}

/// `n / d`를 가장 가까운 정수로.
pub(crate) fn round(n: i64, d: i64) -> i64 {
    i64::try_from(divide_rounded(n.into(), d.into())).expect("i64의 몫은 i64에 들어간다")
}

impl Scale {
    /// 실제 km의 자리를 지도의 km로.
    pub fn to_map(self, at: Point) -> Point {
        Point {
            x: round(at.x * self.map, self.real),
            y: round(at.y * self.map, self.real),
        }
    }
}

impl Geography {
    /// `<data>/geo/<name>/`을 읽고, 표가 자료와 맞는지 본다. `name`은 경로가 아니라 이름이고,
    /// 만든 파일의 첫 줄에 따옴표 없이 적힌다. 그래서 지도의 이름과 같은 글자만 받는다.
    pub fn read(data: &Path, name: &str) -> Result<Geography, GeoError> {
        if !valid_name(name) {
            return Err(GeoError::BadName(name.to_string()));
        }
        let home = data.join("geo").join(name);
        let setup: Setup = yaml(&home.join("setup.yaml"))?;
        // 뽑은 자료는 같은 폴더에 있거나, 잘라 쓰는 지도의 폴더에 있다.
        let dir = match &setup.cut {
            None => home,
            Some(Cut { from, .. }) if valid_name(from) => data.join("geo").join(from),
            Some(Cut { from, .. }) => {
                return Err(GeoError::Setup(format!("cut from {from:?}: {NAME_RULE}")));
            }
        };
        let frame: Frame = yaml(&dir.join("frame.yaml"))?;
        let grid = |file: &str| -> Result<Grid, GeoError> {
            let path = dir.join(file);
            let bytes = read(&path)?;
            let size = [frame.width / frame.pixel, frame.height / frame.pixel];
            pgm(&bytes)
                .filter(|g| [g.width, g.height].map(|n| i64::try_from(n).ok()) == size.map(Some))
                .ok_or_else(|| GeoError::Parse {
                    path,
                    reason: format!("not a binary PGM of {} x {}", size[0], size[1]),
                })
        };
        let mut geography = Geography {
            name: name.to_string(),
            land: grid("land.pgm")?,
            region: grid("region.pgm")?,
            relief: grid("relief.pgm")?,
            trees: grid("trees.pgm")?,
            cities: yaml(&dir.join("cities.yaml"))?,
            rivers: yaml(&dir.join("rivers.yaml"))?,
            setup,
            frame,
        };
        if let Some(cut) = geography.setup.cut.clone() {
            cut.check(&geography.frame).map_err(GeoError::Setup)?;
            cut.apply(&mut geography);
        }
        geography.check()?;
        // 사람이 많은 순이라 맨 뒤에 둔다: 자료의 도시가 든 칸의 이름은 바뀌지 않는다.
        for Town { name, at } in &geography.setup.towns {
            let at = geography.frame.graticule.place(*at);
            geography.cities.push(City {
                key: name.clone(),
                name: name.clone(),
                country: String::new(),
                at: at.expect("방금 확인한 자리"),
            });
        }
        Ok(geography)
    }

    /// 표의 나라, 도시, 자리가 자료에 있는가.
    fn check(&self) -> Result<(), GeoError> {
        let wrong = |text: String| Err(GeoError::Setup(text));
        let Setup {
            cut: _,
            scale,
            countries,
            straits,
            marshes,
            towns,
            names,
        } = &self.setup;
        // 지도와 시나리오의 한 줄에 그대로 쓰는 글이다.
        let texts = (self.cities.iter().map(|c| &c.name))
            .chain(self.frame.regions.iter().map(|(_, _, name)| name))
            .chain(self.frame.lakes.iter().map(|(name, _, _)| name))
            .chain(countries.iter().map(|c| &c.name))
            .chain(straits.iter().flat_map(|s| &s.names))
            .chain(towns.iter().map(|t| &t.name))
            .chain(names.values());
        if let Some(text) = texts.into_iter().find(|t| t.chars().any(char::is_control)) {
            return wrong(format!("{text:?}: no control characters in names"));
        }
        let spacings = i64::from(MIN_SPACING)..=i64::from(MAX_SPACING);
        if !spacings.contains(&scale.map) || !(1..=10_000).contains(&scale.real) {
            return wrong(format!(
                "scale: map must be {MIN_SPACING} to {MAX_SPACING} and real 1 to 10000"
            ));
        }
        let known = |code: &String| {
            let regions = &self.frame.regions;
            !code.is_empty() && regions.iter().any(|(a, b, _)| a == code || b == code)
        };
        // 나라의 ID는 시나리오가 따옴표 없이 적고, 군단과 사단이 나라를 가리키는 열쇠다.
        let mut ids = BTreeSet::new();
        for Country { id, .. } in countries {
            if !valid_name(id) {
                return wrong(format!("country id {id:?}: {NAME_RULE}"));
            }
            if !ids.insert(id) {
                return wrong(format!("two countries have the id {id:?}"));
            }
        }
        let mut taken: BTreeMap<&String, &String> = BTreeMap::new();
        for c in countries {
            for code in &c.land {
                if !known(code) {
                    return wrong(format!("{}: no land {code:?} on this map", c.id));
                }
                if let Some(other) = taken.insert(code, &c.id) {
                    return wrong(format!("{code:?} is given to both {other} and {}", c.id));
                }
            }
            if !c.factories.contains_key(&c.center) {
                return wrong(format!("{}: the center needs a factory", c.id));
            }
            for (city, level) in &c.factories {
                if self.city(city).is_none() {
                    return wrong(format!("{}: no city {city:?} on this map", c.id));
                }
                if !(1..=MAX_FACTORY).contains(level) {
                    return wrong(format!("{city}: a factory is level 1 to {MAX_FACTORY}"));
                }
            }
            // 큰 수를 적어도 넘치지 않게 더한다.
            let corps = (c.corps.iter()).fold(0, |sum: usize, b| sum.saturating_add(b.count));
            if corps > Army::MAX_CORPS {
                let most = Army::MAX_CORPS;
                return wrong(format!("{}: {corps} corps, more than {most}", c.id));
            }
            for border in &c.corps {
                let other = &border.facing;
                if other == &c.id || !countries.iter().any(|o| &o.id == other) {
                    return wrong(format!("{}: corps face unknown {other:?}", c.id));
                }
                // 그 나라의 땅에 있는지는 나중에 본다(corps.rs).
                if let Some(city) = border
                    .near
                    .as_ref()
                    .filter(|&city| self.city(city).is_none())
                {
                    return wrong(format!("{}: no city {city:?} on this map", c.id));
                }
            }
            for (city, &count) in &c.fleet {
                if self.city(city).is_none() {
                    return wrong(format!("{}: no city {city:?} on this map", c.id));
                }
                if !(1..=MAX_FLEET).contains(&count) {
                    return wrong(format!("{city}: a fleet has 1 to {MAX_FLEET} warships"));
                }
            }
        }
        let places = straits
            .iter()
            .flat_map(|s| s.between.iter().map(move |&at| (&s.name, at)))
            .chain(marshes.iter().map(|m| (&m.name, m.at)))
            .chain(towns.iter().map(|t| (&t.name, t.at)));
        for (name, at) in places {
            let inside = |p: Point| {
                (0..self.frame.width).contains(&p.x) && (0..self.frame.height).contains(&p.y)
            };
            if !self.frame.graticule.place(at).is_some_and(inside) {
                return wrong(format!("{name} is off the map"));
            }
        }
        Ok(())
    }

    /// 자료의 이름 `name`을 지도에 어떻게 적는가.
    pub(crate) fn shown<'a>(&'a self, name: &'a String) -> &'a String {
        self.setup.names.get(name).unwrap_or(name)
    }

    /// 영어 이름이 `name`인 가장 큰 도시.
    pub(crate) fn city(&self, name: &str) -> Option<&City> {
        self.cities.iter().find(|c| c.key == name)
    }
}

fn read(path: &Path) -> Result<Vec<u8>, GeoError> {
    fs::read(path).map_err(|reason| GeoError::Read {
        path: path.to_path_buf(),
        reason,
    })
}

fn yaml<T: DeserializeOwned>(path: &Path) -> Result<T, GeoError> {
    let bytes = read(path)?;
    let wrong = |reason: String| GeoError::Parse {
        path: path.to_path_buf(),
        reason,
    };
    let text = String::from_utf8(bytes).map_err(|e| wrong(e.to_string()))?;
    let mut options = serde_saphyr::Options::default();
    options.budget = None; // 레포에 커밋한 파일이다(data 크레이트의 read_yaml과 같다)
    serde_saphyr::from_str_with_options(&text, options).map_err(|e| wrong(e.to_string()))
}

/// 이진 PGM(`P5`): 글 세 줄(표시, 크기, 가장 큰 값) 뒤에 수가 이어진다. 255가 넘는 값이 있으면
/// 수마다 두 바이트(큰 자리 먼저)다. 우리가 쓴 모양만 읽는다(주석 없음).
fn pgm(bytes: &[u8]) -> Option<Grid> {
    let mut parts = bytes.splitn(4, |&b| b == b'\n');
    let mut line = || std::str::from_utf8(parts.next()?).ok();
    if line()? != "P5" {
        return None;
    }
    let (width, height) = line()?.split_once(' ')?;
    let (width, height): (usize, usize) = (width.parse().ok()?, height.parse().ok()?);
    let most: u16 = line()?.parse().ok()?;
    let rest = parts.next()?;
    let values: Vec<u16> = if most > 255 {
        rest.as_chunks()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect()
    } else {
        rest.iter().map(|&b| u16::from(b)).collect()
    };
    let whole = values.len() == width.checked_mul(height)?
        && rest.len() == values.len() * if most > 255 { 2 } else { 1 };
    whole.then_some(Grid {
        width,
        height,
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees() {
        let read = |t: &str| Degrees::try_from(t.to_string());
        assert_eq!(
            read("51.15N 1.1E"),
            Ok(Degrees {
                north: 51_150,
                east: 1_100
            })
        );
        assert_eq!(
            read("36N 5.625W"),
            Ok(Degrees {
                north: 36_000,
                east: -5_625
            })
        );
        for bad in [
            "",
            "51.15 1.1",
            "51.15N",
            "N E",
            "1.2345N 1E",
            "1E 1N",
            "-1N 1E",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn pictures() {
        let small = pgm(b"P5\n2 1\n255\n\x01\n").unwrap();
        assert_eq!((small.width, small.values), (2, vec![1, 10]));
        let wide = pgm(b"P5\n1 2\n300\n\x01\x00\x00\x02").unwrap();
        assert_eq!((wide.height, wide.values), (2, vec![256, 2]));
        assert!(pgm(b"P5\n2 2\n255\n\x01\x02\x03").is_none());
        assert!(pgm(b"P2\n1 1\n255\n1").is_none());
    }

    #[test]
    fn between_whole_degrees() {
        let graticule = Graticule {
            south: 50,
            west: 0,
            rows: vec![vec![[0, 100], [60, 100]], vec![[10, 0], [70, 0]]],
        };
        let place = |t: &str| graticule.place(Degrees::try_from(t.to_string()).unwrap());
        assert_eq!(place("50.5N 0.5E"), Some(Point { x: 35, y: 50 }));
        assert_eq!(place("49.9N 0.5E"), None);
        assert_eq!(place("50.5N 1.5E"), None);
    }
}
