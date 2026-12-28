#!/usr/bin/env python3
"""역사의 상황도에서 읽은 것을 표로 옮기고, 우리 지도의 칸에 세운다.

  build  readings.yaml + units.yaml -> positions.yaml (위도와 경도의 표)
  cells  positions.yaml -> cells.yaml (칸마다의 진영, 사단이 선 칸)
  client 표와 유럽 지도 -> client/src/history/<이름>.json (게임의 보는 화면이 읽는 것)
  check  표가 앞뒤가 맞는지, 알려진 도시가 맞는 쪽에 있는지 본다

뜻과 출처는 README.md. PyYAML 만 필요하다.
"""

import argparse
import hashlib
import json
import math
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
DATA = HERE.parent
RADIUS, LAT0, LON0, WEST, NORTH = 6371.0072, 50.0, 25.0, -3100, -2370  # data/geo/extract.py 의 europe 과 같다
NEAR = 15  # 실제 km. 전선과 기호를 따로 읽어 생기는 어긋남으로 보고 넘기는 만큼
DEPTH = 60  # 지도 km. 사단을 세우는 깊이의 첫값(한 칸 반). 모자라면 늘린다
POCKET = 1000  # 실제 km². 이보다 넓은 포위는 칸의 가운데가 하나도 들지 않아도 가장 가까운 칸 하나를 갖는다
STEADY = 7  # 실제 km. 그림을 지도에 맞춘 어긋남(제곱평균 4~7)의 큰 쪽. 갔다가 돌아온 칸이 정말 넘어갔던 것인지 가른다
MOST = 4  # 한 칸에 세우는 사단의 수


def load(path):
    return yaml.load(path.read_text(encoding="utf-8"), Loader=getattr(yaml, "CSafeLoader", yaml.SafeLoader))


def dump(value):
    return json.dumps(value, ensure_ascii=False)


# --- 좌표


def project(lat, lon):
    """지도의 왼쪽 위에서 잰 실제 km. extract.py 의 project 와 같은 식이다."""
    lat, lon, lat0 = math.radians(lat), math.radians(lon - LON0), math.radians(LAT0)
    cos_c = math.sin(lat0) * math.sin(lat) + math.cos(lat0) * math.cos(lat) * math.cos(lon)
    k = RADIUS * math.sqrt(2 / (1 + cos_c))
    x = k * math.cos(lat) * math.sin(lon)
    y = k * (math.cos(lat0) * math.sin(lat) - math.sin(lat0) * math.cos(lat) * math.cos(lon))
    return x - WEST, -y - NORTH


def unproject(x, y):
    x, y, lat0 = x + WEST, -(y + NORTH), math.radians(LAT0)
    rho = max(math.hypot(x, y), 1e-9)
    c = 2 * math.asin(rho / (2 * RADIUS))
    lat = math.asin(math.cos(c) * math.sin(lat0) + y * math.sin(c) * math.cos(lat0) / rho)
    lon = math.atan2(x * math.sin(c), rho * math.cos(lat0) * math.cos(c) - y * math.sin(lat0) * math.sin(c))
    return math.degrees(lat), math.degrees(lon) + LON0


def solve(m, b):
    """가우스 소거."""
    n = len(b)
    m = [row[:] + [v] for row, v in zip(m, b)]
    for i in range(n):
        p = max(range(i, n), key=lambda r: abs(m[r][i]))
        m[i], m[p] = m[p], m[i]
        for r in range(n):
            if r != i:
                f = m[r][i] / m[i][i]
                m[r] = [a - f * c for a, c in zip(m[r], m[i])]
    return [m[i][n] / m[i][i] for i in range(n)]


class Sheet:
    """그림의 화소를 땅의 km로 옮긴다. 도시들의 표시에 이차식을 최소 제곱으로 맞춘다.

    가운데가 접힌 장(fold)은 접힌 줄의 위와 아래가 어긋나 있어 따로 맞춘다.
    """

    def __init__(self, sheet):
        self.size = sheet["image"]
        self.fold = sheet.get("fold", 0)
        halves = [[c for c in sheet["control"] if (c[4] < self.fold) == upper] for upper in (True, False)]
        self.control = [c for c in halves if c]
        self.fits = {c[0][4] < self.fold: self.fit(c) for c in self.control}

    def terms(self, x, y):
        x, y = 2 * x / self.size[0] - 1, 2 * y / self.size[1] - 1
        return [1, x, y, x * x, x * y, y * y]

    def fit(self, control):
        rows = [self.terms(x, y) for _, _, _, x, y in control]
        square = [[sum(r[i] * r[j] for r in rows) for j in range(6)] for i in range(6)]
        places = [project(lat, lon) for _, lat, lon, _, _ in control]
        return [solve(square, [sum(r[i] * p[k] for r, p in zip(rows, places)) for i in range(6)]) for k in (0, 1)]

    def km(self, at, fit=None):
        t = self.terms(*at)
        return tuple(sum(a * b for a, b in zip(c, t)) for c in fit or self.fits[at[1] < self.fold])

    def place(self, at):
        lat, lon = unproject(*self.km(at))
        return [round(lat, 2), round(lon, 2)]

    def errors(self):
        """도시를 하나씩 빼고 맞췄을 때 그 도시가 어긋나는 km."""
        out = []
        for half in self.control:
            for i, (name, lat, lon, x, y) in enumerate(half):
                fit = self.fit(half[:i] + half[i + 1 :])
                out.append((math.dist(self.km((x, y), fit), project(lat, lon)), name))
        return sorted(out, reverse=True)


# --- build


def between(line, ends):
    """전선에서 두 점에 가장 가까운 꼭짓점 사이의 토막."""
    i, j = (min(range(len(line)), key=lambda k: math.dist(line[k], e)) for e in ends)
    if i >= j:
        raise SystemExit(f"along {ends}: the first end must be north of the second")
    return line[i : j + 1]


def build(root):
    readings, units = load(root / "readings.yaml"), load(root / "units.yaml")
    sheets = {k: Sheet(v) for k, v in readings["sheets"].items()}
    known = {u["id"] for u in units["units"]}
    out = [
        "# Written by data/history/history.py build from readings.yaml and units.yaml. Do not edit.\n",
        "# 출처: Department of the Army Pamphlet 20-261a (March 1955)와 Library of Congress, Geography and Map Division.\n",
        "# source 가 atlas 로 시작하는 날의 소련 부대는 독일이 그날 본 것이다. 소련의 기록이 아니다.\n",
        "# 자리는 [위도, 경도]. confidence: read 읽음, between 사이를 이음, estimate 어림.\n",
        "sheets:\n",
    ]
    for k, s in sheets.items():
        e = [d for d, _ in s.errors()]
        again = f", blind: {dump(readings['sheets'][k]['blind'])}" if "blind" in readings["sheets"][k] else ""
        mean = math.sqrt(sum(d * d for d in e) / len(e))
        out.append(f"  {k}: {{page: {dump(readings['sheets'][k]['page'])}, error_km: {round(mean)}, worst_km: {round(e[0])}{again}}}\n")
    out.append("days:\n")
    for day in readings["days"]:
        s = sheets[day["sheet"]]
        line = lambda pts: dump([s.place(p) for p in pts])
        out.append(f"  - date: {dump(day['date'])}\n    source: {day['sheet']}\n")
        if day.get("compare"):
            out.append("    # 같은 날의 둘째 자료다. 칸에 세우지 않고 견주는 데만 쓴다.\n    compare: true\n")
        out.append(f"    front:\n      line: {line(day['front'])}\n")
        gaps = [[day["front"].index(a), day["front"].index(b)] for a, b in day["between"]]
        out.append(f"      # 진지가 그려져 있지 않아 이은 토막(line 의 번호, 처음과 끝). 나머지는 읽음이다.\n      between: {gaps}\n")
        out.append(f"    closing: {dump(day['closing'])}\n    south: {dump(day['south'])}\n    enclaves:{'' if day['enclaves'] else ' []'}\n")
        for e in day["enclaves"]:
            ring = [s.place(p) for p in e["ring"]] + e.get("beyond", [])
            more = f", note: {dump(e['note'])}" if "note" in e else ""
            if e.get("line"):  # 테두리의 앞쪽이 전선이다. 나머지는 땅을 닫으려고 두른 것이다.
                parts = [[e["ring"].index(a), e["ring"].index(b)] for a, b in e["gaps"]]
                more += f", line: {len(e['ring'])}, between: {parts}"
            out.append(f"      - {{name: {dump(e['name'])}, side: {e['side']}, confidence: {e.get('confidence', 'read')}, ring: {dump(ring)}{more}}}\n")
        out.append("    units:\n")
        for u in day["units"]:
            if u["id"] not in known and u["label"]:
                raise SystemExit(f"{day['date']}: {u['id']} is not in units.yaml")
            item = f"id: {u['id']}, label: {dump(u['label'])}, source: {day['sheet']}, confidence: read, at: {dump(s.place(u['at']))}"
            sector = between(day["front"], u["along"]) if "along" in u else u.get("path")
            if sector:
                item += f", sector: {{confidence: estimate, line: {line(sector)}}}"
            out.append(f"      - {{{item}}}\n")
        for t in units["text_units"]:
            if t["date"] == day["date"]:
                for u in t["units"]:
                    out.append(
                        f"      - {{id: {u['id']}, label: {dump(u['text'])}, source: {dump(t['page'])}, confidence: estimate, "
                        f"at: {dump(u['at'])}, sector: {{confidence: estimate, line: {dump(u['path'])}}}}}\n"
                    )
        if "divisions" in day:
            out.append("    # 군단과 사단. 자리는 기호의 자리를 읽은 것이다. state: part 일부, remnant 남은 부대, uncertain 자료의 물음표,\n    # faint 글자가 흐림, unread 번호를 읽지 못함(물음표만), listed 상자에 모여 적혀 자리를 고르게 나눔\n    corps:\n")
            for side, no, army, *at in day["corps"]:
                more = f", army: {army}" if army else ""
                out.append(f"      - {{side: {side}, number: {dump(no)}{more}, at: {dump(s.place(at))}}}\n")
            out.append("    divisions:\n")
            for side, no, kind, size, corps, army, state, *at in day["divisions"]:
                more = "".join(f", {k}: {dump(v)}" for k, v in (("corps", corps), ("army", army), ("state", state)) if v)
                more = (", size: brigade" if size == "brigade" else "") + more
                out.append(f"      - {{side: {side}, number: {dump(no)}, kind: {kind}{more}, at: {dump(s.place(at))}}}\n")
    (root / "positions.yaml").write_text("".join(out), encoding="utf-8")
    for k, s in sheets.items():
        print(k, "worst control points, km:", ", ".join(f"{n} {d:.0f}" for d, n in s.errors()[:4]))


# --- cells


class Board:
    """유럽 지도의 육지 칸. 자리는 지도 km다."""

    def __init__(self):
        scale = load(DATA / "geo/europe/setup.yaml")["scale"]
        self.scale = scale["map"] / scale["real"]
        provinces = [(p["id"], p["name"], p["terrain"], tuple(p["pos"])) for p in load(DATA / "maps/europe.yaml")["provinces"]]
        frame = load(DATA / "geo/europe/frame.yaml")
        header, pixels = self.pgm(DATA / "geo/europe/region.pgm")
        self.cells, self.names, self.country = {}, {}, {}
        for i, name, terrain, pos in provinces:
            if terrain in ("sea", "lake"):
                continue
            self.cells[i], self.names[i] = pos, name
            col, row = (min(int(v / self.scale / frame["pixel"]), n - 1) for v, n in zip(pos, header))
            k = 2 * (row * header[0] + col)
            region = pixels[k] * 256 + pixels[k + 1]
            self.country[i] = frame["regions"][region - 2][0] if region >= 2 else None

    @staticmethod
    def pgm(path):
        _, size, _, pixels = path.read_bytes().split(b"\n", 3)
        return [int(n) for n in size.split()], pixels

    def at(self, place):
        return tuple(v * self.scale for v in project(*place))

    def nearest(self, place):
        at = self.at(place)
        return min(self.cells, key=lambda i: (math.dist(self.cells[i], at), i))


def inside(at, ring):
    found = False
    for (x1, y1), (x2, y2) in zip(ring, ring[1:] + ring[:1]):
        if (y1 > at[1]) != (y2 > at[1]) and at[0] < (x2 - x1) * (at[1] - y1) / (y2 - y1) + x1:
            found = not found
    return found


def along(at, line):
    """선까지의 거리와, 선을 따라 간 거리."""
    best, gone = (math.inf, 0), 0
    for a, b in zip(line, line[1:]):
        length = math.dist(a, b)
        t = 0 if length == 0 else ((at[0] - a[0]) * (b[0] - a[0]) + (at[1] - a[1]) * (b[1] - a[1])) / length**2
        t = min(max(t, 0), 1)
        best = min(best, (math.dist(at, (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))), gone + t * length))
        gone += length
    return best


# 오늘의 나라로 묶은 바탕색이다. 그해의 국경이 아니다. 나머지는 회색으로 둔다.
AXIS = {"DEU", "AUT", "POL", "CZE", "SVK", "HUN", "ROU", "FIN"}
SOVIET = {"RUS", "BLR", "UKR", "MDA", "LTU", "LVA", "EST", "GEO", "ARM", "AZE", "KAZ", "TKM", "UZB"}


def behind(board, day):
    """전선의 뒤(추축 쪽)를 두른 테두리와 전선. 지도 km."""
    line = [board.at(p) for p in day["front"]["line"]]
    sea = [board.at(p) for p in day["closing"]]
    south = [board.at(p) for p in day["south"]]
    return line + south + [(0, south[-1][1]), (0, sea[-1][1])] + sea[::-1], line


def area(ring):
    return abs(sum(x1 * y2 - x2 * y1 for (x1, y1), (x2, y2) in zip(ring, ring[1:] + ring[:1]))) / 2


def sides(board, day):
    ring, line = behind(board, day)
    enclaves = [(e["side"], [board.at(p) for p in e["ring"]]) for e in day["enclaves"]]
    top, bottom, left = min(p[1] for p in line), max(p[1] for p in line), min(p[0] for p in line)
    out = {}
    for i, at in board.cells.items():
        country = board.country[i]
        if country not in AXIS and country not in SOVIET:
            continue
        # 전선의 동쪽에 든 오늘의 폴란드와 루마니아는 그날 소련이 쥔 땅이다.
        beyond = country in SOVIET or (top <= at[1] <= bottom and at[0] > left)
        out[i] = "axis" if country == "FIN" or inside(at, ring) or not beyond else "soviet"
        for side, ground in enclaves:
            if inside(at, ground):
                out[i] = side
    for side, ground in enclaves:
        if area(ground) >= POCKET * board.scale**2 and not any(inside(board.cells[i], ground) for i in out):
            middle = [sum(p[k] for p in ground) / len(ground) for k in (0, 1)]
            out[min(out, key=lambda i: (math.dist(board.cells[i], middle), i))] = side
    return out


def steady(board, days):
    """날마다 칸의 쪽. 갔다가 돌아온 칸 가운데 읽기의 흔들림으로 보이는 것은 넘어가지 않은 것으로 둔다.

    날마다 따로 읽은 전선이 칸의 가운데 둘레에서 흔들리면, 넘어간 적 없는 칸이 넘어갔다가 되찾은 것처럼 보인다.
    그래서 돌아오기까지의 모든 날에 전선이 가운데에서 STEADY 안이면 앞뒤의 쪽으로 둔다. 이른 것부터 본다.
    한 번만 넘어간 칸과, 포위로 넘어간 칸은 건드리지 않는다.
    """
    out = [sides(board, day) for day in days]
    lines = [behind(board, day) for day in days]
    grounds = [[[board.at(p) for p in e["ring"]] for e in day["enclaves"]] for day in days]

    def weak(k, i):
        at, (ring, line) = board.cells[i], lines[k]
        drawn = out[k][i] == ("axis" if inside(at, ring) else "soviet")  # 아니면 작은 포위가 가진 칸이다
        return drawn and along(at, line)[0] <= STEADY * board.scale and not any(inside(at, g) for g in grounds[k])

    for i in out[0]:
        k = 1
        while k < len(days):
            end = k
            while end < len(days) and out[end][i] != out[k - 1][i]:
                end += 1
            if k < end < len(days) and all(weak(j, i) for j in range(k, end)):
                for j in range(k, end):
                    out[j][i] = out[k - 1][i]
                print(f"{board.names[i]}: {days[k]['date']}..{days[end - 1]['date']} stays {out[k][i]}, the front only wavers there")
            k = max(end, k + 1)
    return out


def divisions(units, date):
    for group in units["divisions"]:
        if group["date"] == date:
            if "carry" in group:
                before = divisions(units, group["carry"])
                return {k: dict(before[k], confidence="estimate") for k in group["only"]}
            return group["of"]
    return {}


KINDS = ["armored", "motorized", "infantry", "mountain", "cavalry", "romanian", "security"]


def stand(board, side, sector, count, crowd):
    """사단을 세울 칸을 구역을 따라 고르게 고른다. 앞에서부터 채우고, 붐비면 깊이를 늘린다."""
    line = [board.at(p) for p in sector]
    length = max(sum(math.dist(a, b) for a, b in zip(line, line[1:])), 1)
    near = {i: along(at, line) for i, at in board.cells.items() if side.get(i) == "axis"}
    out = []
    for n in range(count):
        want = (n + 0.5) / count * length
        depth = DEPTH
        while True:
            free = [i for i, (d, _) in near.items() if d <= depth and crowd.get(i, 0) < MOST]
            if free:
                break
            depth += 20
        cell = min(free, key=lambda i: (abs(near[i][1] - want) + near[i][0] + 60 * crowd.get(i, 0), i))
        crowd[cell] = crowd.get(cell, 0) + 1
        out.append(cell)
    return out


def standing(units, day):
    """구역에 나눠 세울 사단. 사단의 자리를 읽은 날에는 그림에 없고 본문에만 있는 부대의 것만 남는다."""
    have = divisions(units, day["date"])
    if "divisions" not in day:
        return have
    texts = {u["id"] for t in units["text_units"] if t["date"] == day["date"] for u in t["units"]}
    return {k: v for k, v in have.items() if k in texts}


def settle(board, side, division):
    """자리를 읽은 사단이 설 칸: 제 쪽이 쥔 가장 가까운 칸."""
    at, mine = board.at(division["at"]), "soviet" if division["side"] == "sov" else "axis"
    return min((i for i, s in side.items() if s == mine), key=lambda i: (math.dist(board.cells[i], at), i))


def cells(root):
    board, units, positions = Board(), load(root / "units.yaml"), load(root / "positions.yaml")
    out = [
        "# Written by data/history/history.py cells from positions.yaml and units.yaml. Do not edit.\n",
        "# 칸의 번호는 data/maps/europe.yaml 의 것이다. 지도를 다시 만들면 이것도 다시 만든다.\n",
        "# units 의 사단은 어림이다: 속한 부대의 구역에 고르게 나눠 세웠다.\n",
        "# divisions 는 읽은 자리에서 가장 가까운, 제 쪽이 쥔 칸이다: [나라, 번호, 종류, 칸, 상태].\n",
        "days:\n",
    ]
    days = [d for d in positions["days"] if not d.get("compare")]
    for day, side in zip(days, steady(board, days), strict=True):
        crowd = {}
        out.append(f"  - date: {dump(day['date'])}\n")
        for name in ("axis", "soviet"):
            out.append(f"    {name}: [{', '.join(sorted(i for i, s in side.items() if s == name))}]\n")
        read = day.get("divisions", [])
        have = standing(units, day)
        # 종류마다 한 바퀴씩: 기갑이 모두 앞에 선 다음에 보병이 선다. 한 종류는 구역 전체에 퍼진다.
        placed = {u["id"]: [] for u in day["units"]}
        for kind in KINDS:
            for u in day["units"]:
                n = have.get(u["id"], {}).get(kind, 0)
                each = [f"{kind}-{k}" for k in n] if isinstance(n, list) else [kind] * n
                if each:
                    spots = stand(board, side, u["sector"]["line"], len(each), crowd)
                    placed[u["id"]] += [list(p) for p in zip(each, spots)]
        out.append("    units:\n")
        for u in day["units"]:
            item = f"id: {u['id']}, cell: {board.nearest(u['at'])}"
            if placed[u["id"]]:
                item += f", divisions: {dump(placed[u['id']])}"
            out.append(f"      - {{{item}}}\n")
        if read:
            out.append("    divisions:\n")
        for d in read:
            row = [d["side"], d["number"], d["kind"], settle(board, side, d)] + ([d["state"]] if "state" in d else [])
            out.append(f"      - {dump(row)}\n")
    (root / "cells.yaml").write_text("".join(out), encoding="utf-8")


# --- client


SOURCES = ["positions.yaml", "cells.yaml", "units.yaml", "towns.yaml", "days.yaml"]


def stamp(path):
    """원본이 바뀌었는데 다시 만들지 않은 것을 client 의 검사가 이것으로 찾는다(client/src/history.test.ts)."""
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()[:16]


def runs(numbers):
    """1 2 3 7 -> [[1, 3], [7, 7]]"""
    out = []
    for n in sorted(numbers):
        if out and out[-1][1] == n - 1:
            out[-1][1] = n
        else:
            out.append([n, n])
    return out


def client(root):
    """보는 화면이 읽는 한 파일. 자리는 지도 km, 칸은 지도에 적힌 차례의 번호(0부터)."""
    board, europe = Board(), load(DATA / "maps/europe.yaml")
    units, positions, placed, towns, notes = (load(root / f"{n}.yaml") for n in ("units", "positions", "cells", "towns", "days"))
    index = {p["id"]: i for i, p in enumerate(europe["provinces"])}
    spot = lambda place: [round(v, 1) for v in board.at(place)]
    known = {u["id"]: u for u in units["units"]}
    out = {
        "generated": f"data/history/{root.name}/ 의 표로 만든 파일이다. 손으로 고치지 않는다. 다시 만들기: python3 data/history/history.py client",
        "stamps": {p: stamp(DATA.parent / p) for p in
                   ["data/maps/europe.yaml"] + [f"data/history/{root.name}/{n}" for n in SOURCES]},
        "map": {
            "spacing": europe["geometry"]["spacing"],
            "vertices": [v for at in europe["geometry"]["vertices"] for v in at],
            "provinces": [[p["name"], p["terrain"], *p["pos"], p["polygon"]] for p in europe["provinces"]],
            "rivers": [[index[a], index[b], size] for a, b, size in europe["rivers"]],
        },
        "towns": [[t["name"], *spot(t["at"])] for t in towns["towns"]],
        "units": {k: [u["name"], u["side"], u["size"]] for k, u in known.items()},
    }
    days = []
    for day, cell in zip([d for d in positions["days"] if not d.get("compare")], placed["days"], strict=True):
        sheet = positions["sheets"][day["source"]]
        rows = [[d["side"], "" if d["number"] == "?" else d["number"], d["kind"], d.get("size", "division"), d.get("corps", ""), d.get("army", ""),
                 d.get("state", ""), *spot(d["at"]), index[row[3]]] for d, row in zip(day.get("divisions", []), cell.get("divisions", []), strict=True)]
        # 본문에 수만 적힌 사단: 번호가 없고, 구역에 고르게 나눠 세운 칸의 가운데에 놓는다.
        for u in cell["units"]:
            for kind, at in u.get("divisions", []):
                nation = "ger" if u["id"].startswith("ger") else u["id"][:3]
                rows.append([nation, "", kind, "division", "", u["id"], "listed", *board.cells[at], index[at]])
        rings = []
        for e in day["enclaves"]:
            ring = {"name": e["name"], "side": e["side"], "read": e["confidence"] == "read", "note": e.get("note", ""), "at": [spot(p) for p in e["ring"]]}
            if "line" in e:  # 테두리의 앞쪽만 전선이다
                ring["at"], ring["between"] = ring["at"][: e["line"]], e["between"]
            rings.append(ring)
        days.append({
            "date": day["date"], "page": sheet["page"], "error": sheet["error_km"], "again": sheet.get("blind"), **notes["days"][day["date"]],
            "axis": runs(index[i] for i in cell["axis"]), "soviet": runs(index[i] for i in cell["soviet"]),
            "front": [spot(p) for p in day["front"]["line"]], "between": day["front"]["between"], "rings": rings,
            "units": [[u["id"], u["label"], *spot(u["at"]), u["confidence"] == "read"] for u in day["units"]],
            "corps": [[c["side"], c["number"], c.get("army", ""), *spot(c["at"])] for c in day.get("corps", [])],
            "divisions": rows,
        })
    text = lambda v: json.dumps(v, ensure_ascii=False, separators=(",", ":"))
    lines = [f'"{k}":{text(v)}' for k, v in out.items()] + ['"days":[\n' + ",\n".join(text(d) for d in days) + "\n]"]
    path = DATA.parent / f"client/src/history/{root.name}.json"
    path.parent.mkdir(exist_ok=True)
    path.write_text("{\n" + ",\n".join(lines) + "\n}\n", encoding="utf-8")
    print(path.name, len(path.read_bytes()), "bytes")


# --- check


def compare(board, day, other):
    """같은 날의 두 자료가 어긋나는 만큼: 전선 사이의 지도 km와 쪽이 다른 칸."""
    a, b = ([board.at(p) for p in d["front"]["line"]] for d in (day, other))
    far = sorted(along(p, a)[0] for p in b)
    one, two = sides(board, day), sides(board, other)
    south = max(p[1] for p in a + b)
    north = min(p[1] for p in a + b)  # 둘째 자료에는 핀란드의 전선이 없다
    ground = [i for i in one if north <= board.cells[i][1] <= south]
    changed = sorted(i for i in ground if one[i] != two[i])
    print(f"{day['date']}: {other['source']} is off {day['source']} by a median of {far[len(far) // 2] / board.scale:.0f} real km, "
          f"at most {far[-1] / board.scale:.0f}; {len(changed)} of {len(ground)} provinces differ")
    print("  differ:", ", ".join(f"{board.names[i]}({one[i]})" for i in changed))


def holder(board, day, at):
    """칸이 아니라 그 자리를 쥔 쪽과, 전선이나 포위의 테두리까지의 실제 km."""
    ring, line = behind(board, day)
    side, off = "axis" if inside(at, ring) else "soviet", along(at, line)[0]
    for e in day["enclaves"]:
        ground = [board.at(p) for p in e["ring"]]
        off = min(off, along(at, ground + ground[:1])[0])
        if inside(at, ground):
            side = e["side"]
    return side, off / board.scale


def check_read(board, day, cell, units):
    """읽은 사단: 읽은 자리가 제 쪽의 땅인지, 같은 사단이 두 번 적혔는지."""
    wrong, seen, moved = [], {}, []
    twice, behind_lines = (units.get(k, {}).get(day["date"], []) for k in ("twice", "behind"))
    for d, row in zip(day["divisions"], cell["divisions"], strict=True):
        who = f"{day['date']} {d['side']} {d['number']} {d['kind']}"
        side, off = holder(board, day, board.at(d["at"]))
        moved.append(math.dist(board.at(d["at"]), board.cells[row[3]]) / board.scale)
        if side != ("soviet" if d["side"] == "sov" else "axis") and off > NEAR and not (d["side"] == "sov" and d["number"] in behind_lines):
            wrong.append(f"{who}: read {off:.0f} real km inside the other side")
        if "state" not in d:
            key = (d["side"], d["number"], d["kind"], d.get("size"))
            if key in seen and [d["side"], d["number"]] not in twice:
                wrong.append(f"{who}: written twice")
            seen[key] = d
    moved.sort()
    print(f"{day['date']}: divisions stand a median of {moved[len(moved) // 2]:.0f} real km from where they were read, at most {moved[-1]:.0f}")
    return wrong


def check(root):
    board, units, positions, placed = Board(), load(root / "units.yaml"), load(root / "positions.yaml"), load(root / "cells.yaml")
    wrong = []
    frame = load(DATA / "geo/europe/frame.yaml")["graticule"]
    for lat, lon in ((44, 33), (50, 25), (56, 38), (69, 33)):
        x, y = project(lat, lon)
        if [round(x), round(y)] != frame["rows"][lat - frame["south"]][lon - frame["west"]]:
            wrong.append(f"the projection differs from frame.yaml at {lat}, {lon}")
    towns = load(root / "towns.yaml")["towns"]
    right = other = 0
    days = [d for d in positions["days"] if not d.get("compare")]
    for twin in positions["days"]:
        if twin.get("compare"):
            compare(board, next(d for d in days if d["date"] == twin["date"]), twin)
    for day, cell in zip(days, placed["days"], strict=True):
        axis, soviet = set(cell["axis"]), set(cell["soviet"])
        have = standing(units, day)
        if "divisions" in day:
            wrong += check_read(board, day, cell, units)
        crowd = {}
        for u in cell["units"]:
            want = sum(len(n) if isinstance(n, list) else n for k, n in have.get(u["id"], {}).items() if k in KINDS)
            got = u.get("divisions", [])
            if len(got) != want:
                wrong.append(f"{day['date']} {u['id']}: {len(got)} divisions stand, {want} in units.yaml")
            for _, c in got:
                crowd[c] = crowd.get(c, 0) + 1
                if c not in axis:
                    wrong.append(f"{day['date']} {u['id']}: a division stands at {c}, not on its own side")
        if crowd and max(crowd.values()) > MOST:
            wrong.append(f"{day['date']}: more than {MOST} divisions in one province")
        ring, _ = behind(board, day)
        for t in towns:
            second = t.get("second", {"side": {}})
            says = [(o["side"][day["date"]], o["source"]) for o in (t, second) if day["date"] in o["side"]]
            if not says:
                continue
            at = board.at(t["at"])
            side = "axis" if inside(at, ring) else "soviet"
            for e in day["enclaves"]:
                if inside(at, [board.at(p) for p in e["ring"]]):
                    side = e["side"]
            for want, source in says:
                if side != want:
                    wrong.append(f"{day['date']} {t['name']}: the table has it {side}, {source} has it {want}")
            right += all(side == want for want, _ in says)
            other += day["date"] in second["side"] and side == second["side"][day["date"]]
        n = sum(crowd.values()) + len(day.get("divisions", []))
        crowd.update({row[3]: 1 for row in cell.get("divisions", [])})
        print(f"{day['date']}: {len(day['units'])} units, {n} divisions in {len(crowd)} provinces, axis {len(axis)}, soviet {len(soviet)}")
    print(f"towns on the right side: {right}, of these confirmed by the second book: {other}")
    for w in wrong:
        print("WRONG", w)
    raise SystemExit(1 if wrong else 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("what", choices=["build", "cells", "client", "check"])
    parser.add_argument("--of", default="1941-east")
    args = parser.parse_args()
    {"build": build, "cells": cells, "client": client, "check": check}[args.what](HERE / args.of)


if __name__ == "__main__":
    main()
