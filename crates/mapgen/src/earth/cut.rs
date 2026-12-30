//! 다른 지도의 자료에서 한 부분을 잘라 쓴다.
//!
//! 전역 하나짜리 지도는 큰 지도와 같은 땅이다. 그래서 자료를 따로 두지 않고, `setup.yaml`의 `cut`에 어느
//! 지도의 어느 부분인지만 적는다. 자른 뒤의 [`Geography`]는 처음부터 그 범위로 뽑은 것과 모양이 같아, 뒤의
//! 단계는 잘랐는지 모른다.

use serde::Deserialize;

use crate::earth::files::{City, Frame, Geography, Grid, LAKE, SEA, Stream};
use crate::earth::terrain::HALF;
use crate::geometry::Point;

/// `setup.yaml`의 `cut`: 어느 자료의 어느 부분인가.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cut {
    /// 자료가 있는 지도: `geo/` 아래의 이름.
    pub from: String,
    /// 그 지도의 왼쪽 위에서 잰 범위(실제 km). 격자 한 칸의 배수다.
    pub west: i64,
    pub north: i64,
    pub east: i64,
    pub south: i64,
    /// 남길 땅: 나라의 부호. 범위에 든 다른 나라의 땅은 바다가 된다.
    pub land: Vec<String>,
}

impl Cut {
    /// 범위와 나라가 `frame`에 맞는가. 맞지 않으면 까닭을 돌려준다.
    pub fn check(&self, frame: &Frame) -> Result<(), String> {
        let ordered = 0 <= self.west
            && self.west < self.east
            && self.east <= frame.width
            && 0 <= self.north
            && self.north < self.south
            && self.south <= frame.height;
        let sides = [self.west, self.north, self.east, self.south];
        if !ordered || sides.iter().any(|side| side % frame.pixel != 0) {
            return Err(format!(
                "cut: west, north, east and south must be multiples of {} within the {} x {} km of {}",
                frame.pixel, frame.width, frame.height, self.from
            ));
        }
        let known = |code: &String| frame.regions.iter().any(|(country, _, _)| country == code);
        match self.land.iter().find(|&code| !known(code)) {
            Some(code) => Err(format!("cut: no country {code:?} on {}", self.from)),
            None => Ok(()),
        }
    }

    /// `geo`를 자른다. [`Cut::check`]를 지난 다음에 부른다.
    pub fn apply(&self, geo: &mut Geography) {
        let kept: Vec<bool> = (geo.frame.regions.iter())
            .map(|(country, _, _)| self.land.contains(country))
            .collect();
        // 남기지 않는 땅은 바다다. 육지의 몫까지 지워야 해안을 맞출 때 그 땅이 보이지 않는다.
        for (region, land) in geo.region.values.iter_mut().zip(&mut geo.land.values) {
            let country = usize::from(*region).checked_sub(usize::from(LAKE) + 1);
            if country.is_some_and(|country| !kept[country]) {
                *region = SEA;
                *land = (*land).min(HALF - 1);
            }
        }
        for grid in [
            &mut geo.land,
            &mut geo.region,
            &mut geo.relief,
            &mut geo.trees,
        ] {
            *grid = self.crop(grid, geo.frame.pixel);
        }

        let frame = &mut geo.frame;
        frame.width = self.east - self.west;
        frame.height = self.south - self.north;
        // 행정구역의 번호는 그대로 쓴다. 남기지 않은 나라의 것은 가리킬 수 없게 부호를 지운다.
        for (region, kept) in frame.regions.iter_mut().zip(kept) {
            if !kept {
                region.0.clear();
                region.1.clear();
            }
        }
        frame.lakes.retain_mut(|(_, x, y)| self.shift(x, y));
        for [x, y] in frame.graticule.rows.iter_mut().flatten() {
            self.shift(x, y); // 범위 밖의 점도 남긴다: 가장자리의 자리는 그 사이를 나눠 찾는다
        }
        geo.cities.retain_mut(|City { at, country, .. }| {
            self.shift(&mut at.x, &mut at.y) && self.land.contains(country)
        });
        geo.rivers = (geo.rivers.iter())
            .flat_map(|river| self.reaches(river))
            .collect();
    }

    /// 범위에 든 픽셀만.
    fn crop(&self, grid: &Grid, pixel: i64) -> Grid {
        let count = |km: i64| usize::try_from(km / pixel).expect("범위를 확인했다");
        let (west, east) = (count(self.west), count(self.east));
        let (north, south) = (count(self.north), count(self.south));
        Grid {
            width: east - west,
            height: south - north,
            values: (north..south)
                .flat_map(|row| &grid.values[grid.index(west, row)..grid.index(east, row)])
                .copied()
                .collect(),
        }
    }

    /// 자리를 새 왼쪽 위에서 잰 것으로 고치고, 범위 안인지 답한다.
    fn shift(&self, x: &mut i64, y: &mut i64) -> bool {
        *x -= self.west;
        *y -= self.north;
        (0..self.east - self.west).contains(x) && (0..self.south - self.north).contains(y)
    }

    /// 강에서 범위에 든 토막들. 나갔다 돌아오는 강은 여러 토막이다.
    fn reaches(&self, Stream(rank, name, course): &Stream) -> Vec<Stream> {
        let points = course.as_chunks().0.iter().map(|&[x, y]| {
            let mut p = Point { x, y };
            self.shift(&mut p.x, &mut p.y).then_some([p.x, p.y])
        });
        let points: Vec<Option<[i64; 2]>> = points.collect();
        (points.split(Option::is_none))
            .filter(|reach| reach.len() >= 2)
            .map(|reach| {
                let course = reach.iter().flatten().flatten().copied().collect();
                Stream(*rank, name.clone(), course)
            })
            .collect()
    }
}
