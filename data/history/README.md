# 역사의 기록

`data/history/<이름>/`은 실제 역사에서 그날 어느 부대가 어디에 있었는지를 적은 표다. 서버는 읽지 않는다. 판을 돌린 결과가 아니라 자료에서 읽은 기록이고, 지도 위에서 날짜를 넘기며 보기 위한 것이다(이슈 #206). 지금은 `1941-east`(1941년 독소전) 하나이고, 6월 22일, 7월 19일, 10월 6일의 세 날이 들었다. 7월 19일은 의회도서관의 지도집에서, 나머지 둘은 미 육군부 소책자에서 읽었다. 7월 19일에는 소책자에서 읽은 전선도 `compare`로 남겨 두 자료를 견준다.

| 파일 | 내용 | 고치는 법 |
|---|---|---|
| `readings.yaml` | 상황도에서 읽은 그림의 화소: 전선, 포위된 곳, 부대의 표시, 맞춤에 쓴 도시 | 손으로 고친다 |
| `units.yaml` | 부대의 이름, 사단의 수와 소속, 본문에서 읽은 부대, 그림이 두 번 적거나 전선 뒤에 그린 사단 | 〃 |
| `towns.yaml` | 그날 어느 쪽의 것이었는지 자료의 본문이 말하는 도시. 검산에 쓴다 | 〃 |
| `positions.yaml` | 위도와 경도의 표 | `history.py build`가 쓴다 |
| `cells.yaml` | 유럽 지도의 칸마다의 진영, 부대와 사단이 선 칸 | `history.py cells`가 쓴다 |

```sh
python3 data/history/history.py build
python3 data/history/history.py cells
python3 data/history/history.py check
```

파이썬 3과 `PyYAML`이 필요하다. 유럽 지도를 다시 만들면 칸의 번호가 바뀌므로 `cells`와 `check`를 다시 돌린다.

## 출처

| 자료 | 쓴 것 | 권리 |
|---|---|---|
| Department of the Army Pamphlet No. 20-261a, *The German Campaign in Russia: Planning and Operations (1940-1942)*, Department of the Army, Washington, March 1955 | 43쪽 지도 6, 48쪽 맞은편 지도 7, 79쪽 맞은편 지도 11, 본문 38~40·44~50·73~81쪽 | 미국 육군부가 낸 간행물이다(표지에 발행처와 번호, 다음 쪽에 육군장관의 명으로 낸다는 발행문). 미국 연방 정부의 저작물에는 미국 저작권이 없다(17 U.S.C. § 105) |
| CMH Pub 30-12, *Moscow to Stalingrad: Decision in the East*, Center of Military History, United States Army, Washington, 1987 | 도시가 넘어간 날의 사실만(27~42쪽). `towns.yaml`의 `second`. 표의 다른 값에는 쓰지 않았다 | 미국 육군이 낸 간행물이다. 다만 주 저자는 1967년부터 대학 교수여서(머리말의 저자 소개) 책 전체가 § 105에 드는지는 확인하지 못했다. 그래서 문장, 지도, 표는 옮기지 않고 날짜의 사실만 맞춰 봤다 |
| *Der Feldzug gegen Sowjet-Russland: Band I. Operationen Sommer-Herbst 1941 vom 21. Juni-6. Dezember 1941*, 독일 육군 참모본부, 1942. 출처 표기: **Library of Congress, Geography and Map Division** | 7월 19일(Blatt 31)의 전선, 군, 군단, 사단 | 아래의 글. 2026-12-28에 [의회도서관의 항목](https://www.loc.gov/item/map51000141/)에서 사람이 읽었다 |

지도집의 항목에 적힌 "Rights & Access"의 글이다. Rights Advisory는 없었다. 낱장에 그런 표기가 있으면 그 장은 쓰지 않는다.

> The content of the Library of Congress Geography and Map Division digitized collections is free to use and reuse unless a Rights Advisory statement is present that indicates otherwise.
>
> Credit Line: Library of Congress, Geography and Map Division.
>
> More about Copyright and other Restrictions.
>
> For guidance about compiling full citations consult Citing Primary Sources.

7월 19일의 장은 위키미디어 공용의 사본(`Der Feldzug gegen Sowjet-Russland - Band I. Operationen Sommer-Herbst 1941 vom 21. Juni-6. Dezember 1941 LOC map51000141-32.jpg`)으로 읽었다. 출처를 위의 항목으로 적고 있다.

소책자는 [archive.org의 PDF](https://archive.org/download/MManuals/UsArmyWwiiGermanPlanOpsRussia1940-421955.pdf)를 2026-12-26에 받아 읽었다. 둘째 책은 [HyperWar의 본문](https://www.ibiblio.org/hyperwar/USA/USA-EF-Decision/index.html)으로 같은 날 읽었다. 받은 파일과 그림은 커밋하지 않는다. 지휘관의 이름은 옮기지 않는다.

## 믿을 만한 정도

| 표기 | 뜻 |
|---|---|
| `read` | 자료에 그려지거나 적힌 것을 읽었다 |
| `between` | 자료에 그려져 있지 않아 양 끝을 이었다. 전선에서 이은 토막의 두 끝을 번호로 적는다 |
| `estimate` | 어림이다 |

- **지도집의 소련 부대는 독일이 그날 본 것이다.** 소련의 기록이 아니고, 틀렸거나 늦었을 수 있다. 그림이 붙인 물음표와 "남은 부대", "일부"를 `state`에 남겼다. 같은 사단이 두 곳에 적힌 것도 둘 다 옮겼다(`units.yaml`의 `twice`).
- **번호를 맞게 읽었는지**는 표를 보지 않은 읽기로 쟀다. 무작위로 고른 창에서 부대를 모두 다시 읽게 해 견주고, 수를 `sheets`의 `blind`에 적는다. 7월 19일은 창 14개의 부대 74개 가운데 72개가 표에 있었고 번호가 모두 같았다(소련 43, 독일 24, 그 밖 5). 처음에 빠뜨린 둘은 "일부"만 있는 사단이었고 더했다. 이 비율로는 표 전체에도 빠뜨린 것이 몇 있을 수 있다. 두 읽기가 같은 방식으로 틀린 것은 이것으로 드러나지 않는다.
- 지도의 도시 표시에 이차식을 맞춰 화소를 위도와 경도로 옮겼다. 도시를 하나씩 빼고 재면 제곱평균으로 7~9km, 가장 크게 22km 어긋난다. 지도집의 장은 가운데가 접혀 있어 위와 아래를 따로 맞췄고 제곱평균 5km다. 접힌 줄에 가까운 곳(프스코프 22km)이 가장 어긋난다. 우리 지도의 한 칸은 약 60km다.
- **전선**은 양쪽의 진지 사이를 지나는 선이다. 지도가 작아 진지의 모양을 다 옮긴 것이 아니다. 지도집에는 이어진 전선이 없고 사단마다의 활만 있어서, 활의 앞을 이은 것이 `read`이고 활이 없는 틈을 건넌 것이 `between`이다.
- **부대의 자리**(`at`)는 지도에 이름이 찍힌 상자의 자리다. 사령부의 자리가 아니다.
- **맡은 구역**(`sector`)은 모두 어림이다. 상자의 차례와 집단군의 경계선을 보고 전선을 나눴다.
- **지도집의 사단과 군단**(`divisions`, `corps`)의 자리는 기호의 자리를 읽은 것이다. `cells.yaml`의 칸은 거기서 가장 가까운, 제 쪽이 쥔 칸이다. 군단은 기호의 둘레에 적힌 것을 보고 이었으므로 어림이고, 군은 경계선이나 기갑집단으로 알 수 있을 때만 적었다.
- 번호가 없는 사단은 줄여 적었다: `SST`·`SSR`·`SSL`·`SSW`·`SSN`은 친위대의 사단과 여단, `POL` 경찰 사단, `GD` 독일의 차량화 연대(여단으로 적음), `GRD` 루마니아 근위, `PZ` 루마니아 기갑, `SCHN` 슬로바키아 쾌속 여단, `PROL` 소련 모스크바의 사단, `X` 번호가 적히지 않은 사단.
- **포위**는 넓이가 1000km²를 넘으면 칸의 가운데가 들지 않아도 가장 가까운 칸 하나를 갖는다. 작은 포위는 표에만 있고 칸에는 드러나지 않는다.
- **소책자의 사단**은 소속과 수만 자료에 있다. `cells.yaml`의 칸은 구역에 고르게 나눠 세운 것이라 모두 어림이다. 한 칸에 넷까지 세우고, 자리가 모자라면 뒤로 물린다.
- 지도 6은 "June 1941"이라고만 적혀 있다. 6월 22일의 전선은 그 지도의 국경이다.
- 7월 19일의 두 자료는 전선이 가운뎃값 10km, 가장 크게 59km 다르고, 견준 920칸 가운데 14칸의 쪽이 다르다. 칸에는 지도집의 것을 썼다. 6월 22일과 10월 6일은 소책자 하나로 읽었다. 도시의 검산은 86짝(도시와 날짜)이고, 그 가운데 10짝을 둘째 책으로 맞췄다. 나머지는 소책자의 본문뿐이라 독립된 검산이 아니다. 6월 22일은 둘째 책으로 맞춘 것이 없다.

## 비워 둔 것

- 핀란드의 전선: 6월 22일의 배치만 본문에 있다. 10월 6일은 카렐리야 지협과 스비리강의 선만 읽었다. 10월 6일의 무르만스크 쪽은 비었다. 7월 19일은 지도집에서 읽었다.
- 소책자의 두 날: 군단(핀란드 쪽의 셋을 빼면 이름이 없다), 소련의 사단, 10월 6일의 소련 군의 번호(지도에 빈 상자로만 있다).
- 7월 19일의 지도집: 연대와 그보다 작은 부대, 지휘관의 이름으로만 적힌 집단, "사단 몇 개의 남은 부대"처럼 번호 없이 수만 적힌 소련 부대, 군단에 붙은 "앞선 부대". 번호 밑의 줄은 뜻을 몰라 옮기지 않았다.
- 10월 6일은 기갑집단 셋의 기갑 사단만 있다(9월의 계획).

## 다른 자료와 맞춰 봐야 하는 것

- 지도 6은 벨라루스의 소련 전선군을 "Northwest"로 적었다. 이름을 서부 전선군으로 옮겼고, 표기는 `label`에 그대로 두었다.
- 지도 6과 7은 몰도바의 소련 군을 "Second"로 적었고, 지도집의 7월 19일도 거기에 2군을 두고 오데사에 물음표를 붙인 9군을 두었다. 독일이 본 것을 이어받은 표기로 보이며, 소련 쪽의 자료로 맞춰 봐야 한다.
- 소책자의 7월 19일은 제2기갑집단의 상자가 보브루이스크 남쪽에 있지만 기갑의 화살표는 스몰렌스크 쪽에 있어, 구역을 화살표를 따라 잡았다. 지도집은 사령부를 스몰렌스크에 두었다.

바탕색의 나라는 오늘의 국경으로 묶은 것이고 그해의 국경이 아니다.
