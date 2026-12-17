#!/usr/bin/env python3
"""Cuts the small geographic data of one map out of the public raw data.

Nothing in the repository runs this: the checks and the builds read what it
wrote (data/geo/<map>/). Run it again only to change the frame, the resolution
or the sources. data/geo/README.md says where the raw files come from and
gives the whole command.

It uses floating point and trigonometry, so two machines may differ in the last
digit of a file. The map generator starts from the committed files and is
integers all the way, so the map itself is the same everywhere.

Needs numpy, pillow, tifffile and imagecodecs.
"""

import argparse
import json
import math
import zipfile
from io import BytesIO
from pathlib import Path

import numpy as np
import tifffile
from PIL import Image, ImageDraw

Image.MAX_IMAGE_PIXELS = None  # the land cover is one large picture

RADIUS = 6371.0072  # km, the sphere with the Earth's surface area
SUPER = 4  # samples a side of one pixel

# The frame of each map: the point the projection touches, the box around it in
# km (east and south are positive), and the km a pixel covers.
FRAMES = {
    "europe": {"lat": 50.0, "lon": 25.0, "west": -3100, "east": 2430, "north": -2370, "south": 2300, "pixel": 10},
}

SEA, LAKE = 0, 1  # the first two regions; the rest are numbered from 2
SMALLEST_LAKE = 250  # km²; smaller ones are part of the land around them
NAMED_LAKE = 1500  # km²; the lakes large enough for a name on the map


def project(frame, lat, lon):
    """Lambert azimuthal equal-area: areas stay in proportion all over the map.

    Gives km from the frame's north-west corner, east and south.
    """
    lat, lon = np.radians(lat), np.radians(np.asarray(lon) - frame["lon"])
    lat0 = math.radians(frame["lat"])
    cos_c = math.sin(lat0) * np.sin(lat) + math.cos(lat0) * np.cos(lat) * np.cos(lon)
    k = RADIUS * np.sqrt(2 / np.maximum(1 + cos_c, 1e-6))
    x = k * np.cos(lat) * np.sin(lon)
    y = k * (math.cos(lat0) * np.sin(lat) - math.sin(lat0) * np.cos(lat) * np.cos(lon))
    return x - frame["west"], -y - frame["north"]


def unproject(frame, x, y):
    """The latitude and longitude of points in km from the north-west corner."""
    x, y = x + frame["west"], -(y + frame["north"])
    lat0 = math.radians(frame["lat"])
    rho = np.maximum(np.hypot(x, y), 1e-9)
    c = 2 * np.arcsin(rho / (2 * RADIUS))
    lat = np.arcsin(np.cos(c) * math.sin(lat0) + y * np.sin(c) * math.cos(lat0) / rho)
    lon = np.arctan2(x * np.sin(c), rho * math.cos(lat0) * np.cos(c) - y * math.sin(lat0) * np.sin(c))
    return np.degrees(lat), np.degrees(lon) + frame["lon"]


def features(raw, name):
    text = (raw / "ne-vector" / f"{name}.geojson").read_text(encoding="utf-8")
    for feature in json.loads(text)["features"]:
        # Older layers write their property names in capitals.
        yield {k.lower(): v for k, v in feature["properties"].items()}, feature["geometry"]


def polygons(geometry):
    if geometry is None:
        return []
    return [geometry["coordinates"]] if geometry["type"] == "Polygon" else geometry["coordinates"]


class Canvas:
    """Draws polygons given in degrees at SUPER samples a pixel."""

    def __init__(self, frame, mode="L"):
        self.frame = frame
        self.scale = SUPER / frame["pixel"]
        size = (round((frame["east"] - frame["west"]) * self.scale), round((frame["south"] - frame["north"]) * self.scale))
        self.image = Image.new(mode, size)
        self.draw = ImageDraw.Draw(self.image)

    def ring(self, ring, value):
        points = np.array([p[:2] for p in ring], dtype=float)
        # Far from the frame the projection folds over: leave rings there out.
        if not near(self.frame, points):
            return
        x, y = project(self.frame, points[:, 1], points[:, 0])
        self.draw.polygon(list(zip((x * self.scale).tolist(), (y * self.scale).tolist())), fill=value)

    def array(self):
        return np.array(self.image)


def near(frame, points):
    lon, lat = points[:, 0], points[:, 1]
    return bool(np.any((np.abs(lon - frame["lon"]) < 65) & (lat > 15) & (lat < 85)))


def blocks(array):
    """The SUPER × SUPER samples of every pixel on the last axis."""
    h, w = array.shape[0] // SUPER, array.shape[1] // SUPER
    return array.reshape(h, SUPER, w, SUPER).swapaxes(1, 2).reshape(h, w, SUPER * SUPER)


def write_pgm(path, array, most):
    """A binary PGM: a text header and the numbers, two bytes big-endian over 255."""
    kind = ">u2" if most > 255 else "u1"
    assert array.min() >= 0 and array.max() <= most, path
    header = f"P5\n{array.shape[1]} {array.shape[0]}\n{most}\n"
    path.write_bytes(header.encode() + array.astype(kind).tobytes())


def area(ring):
    """km² of a small ring in degrees."""
    p = np.array([q[:2] for q in ring], dtype=float)
    x = np.radians(p[:, 0]) * np.cos(np.radians(p[:, 1].mean())) * RADIUS
    y = np.radians(p[:, 1]) * RADIUS
    return abs(np.dot(x, np.roll(y, 1)) - np.dot(y, np.roll(x, 1))) / 2


def water(raw, frame):
    """Samples of land (1) and of lakes (1), at SUPER a pixel."""
    land, lakes = Canvas(frame), Canvas(frame)
    for _, geometry in features(raw, "ne_10m_land"):
        for rings in polygons(geometry):
            land.ring(rings[0], 1)
            for hole in rings[1:]:
                land.ring(hole, 0)
    for _, geometry in features(raw, "ne_10m_lakes"):
        for rings in polygons(geometry):
            if near(frame, np.array([p[:2] for p in rings[0]], dtype=float)) and area(rings[0]) >= SMALLEST_LAKE:
                lakes.ring(rings[0], 1)
                for island in rings[1:]:
                    lakes.ring(island, 0)
    return land.array(), lakes.array()


def regions(raw, frame, land, lakes):
    """A region for every pixel: the sea, a lake, or the first-level division of a country it lies in."""
    canvas = Canvas(frame, "I")
    names = []
    for p, geometry in features(raw, "ne_10m_admin_1_states_provinces"):
        rings = [r for r in polygons(geometry) if near(frame, np.array([q[:2] for q in r[0]], dtype=float))]
        if rings:
            names.append((p["adm0_a3"], p["iso_3166_2"] or p["adm1_code"], p["name_ko"] or p["name"] or "", rings))
    names.sort(key=lambda n: n[:2])
    for k, (_, _, _, rings) in enumerate(names):
        for polygon in rings:
            canvas.ring(polygon[0], k + 2)
    samples = blocks(canvas.array())
    middle = SUPER * SUPER // 2 + SUPER // 2
    found = samples[..., middle].copy()
    for s in range(SUPER * SUPER):  # a pixel whose middle is not in any: any sample of it
        found = np.where(found == 0, samples[..., s], found)
    wet = blocks(land).sum(axis=2) * 2 < SUPER * SUPER
    lake = blocks(lakes).sum(axis=2) * 2 >= SUPER * SUPER
    # Land no region covers (the coasts of two layers differ a little) takes its neighbour's.
    for _ in range(6):
        for axis, step in ((0, 1), (0, -1), (1, 1), (1, -1)):
            found = np.where(found == 0, np.roll(found, step, axis), found)
    found = np.where(wet, SEA, found)
    found = np.where(lake, LAKE, found)
    used = np.unique(found)
    used = used[used >= 2]
    renumber = np.zeros(len(names) + 2, dtype=int)
    renumber[LAKE] = LAKE
    renumber[used] = np.arange(len(used)) + 2
    return renumber[found], [names[u - 2][:3] for u in used]


def sample_points(frame):
    """Latitude and longitude of the middle of every sample."""
    step = frame["pixel"] / SUPER
    x = np.arange((frame["east"] - frame["west"]) / step) * step + step / 2
    y = np.arange((frame["south"] - frame["north"]) / step) * step + step / 2
    return unproject(frame, *np.meshgrid(x, y))


def relief(raw, lat, lon, land):
    """The mean height of a pixel's land and the height between its low and high ground, in m."""
    heights = tifffile.imread(raw / "etopo" / "ETOPO_2022_v1_60s_N90W180_surface.tif")
    rows = np.clip(((90 - lat) * 60).astype(int), 0, heights.shape[0] - 1)
    cols = ((lon + 180) * 60).astype(int) % heights.shape[1]
    # The sea is not a deep valley: below it counts as its surface. Dry land under the sea keeps its height.
    samples = np.where(land == 1, heights[rows, cols], 0).astype(float)
    samples = blocks(samples)
    return samples.mean(axis=2), samples.max(axis=2) - samples.min(axis=2)


def land_cover(raw, lat, lon):
    """The colour of the Natural Earth I land cover at every sample."""
    with zipfile.ZipFile(raw / "ne1-lc" / "NE1_LR_LC.zip") as z:
        name = next(n for n in z.namelist() if n.endswith(".tif"))
        picture = np.array(Image.open(BytesIO(z.read(name))).convert("RGB"))
    per_degree = picture.shape[1] / 360
    rows = np.clip(((90 - lat) * per_degree).astype(int), 0, picture.shape[0] - 1)
    cols = ((lon + 180) * per_degree).astype(int) % picture.shape[1]
    return picture[rows, cols].astype(int)


def trees(colour):
    """How wooded, from 0 to 100: that picture goes from pale ground to green as the tree cover grows."""
    red, green = colour[..., 0], colour[..., 1]
    wooded = np.clip((green - red) * 4 + 20, 0, 100)
    return blocks(wooded).mean(axis=2)


def simplify(points, tolerance):
    """Douglas-Peucker."""
    if len(points) < 3:
        return points
    a, b = np.array(points[0]), np.array(points[-1])
    line = b - a
    length = np.hypot(*line)
    rest = np.array(points[1:-1]) - a
    off = np.hypot(*rest.T) if length == 0 else np.abs(line[0] * rest[:, 1] - line[1] * rest[:, 0]) / length
    k = int(off.argmax())
    if off[k] <= tolerance:
        return [points[0], points[-1]]
    return simplify(points[: k + 2], tolerance)[:-1] + simplify(points[k + 1 :], tolerance)


def rivers(raw, frame):
    """Centre lines in km, the larger first."""
    width, height = frame["east"] - frame["west"], frame["south"] - frame["north"]
    out = []
    for layer in ("ne_10m_rivers_lake_centerlines", "ne_10m_rivers_europe"):
        for p, geometry in features(raw, layer):
            if geometry is None or p["scalerank"] is None or p["featurecla"] not in ("River", "Lake Centerline"):
                continue
            lines = [geometry["coordinates"]] if geometry["type"] == "LineString" else geometry["coordinates"]
            for line in lines:
                degrees = np.array([q[:2] for q in line], dtype=float)
                if not near(frame, degrees):
                    continue
                x, y = project(frame, degrees[:, 1], degrees[:, 0])
                inside = (x >= 0) & (x <= width) & (y >= 0) & (y <= height)
                if inside.sum() < 2:
                    continue
                first, last = np.flatnonzero(inside)[[0, -1]]
                points = simplify([tuple(q) for q in np.stack([x, y], 1)[first : last + 1]], 2.0)
                if len(points) >= 2:
                    out.append((int(p["scalerank"]), p["name_en"] or p["name"] or "", [(round(a), round(b)) for a, b in points]))
    out.sort()
    return out


def cities(raw, frame):
    width, height = frame["east"] - frame["west"], frame["south"] - frame["north"]
    out = []
    for p, _ in features(raw, "ne_10m_populated_places"):
        if abs(p["longitude"] - frame["lon"]) > 90:
            continue
        x, y = (float(v) for v in project(frame, p["latitude"], p["longitude"]))
        if 0 <= x <= width and 0 <= y <= height:
            out.append((-int(p["pop_max"]), p["nameascii"], p["name_ko"], p["adm0_a3"], round(x), round(y)))
    out.sort()
    return out


def lake_names(raw, frame):
    """The larger lakes by name, at the middle of their outline."""
    width, height = frame["east"] - frame["west"], frame["south"] - frame["north"]
    out = []
    for p, geometry in features(raw, "ne_10m_lakes"):
        for rings in polygons(geometry):
            degrees = np.array([q[:2] for q in rings[0]], dtype=float)
            if not near(frame, degrees) or area(rings[0]) < NAMED_LAKE:
                continue
            x, y = project(frame, degrees[:, 1], degrees[:, 0])
            x, y = (x.min() + x.max()) / 2, (y.min() + y.max()) / 2
            if 0 <= x <= width and 0 <= y <= height and (p["name_ko"] or p["name"]):
                out.append((-round(area(rings[0])), p["name_ko"] or p["name"], round(x), round(y)))
    out.sort()
    return out


def graticule(frame):
    """Where whole degrees fall, so that the hand-written tables can use latitude and longitude."""
    lat = range(24, 75)
    lon = range(-20, 91)
    grid_lon, grid_lat = np.meshgrid(list(lon), list(lat))
    x, y = project(frame, grid_lat, grid_lon)
    return lat, lon, np.rint(x).astype(int), np.rint(y).astype(int)


def quoted(text):
    return json.dumps(text, ensure_ascii=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--raw", type=Path, required=True, help="directory of the raw data")
    parser.add_argument("--out", type=Path, required=True, help="directory to write to")
    parser.add_argument("--frame", choices=FRAMES, default="europe")
    args = parser.parse_args()
    frame, raw, out = FRAMES[args.frame], args.raw, args.out
    out.mkdir(parents=True, exist_ok=True)
    mark = "# Extracted by data/geo/extract.py from the sources in data/geo/README.md.\n"

    land, lakes = water(raw, frame)
    land = land * (1 - lakes)
    write_pgm(out / "land.pgm", np.rint(blocks(land).mean(axis=2) * 200), 200)
    region, names = regions(raw, frame, np.maximum(land, lakes), lakes)
    write_pgm(out / "region.pgm", region, 65535)
    lat, lon = sample_points(frame)
    height, rough = relief(raw, lat, lon, land)
    write_pgm(out / "height.pgm", np.clip(np.rint(height / 20), 0, 255), 255)
    write_pgm(out / "relief.pgm", np.clip(np.rint(rough / 10), 0, 255), 255)
    write_pgm(out / "trees.pgm", np.rint(trees(land_cover(raw, lat, lon))), 100)

    text = [mark, "# The frame in km, and the numbers of region.pgm from 2 on: 0 is the sea and 1 a lake.\n"]
    text.append(f"width: {frame['east'] - frame['west']}\nheight: {frame['south'] - frame['north']}\npixel: {frame['pixel']}\n")
    text.append("# [country, division, name]\nregions:\n")
    text += [f"  - [{a}, {quoted(b)}, {quoted(c)}]\n" for a, b, c in names]
    text.append("# The larger lakes, the largest first: [name, x, y] in km.\nlakes:\n")
    text += [f"  - [{quoted(n)}, {a}, {b}]\n" for _, n, a, b in lake_names(raw, frame)]
    lats, lons, x, y = graticule(frame)
    text.append(f"# Where whole degrees fall, [x, y] in km: from {lats[0]}N southernmost, a row each, from {lons[0]} east.\n")
    text.append(f"graticule:\n  south: {lats[0]}\n  west: {lons[0]}\n  rows:\n")
    for row_x, row_y in zip(x, y):
        text.append("    - [" + ", ".join(f"[{a}, {b}]" for a, b in zip(row_x, row_y)) + "]\n")
    (out / "frame.yaml").write_text("".join(text), encoding="utf-8")

    text = [mark, "# [name, Korean name, country, people, x, y], the largest first; x and y in km.\n"]
    text += [f"- [{quoted(n)}, {quoted(k)}, {c}, {-p}, {a}, {b}]\n" for p, n, k, c, a, b in cities(raw, frame)]
    (out / "cities.yaml").write_text("".join(text), encoding="utf-8")

    text = [mark, "# [rank, name, [x, y, x, y, ...]], the largest first; x and y in km.\n"]
    for rank, name, points in rivers(raw, frame):
        text.append(f"- [{rank}, {quoted(name)}, [{', '.join(f'{a}, {b}' for a, b in points)}]]\n")
    (out / "rivers.yaml").write_text("".join(text), encoding="utf-8")


if __name__ == "__main__":
    main()
