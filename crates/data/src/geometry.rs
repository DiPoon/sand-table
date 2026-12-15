//! 생성기와 로더가 함께 쓰는 최종 다각형 검사. 부동소수점으로 다시 그리지 않는다.
use std::collections::{BTreeMap, BTreeSet};

use sim::world::MapGeometry;

/// 최종 꼭짓점에서 공유 변을 확인하고 물을 포함한 이웃 목록을 프로빈스 번호 순으로 반환한다.
/// `sites`는 km, 꼭짓점은 1/1024 km다. 화면의 시계 방향으로 변을 순회한다.
pub fn validate_geometry(
    geometry: &MapGeometry,
    sites: &[[i32; 2]],
) -> Result<Vec<Vec<usize>>, String> {
    let unit = i128::from(MapGeometry::SUBUNITS);
    let MapGeometry {
        spacing,
        vertices,
        polygons,
    } = geometry;
    if *spacing == 0 || polygons.len() != sites.len() || sites.is_empty() || vertices.len() < 4 {
        return Err("invalid map geometry dimensions".into());
    }
    let mut min = [i32::MAX; 2];
    let mut max = [i32::MIN; 2];
    let mut distinct = BTreeSet::new();
    for &v in vertices {
        if !distinct.insert(v) {
            return Err(format!("duplicate vertex {v:?}"));
        }
        for k in 0..2 {
            min[k] = min[k].min(v[k]);
            max[k] = max[k].max(v[k]);
        }
    }
    // 외곽 네 변의 진행 방향은 위→오른쪽→아래→왼쪽 순이다.
    let outside = |a: [i32; 2], b: [i32; 2]| {
        (a[1] == min[1] && b[1] == min[1] && a[0] < b[0])
            || (a[0] == max[0] && b[0] == max[0] && a[1] < b[1])
            || (a[1] == max[1] && b[1] == max[1] && a[0] > b[0])
            || (a[0] == min[0] && b[0] == min[0] && a[1] > b[1])
    };
    let mut used = vec![false; vertices.len()];
    let mut edges = BTreeMap::new();
    let mut area2 = 0;
    let mut rim = BTreeMap::new();
    for (i, cell) in polygons.iter().enumerate() {
        let mut ids = BTreeSet::new();
        if cell.len() < 3
            || cell.iter().any(|&v| {
                usize::try_from(v).map_or(true, |i| i >= vertices.len()) || !ids.insert(v)
            })
        {
            return Err(format!("invalid polygon for province {i}"));
        }
        let [x, y] = sites[i].map(|n| i128::from(n) * unit);
        let mut positive = false;
        for (&a, &b) in cell.iter().zip(cell.iter().cycle().skip(1)) {
            used[usize::try_from(a).expect("검증한 꼭짓점 번호")] = true;
            let p = vertices[usize::try_from(a).expect("검증한 꼭짓점 번호")];
            let q = vertices[usize::try_from(b).expect("검증한 꼭짓점 번호")];
            let [px, py] = p.map(i128::from);
            let [qx, qy] = q.map(i128::from);
            let cross = (px - x) * (qy - y) - (py - y) * (qx - x);
            let outer = outside(p, q);
            if cross < 0 || (cross == 0 && !outer) {
                return Err(format!("polygon {i} folds over its site at edge {a}-{b}"));
            }
            area2 += cross;
            positive |= cross > 0;
            if outer {
                if rim.insert(a, b).is_some() {
                    return Err(format!("overlapping outer boundary at vertex {a}"));
                }
            } else {
                if MapGeometry::BORDER_SHARE.pow(2) * ((qx - px).pow(2) + (qy - py).pow(2))
                    < (i128::from(*spacing) * unit).pow(2)
                {
                    return Err(format!("short shared edge {a}-{b} at province {i}"));
                }
                if edges.insert((a, b), i).is_some() {
                    return Err(format!("duplicate directed edge {a}-{b}"));
                }
            }
        }
        if !positive {
            return Err(format!("empty polygon {i}"));
        }
    }
    // 각 내부 변은 반대 방향 한 쌍으로 상쇄돼야 한다. 양의 면적을 가진 중심 삼각형과
    // 외곽 한 바퀴를 함께 확인하면 영역이 중첩되거나 빠진 부분이 없다.
    let [w, h] = [0, 1].map(|k| i128::from(max[k]) - i128::from(min[k]));
    if w == 0 || h == 0 || area2 != 2 * w * h || used.contains(&false) || rim.is_empty() {
        return Err("polygons do not cover their bounds".into());
    }
    let mut v = *rim.keys().next().expect("외곽을 검사했다");
    let start = v;
    while let Some(next) = rim.remove(&v) {
        v = next;
    }
    if v != start || !rim.is_empty() {
        return Err("outer boundary is not one closed rectangle".into());
    }
    let mut near = vec![Vec::new(); sites.len()];
    for (&(a, b), &i) in &edges {
        let Some(&j) = edges.get(&(b, a)) else {
            return Err(format!("unpaired edge {a}-{b}"));
        };
        near[i].push(j);
    }
    for row in &mut near {
        row.sort_unstable();
        row.dedup();
    }
    Ok(near)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_the_final_rounded_shared_edge_and_direction() {
        let mut shape = MapGeometry {
            spacing: 40,
            vertices: vec![
                [0, 0],
                [1024, 0],
                [2048, 0],
                [2048, 1024],
                [1024, 1024],
                [0, 1024],
            ],
            polygons: vec![vec![0, 1, 4, 5], vec![1, 2, 3, 4]],
        };
        let sites = [[0, 0], [2, 1]];
        assert_eq!(
            validate_geometry(&shape, &sites).unwrap(),
            [vec![1], vec![0]]
        );
        for p in &mut shape.vertices[3..] {
            p[1] -= 1;
        }
        assert!(
            validate_geometry(&shape, &[[0, 0], [2, 0]])
                .unwrap_err()
                .contains("short shared edge")
        );
        for p in &mut shape.vertices[3..] {
            p[1] += 1;
        }
        shape.polygons[1].reverse();
        assert!(validate_geometry(&shape, &sites).is_err());
        shape.polygons[1] = vec![1, 2, 3, 99];
        assert!(validate_geometry(&shape, &sites).is_err());
    }

    #[test]
    fn corner_does_not_connect_opposite_cells() {
        let shape = MapGeometry {
            spacing: 40,
            vertices: (0..9).map(|i| [i % 3 * 1024, i / 3 * 1024]).collect(),
            polygons: vec![
                vec![0, 1, 4, 3],
                vec![1, 2, 5, 4],
                vec![3, 4, 7, 6],
                vec![4, 5, 8, 7],
            ],
        };
        let near = validate_geometry(&shape, &[[0, 0], [2, 0], [0, 2], [2, 2]]).unwrap();
        assert_eq!(near[0], [1, 2]);
    }
}
