# 실제 땅의 자료

`data/geo/<이름>/`은 실제 땅의 지도를 만드는 자료다. 서버는 읽지 않는다. 맵 생성기(`sandtable-mapgen --geo <이름>`)가 읽어 `data/maps/`와 `data/scenarios/`의 파일을 만든다. 지금은 `europe`과, 그 자료에서 한 전역을 잘라 쓰는 `north-africa`다. 이름은 영문 소문자, 숫자, `-`, `_`만 쓴다.

| 파일 | 내용 | 고치는 법 |
|---|---|---|
| `setup.yaml` | 사람이 정한 것: 축척, 나라의 묶음과 시설과 군단과 함대, 해협, 습지, 이름 | 손으로 고친다 |
| `frame.yaml` | 지도의 범위, 행정구역의 목록, 호수의 이름, 경위선의 자리 | `extract.py`가 쓴다 |
| `land.pgm` | 10km 칸마다 육지의 몫(0~200) | 〃 |
| `region.pgm` | 칸마다 행정구역의 번호. 0은 바다, 1은 호수 | 〃 |
| `relief.pgm` | 칸 안의 가장 낮은 곳과 높은 곳의 차이(10m 단위) | 〃 |
| `trees.pgm` | 나무의 몫(0~100) | 〃 |
| `cities.yaml`, `rivers.yaml` | 도시의 이름·인구·자리, 강의 중심선 | 〃 |

`.pgm`은 그림 파일이라 흔한 그림 프로그램으로 열어 볼 수 있다. 좌표는 모두 램버트 정적 방위 도법(중심 북위 50°, 동경 25°)으로 투영한 실제 km다. 넓이가 지켜지므로 나라의 칸 수가 나라의 크기와 맞는다.

나라의 묶음, 해협, 시설을 바꾸면 `setup.yaml`을 고치고 지도를 다시 만든다. 원자료는 필요 없다.

```sh
bin/sandtable-mapgen --name europe --geo europe
bin/sandtable-mapgen --name north-africa --geo north-africa --seed 7
```

표가 틀리면 생성기는 까닭을 알리고 있던 지도를 그대로 둔다. 나라를 고칠 때 걸리기 쉬운 것:

- 나라의 `id`는 영문 소문자, 숫자, `-`, `_`만 쓰고(첫 글자는 소문자나 숫자), 겹칠 수 없다. 사람이 읽는 이름은 `name`이다.
- 시설을 둔 두 도시가 한 칸에 들 수 없다. 중심 도시도 마찬가지다. 가까운 도시는 하나만 적는다.
- 한 나라의 군단은 `corps`의 `count`를 모두 더해 아홉까지다.

## 다른 지도의 한 곳만 잘라 쓰기 (`cut`)

전역 하나짜리 지도는 자료를 새로 뽑지 않고 있는 자료를 잘라 쓴다. 폴더에는 `setup.yaml`만 두고, 거기에 무엇을 자를지 적는다. 북아프리카는 이렇다:

```yaml
cut: {from: europe, west: 1390, north: 3560, east: 2370, south: 4450, land: [DZA, TUN, LBY]}
```

- `from`: 자를 자료의 이름. `west`·`north`·`east`·`south`: 남길 범위. 그 자료의 왼쪽 위에서 잰 km이고, 격자의 칸(10km)의 배수다.
- `land`: 땅으로 남길 나라의 부호(`frame.yaml`의 `regions`). 범위에 든 다른 나라의 땅은 바다가 된다. 북아프리카의 시칠리아와 몰타가 그렇다.
- 나머지 항목은 유럽의 표와 같다. 도시, 강, 호수, 경위선은 범위에 든 것만 남으므로, 범위 밖의 도시에 시설을 두면 생성기가 알린다.

`towns`에는 자료에 없는 마을의 이름과 자리를 적는다. 칸의 이름에만 쓴다. 도시가 드문 땅에서 "가다메스 북서 14" 같은 이름이 줄지어 나오지 않게 한다.

**북아프리카에서 정한 것.** 전선이 하나이고, 비운 사이에 난리가 나는 둘째 전역이 없게 하는 것이 먼저다. 그래서 범위를 튀니지와 리비아의 국경을 가운데에 두고 잡았고, 남쪽은 알제리와 리비아의 긴 사막 국경이 시작하는 데서, 동쪽은 시르테에서 끊었다. 함대는 한 척씩이다. 세 척씩이면 컴퓨터가 열흘 안에 전선에서 열 칸 떨어진 빈 튀니스에 상륙한다. 군단은 넷씩이다. 셋씩이면 어느 쪽도 45일 동안 치지 못한다. 배치와 시드를 바꾸면 컴퓨터끼리의 판을 다시 둬 본다([docs/opponents.md](../../docs/opponents.md)의 §5에 있는 명령에서 `europe`을 `north-africa`로).

## 출처

공개 영역이거나 CC0인 자료만 썼다. 원자료는 커밋하지 않는다. 2026-12-17에 받았다.

| 자료 | 쓴 것 | 판 | 라이선스 |
|---|---|---|---|
| [Natural Earth 벡터 1:10m](https://github.com/nvkelso/natural-earth-vector/tree/v5.1.2/geojson) | 해안, 호수, 강, 행정구역, 도시와 그 한국어 이름 | 5.1.2 | [공개 영역](https://github.com/nvkelso/natural-earth-vector/blob/v5.1.2/LICENSE.md) |
| [Natural Earth I 토지 피복](https://naciscdn.org/naturalearth/10m/raster/NE1_LR_LC.zip) | 나무의 몫. 땅의 색에서 읽는다 | 2.0.0 | [공개 영역](https://www.naturalearthdata.com/about/terms-of-use/) |
| [ETOPO 2022, 60초, 얼음 표면](https://www.ngdc.noaa.gov/mgg/global/relief/ETOPO2022/data/60s/60s_surface_elev_gtif/ETOPO_2022_v1_60s_N90W180_surface.tif) (NOAA NCEI, [doi:10.25921/fd45-gt74](https://doi.org/10.25921/fd45-gt74)) | 높낮이(산과 언덕) | v1 | [CC0 1.0](https://www.ncei.noaa.gov/access/metadata/landing-page/bin/iso?id=gov.noaa.ngdc.mgg.dem%3Aetopo_2022) |

세 자료 모두 표기가 의무는 아니다. 지도를 보일 때 권하는 문구는 "Made with Natural Earth. Elevation: NOAA NCEI, ETOPO 2022"다.

사람이 정한 것(`setup.yaml`)은 다른 지도의 자료를 옮긴 것이 아니다. 행정구역은 현대의 것이고, 도시의 인구도 현대의 것이다. 1936년의 국경과 지명은 아직 아니다.

## 원자료에서 다시 뽑기

범위, 격자의 크기, 출처를 바꿀 때만 한다. 파이썬 3과 `numpy`, `pillow`, `tifffile`, `imagecodecs`가 필요하다. 받은 파일을 레포 밖의 빈 폴더에 이렇게 둔다.

```
<원자료>/ne-vector/   ne_10m_land, ne_10m_lakes, ne_10m_rivers_lake_centerlines, ne_10m_rivers_europe,
                      ne_10m_admin_1_states_provinces, ne_10m_populated_places (.geojson)
<원자료>/ne1-lc/      NE1_LR_LC.zip
<원자료>/etopo/       ETOPO_2022_v1_60s_N90W180_surface.tif
```

```sh
python3 -I data/geo/extract.py --raw <원자료> --out data/geo/europe
```

뽑는 일에는 부동소수점과 삼각함수가 든다. 그래서 다른 기계에서 다시 뽑으면 끝자리가 다를 수 있다. 맵 생성기는 커밋된 파일에서 시작해 정수만 쓰므로, 지도는 어느 기계에서나 같다.

받은 파일의 SHA-256:

```
1ac90796408bc6ad6911d69448485d3c4dbf2190370080368a09976e1c9f7416  ne_10m_land.geojson
2d036f53dedec578001c5c30c2959ee7d4eebc1306900fa4367c49929ec8f2d9  ne_10m_lakes.geojson
bb854a900ecbd3b408df46d5e16e3e0f974ba55993f9d8b5c26e855273c0905a  ne_10m_rivers_lake_centerlines.geojson
90712202ac46985812e90840df9acd5101599a9c649868d5bc55ee96c2fedd4c  ne_10m_rivers_europe.geojson
22d0e3ad85eb3e27f17cabf8ba2d50e554fbc27a87796ff891d958185da62fb5  ne_10m_admin_1_states_provinces.geojson
9b8e3de09048ef00dfc70357dbb9fa324493f214b5e0ae4daf1aa79a8d10116b  ne_10m_populated_places.geojson
dae6ad77c963976f44afb3a3916febf36f44c42da1690854b9fa1dac74694e54  NE1_LR_LC.zip
9d27d4b8ea8e76977e2988bca667d7c8fa68b927355feffcddd6b4875a7fd08e  ETOPO_2022_v1_60s_N90W180_surface.tif
```
