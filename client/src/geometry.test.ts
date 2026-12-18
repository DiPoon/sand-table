import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import {
  Camera,
  dist,
  geometryFor,
  MapGeometry,
  maxCellPx,
  movementRoute,
  networkWeights,
  progressRatio,
  shownCities,
  shownCounters,
  battleRows,
  zoneHues,
  towards,
  waterLabelCells,
  type Point,
} from "./geometry";
import { edgeKey, StaticInfo, type Division } from "./store";

// The sample map's 4×4 grid, 100 apart.
const grid: Point[] = [];
for (let r = 0; r < 4; r++) for (let c = 0; c < 4; c++) grid.push({ x: 100 + c * 100, y: 100 + r * 100 });

function area(poly: Point[]): number {
  let s = 0;
  for (let i = 0; i < poly.length; i++) {
    const a = poly[i];
    const b = poly[(i + 1) % poly.length];
    s += a.x * b.y - b.x * a.y;
  }
  return Math.abs(s) / 2;
}

// Deterministic pseudo-random points.
function scatter(n: number, seed: number): Point[] {
  let s = seed;
  const rnd = () => ((s = (s * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
  return Array.from({ length: n }, () => ({ x: Math.round(rnd() * 1000), y: Math.round(rnd() * 600) }));
}

describe("MapGeometry", () => {
  it("cuts a grid into equal squares inside a margin of half the spacing", () => {
    const g = geometryFor(new StaticInfo(create(StaticDataSchema, { provinces: grid })));
    expect(g.bounds).toEqual({ x0: 50, y0: 50, x1: 450, y1: 450 });
    expect(g.cells).toHaveLength(16);
    for (const c of g.cells) expect(area(c)).toBeCloseTo(10000, 6);
  });

  it("finds the province by the nearest site", () => {
    const g = new MapGeometry(grid);
    expect(g.find({ x: 100, y: 100 })).toBe(0);
    expect(g.find({ x: 149, y: 60 })).toBe(0);
    expect(g.find({ x: 151, y: 60 })).toBe(1);
    expect(g.find({ x: 420, y: 430 })).toBe(15);
    expect(g.find({ x: 30, y: 100 })).toBe(-1);
    expect(g.find({ x: 200, y: 460 })).toBe(-1);
  });

  it("records every cell crossed by a fast pointer in either direction", () => {
    const g = new MapGeometry(grid);
    expect(g.crossed(grid[0], grid[11])).toEqual([0, 1, 5, 6, 10, 11]);
    expect(g.crossed(grid[11], grid[0])).toEqual([11, 10, 6, 5, 1, 0]);
    expect(g.crossed(grid[0], { x: 130, y: 130 })).toEqual([0]);
    expect(g.crossed(grid[0], { x: 20, y: 100 })).toEqual([0, -1]);
  });

  it("leaves an exact corner crossing ambiguous but detects a narrow pass through a neighbour", () => {
    const g = new MapGeometry(grid);
    expect(g.crossed(grid[0], grid[5])).toEqual([0, 5]);
    expect(g.crossed(grid[0], { x: 200, y: 199.99 })).toEqual([0, 1, 5]);
    expect(g.crossed(grid[0], { x: 199.99, y: 200 })).toEqual([0, 4, 5]);
  });

  it("lists each border once and only between cells that touch along a segment", () => {
    const g = new MapGeometry(grid);
    const shared = g.borders.filter((b) => b.q >= 0);
    const outer = g.borders.filter((b) => b.q < 0);
    // Grid neighbours only; diagonal cells meet in a point, not a segment.
    expect(shared).toHaveLength(24);
    for (const b of shared) {
      const dx = Math.abs((b.p % 4) - (b.q % 4));
      const dy = Math.abs(Math.floor(b.p / 4) - Math.floor(b.q / 4));
      expect(dx + dy).toBe(1);
      expect(b.p).toBeLessThan(b.q);
    }
    expect(outer.reduce((s, b) => s + Math.hypot(b.a.x - b.b.x, b.a.y - b.b.y), 0)).toBeCloseTo(1600, 6);
  });

  it("tiles the rectangle with irregular cells whose borders lie on both cells", () => {
    const pts = scatter(300, 7);
    const g = new MapGeometry(pts);
    const b = g.bounds;
    const total = g.cells.reduce((s, c) => s + area(c), 0);
    expect(total).toBeCloseTo((b.x1 - b.x0) * (b.y1 - b.y0), 3);
    pts.forEach((p, i) => {
      // Duplicate coordinates would share a cell; scatter() has none worth checking here.
      if (pts.findIndex((o) => o.x === p.x && o.y === p.y) === i) expect(g.find(p)).toBe(i);
    });
    for (const br of g.borders.filter((x) => x.q >= 0)) {
      const m = { x: (br.a.x + br.b.x) / 2, y: (br.a.y + br.b.y) / 2 };
      const dp = Math.hypot(m.x - pts[br.p].x, m.y - pts[br.p].y);
      const dq = Math.hypot(m.x - pts[br.q].x, m.y - pts[br.q].y);
      expect(dp).toBeCloseTo(dq, 6);
    }
  });

  it("finds a shared edge when four sites lie on one circle", () => {
    // From a generated map: 1, 3, 5 and 0 make an isosceles trapezoid of whole
    // numbers. d3 computes the circle's centre twice, a ulp apart, and keeps a
    // different one in each cell, so voronoi.neighbors misses 0–5 and 1–3.
    const sites = [
      { x: 245, y: 80 },
      { x: 227, y: 66 },
      { x: 193, y: 123 },
      { x: 247, y: 66 },
      { x: 296, y: 30 },
      { x: 229, y: 80 },
    ];
    const geo = new MapGeometry(sites);
    const along = (p: number, q: number) =>
      geo.borders.filter((b) => b.p === p && b.q === q).reduce((sum, b) => sum + dist(b.a, b.b), 0);
    expect(along(0, 5)).toBeGreaterThan(1);
    expect(along(1, 3)).toBeGreaterThan(1);
    // And no coast inside the map: every outer border lies on the bounds.
    const b = geo.bounds;
    const onBounds = (p: { x: number; y: number }) =>
      [p.x - b.x0, p.x - b.x1, p.y - b.y0, p.y - b.y1].some((d) => Math.abs(d) < 1e-9);
    for (const br of geo.borders.filter((br) => br.q < 0)) expect(onBounds(br.a) && onBounds(br.b)).toBe(true);
  });

  it("handles a single province", () => {
    const g = new MapGeometry([{ x: 10, y: 20 }]);
    expect(g.cells[0].length).toBe(4);
    expect(g.find({ x: 10, y: 20 })).toBe(0);
  });
});

describe("server polygons", () => {
  // The left cell juts past the bisector at x = 4. The middle one is concave,
  // and its right neighbour is water with no movement edge.
  const data = create(StaticDataSchema, {
    geometry: {
      spacing: 5,
      vertices: [
        [-2049, -1024], [3072, -1024], [10240, -1024], [16384, -1024],
        [6145, 4096],
        [-2049, 10240], [3072, 10240], [10240, 10240], [16384, 10240],
      ].map(([x, y]) => ({ x, y })),
    },
    terrains: [{ passable: true }, { passable: false }],
    provinces: [
      { x: 0, y: 4, polygon: [0, 1, 4, 6, 5] },
      { x: 8, y: 4, polygon: [1, 2, 7, 6, 4] },
      { x: 14, y: 4, polygon: [2, 3, 8, 7], terrain: 1 },
    ],
    edges: [{ a: 0, b: 1, distance: 8n }],
  });
  const st = new StaticInfo(fromBinary(StaticDataSchema, toBinary(StaticDataSchema, data)));
  const g = geometryFor(st);
  const tip = { x: 6 + 1 / 1024, y: 4 };

  it("preserves the fixed-point vertices, polygon order and every side including the coast", () => {
    expect(g.typical).toBe(5);
    expect(g.bounds).toEqual({ x0: -2 - 1 / 1024, y0: -1, x1: 16, y1: 10 });
    expect(g.cells[0]).toHaveLength(5);
    expect(g.cells[0][2]).toEqual(tip);
    expect(g.cells[0][2]).toBe(g.cells[1][4]);
    expect(g.borders.filter((s) => s.q < 0)).toHaveLength(8);
    expect(g.borders.filter((s) => s.q >= 0)).toEqual(expect.arrayContaining([
      { p: 0, q: 1, a: { x: 3, y: -1 }, b: tip },
      { p: 0, q: 1, a: tip, b: { x: 3, y: 10 } },
      { p: 1, q: 2, a: { x: 10, y: -1 }, b: { x: 10, y: 10 } },
    ]));
    expect(g.borders).toHaveLength(11);
  });

  it("hits the displayed cell on each side of the moved border and includes the rim", () => {
    expect(g.find({ x: 5, y: 4 })).toBe(0);
    expect(g.find({ x: 5, y: 0 })).toBe(1);
    expect(g.find(tip)).toBe(0);
    expect(g.find({ x: tip.x + 1 / 1024, y: 4 })).toBe(1);
    expect(g.find({ x: 16, y: 10 })).toBe(2);
    expect(g.find({ x: 16, y: 10 + 1 / 1024 })).toBe(-1);
  });

  it("counts a narrow visit even when both endpoints are in one cell, skipping a mere touch", () => {
    const up = (x: number) => g.crossed({ x, y: 9 }, { x, y: 0 });
    expect(up(6)).toEqual([1, 0, 1]);
    expect(up(tip.x)).toEqual([1]);
    expect(up(10)).toEqual([1]);
    expect(g.crossed({ x: -4, y: 4 }, { x: 18, y: 4 })).toEqual([-1, 0, 1, 2, -1]);
    expect(g.crossed({ x: 15, y: 9 }, { x: 0, y: 0 })).toEqual([2, 1, 0]);
  });

  it("selects the same shared side in both directions across a split border", () => {
    const sides = g.borders.filter((b) => b.p === 0 && b.q === 1);
    const segments = new Map([[edgeKey(0, 1, 3), sides]]);
    const mid = { x: (tip.x + 3) / 2, y: 7 };
    expect(movementRoute(g.sites, 0, [1, 0], segments)).toEqual({
      points: [mid, g.sites[1], mid, g.sites[0]], crossing: mid,
    });
  });
});

describe("movement on the generated map", () => {
  // p0050, p0052 and p0145 in data/maps/generated.yaml, with local vertex IDs.
  const sites = [{ x: 1065, y: 688 }, { x: 1090, y: 624 }, { x: 1099, y: 664 }];
  const g = new MapGeometry(sites, {
    spacing: 40,
    vertices: [
      [1063514, 725842], [1058384, 709641], [1082728, 668743], [1088905, 666098],
      [1089861, 666471], [1127936, 720512], [1127936, 721654], [1123106, 727354],
      [1077645, 734216], [1139160, 616824], [1144385, 654142], [1090014, 613619],
      [1160258, 667989],
    ].map(([x, y]) => ({ x: x / 1024, y: y / 1024 })),
    polygons: [[0, 1, 2, 3, 4, 5, 6, 7, 8], [9, 10, 4, 3, 11], [10, 12, 5, 4]],
  });
  const segments = new Map(g.borders.filter((b) => b.q >= 0).map((b) => [edgeKey(b.p, b.q, sites.length), [b]]));
  const mid = { x: 1063.8505859375, y: 650.66845703125 };

  it("keeps paths and counters out of p0145 on both approaches to the p0050–p0052 border", () => {
    expect(g.find({ x: 1077.5, y: 656 })).toBe(2);
    for (const [a, b] of [[0, 1], [1, 0]]) {
      const route = movementRoute(sites, a, [b], segments);
      expect(route.points).toEqual([mid, sites[b]]);
      expect(route.crossing).toEqual(mid);
      expect(g.crossed(sites[a], mid)).not.toContain(2);
      expect(g.crossed(mid, sites[b])).not.toContain(2);
      expect(g.find(towards(sites[a], sites[b], 0.99, route.crossing))).toBe(a);
      expect(towards(sites[a], sites[b], 1, route.crossing)).toEqual(mid);
    }
  });

  it("keeps the original straight route and midpoint on maps without server polygons", () => {
    const route = movementRoute(sites, 0, [1, 2]);
    expect(route.points).toEqual([sites[1], sites[2]]);
    expect(route.crossing).toBeUndefined();
    expect(towards(sites[0], sites[1], 1, route.crossing)).toEqual({ x: 1077.5, y: 656 });
  });
});

describe("progress", () => {
  const st = new StaticInfo(
    create(StaticDataSchema, {
      terrains: [
        { key: "plains", moveCost: 1000n, passable: true },
        { key: "hills", moveCost: 1500n, passable: true },
      ],
      provinces: [
        { key: "a", terrain: 0, x: 0, y: 0 },
        { key: "b", terrain: 1, x: 100, y: 0 },
      ],
      edges: [{ a: 0, b: 1, distance: 40n }],
    }),
  );
  const div = (d: Partial<Division>): Division => ({
    id: 1, faction: 1, type: 0, name: "", province: 0, strength: 1, org: 1, retreating: false,
    own: true, path: [1], waypoints: [], progress: 0, supply: 1000, army: 0, post: -1, shortage: 0, received: 0, halt: 0, enteredFrom: -1,
    walk: { path: [1], progress: 0, halt: 0 }, ...d,
  });

  it("is progress over distance × move cost of the next province", () => {
    // 40 km into hills (1500‰) = 60000; infantry gains 4000 a tick, so 15 ticks.
    expect(progressRatio(st, div({ progress: 4000 }))).toBeCloseTo(1 / 15);
    expect(progressRatio(st, div({ progress: 60000 }))).toBe(1);
    expect(progressRatio(st, div({ province: 1, path: [0], progress: 20000 }))).toBe(0.5);
  });

  it("is zero for divisions that stand still or are not ours", () => {
    expect(progressRatio(st, div({ path: [], progress: 4000 }))).toBe(0);
    expect(progressRatio(st, div({ own: false, progress: 4000 }))).toBe(0);
  });

  it("moves the counter at most to the border", () => {
    const a = { x: 0, y: 0 };
    const b = { x: 100, y: 50 };
    expect(towards(a, b, 0)).toEqual(a);
    expect(towards(a, b, 1)).toEqual({ x: 50, y: 25 });
    expect(towards(a, b, 0.5)).toEqual({ x: 25, y: 12.5 });
  });
});

describe("Camera", () => {
  it("round-trips between world and screen", () => {
    const c = new Camera();
    c.fit({ x0: 50, y0: 50, x1: 450, y1: 450 }, 800, 600, 0);
    expect(c.scale).toBe(1.5);
    expect(c.toScreen({ x: 250, y: 250 })).toEqual({ x: 400, y: 300 });
    const p = { x: 123, y: 321 };
    const q = c.toWorld(c.toScreen(p));
    expect(q.x).toBeCloseTo(p.x);
    expect(q.y).toBeCloseTo(p.y);
  });

  it("lets the whole map be seen in a window that has become smaller, wherever the view is", () => {
    const map = { x0: 0, y0: 0, x1: 4000, y1: 3500 };
    const c = new Camera();
    c.fit(map, 2560, 1300, 16, 40);
    c.pan(120, 40);
    const view = { x: c.x, y: c.y, scale: c.scale };
    c.limit(map, 1000, 600, 16, 40);
    expect({ x: c.x, y: c.y, scale: c.scale }).toEqual(view);
    c.zoomAt({ x: 500, y: 300 }, 1e-9);
    expect(3500 * c.scale).toBeCloseTo((600 - 32) / 2, 6);
    // In a larger one a view from further out than its limit is left alone too.
    c.limit(map, 2560, 1300, 16, 40);
    const far = c.scale;
    c.zoomAt({ x: 500, y: 300 }, 1);
    expect(c.scale).toBe(far);
    // Nor does a view from as close as it gets fall back when the window shrinks.
    c.zoomAt({ x: 500, y: 300 }, 1e9);
    const close = c.scale;
    c.limit(map, 1000, 600, 16, 40);
    c.zoomAt({ x: 500, y: 300 }, 1.1);
    expect(c.scale).toBe(close);
    c.zoomAt({ x: 500, y: 300 }, 0.5);
    c.limit(map, 1000, 600, 16, 40);
    expect(c.maxScale).toBeLessThan(close);
  });

  it("zooms in on a large map until a cell is big enough for names and markers", () => {
    // Small map: 12 times the whole view already makes 40-unit cells 4 × 12 × 40 px.
    const small = new Camera();
    small.fit({ x0: 0, y0: 0, x1: 400, y1: 400 }, 1600, 1600, 0, 40);
    expect(small.maxScale).toBe(48);
    // Large map: the whole view shows cells of 1 px; 12 times would stop at 12 px.
    const large = new Camera();
    large.fit({ x0: 0, y0: 0, x1: 40000, y1: 40000 }, 1000, 1000, 0, 40);
    expect(large.scale * 40).toBe(1);
    expect(large.maxScale * 40).toBe(maxCellPx);
    // Without a typical spacing, only the view counts.
    const plain = new Camera();
    plain.fit({ x0: 0, y0: 0, x1: 40000, y1: 40000 }, 1000, 1000, 0);
    expect(plain.maxScale).toBeCloseTo(12 * plain.scale);
  });

  it("zooms around the cursor and pans by screen pixels", () => {
    const c = new Camera();
    c.fit({ x0: 0, y0: 0, x1: 100, y1: 100 }, 100, 100, 0);
    const under = c.toWorld({ x: 30, y: 70 });
    c.zoomAt({ x: 30, y: 70 }, 2);
    expect(c.scale).toBe(2);
    const after = c.toWorld({ x: 30, y: 70 });
    expect(after.x).toBeCloseTo(under.x);
    expect(after.y).toBeCloseTo(under.y);
    c.zoomAt({ x: 0, y: 0 }, 1000);
    expect(c.scale).toBe(c.maxScale);
    const before = c.toScreen({ x: 10, y: 10 });
    c.pan(5, -3);
    const moved = c.toScreen({ x: 10, y: 10 });
    expect(moved.x - before.x).toBeCloseTo(5);
    expect(moved.y - before.y).toBeCloseTo(-3);
  });
});

describe("battleRows", () => {
  it("puts the attackers on the side they came in from, below when that is not known", () => {
    expect(battleRows(30, 12, [-40])).toEqual({ defend: 21, attack: -21 });
    expect(battleRows(30, 12, [40])).toEqual({ defend: -21, attack: 21 });
    expect(battleRows(30, 12, [-40, 25])).toEqual({ defend: 21, attack: -21 });
    expect(battleRows(30, 12, [])).toEqual({ defend: -21, attack: 21 });
  });
});

describe("shownCounters", () => {
  it("shows everything that fits, and folds the rest behind one box", () => {
    expect(shownCounters(3, 3)).toBe(3);
    expect(shownCounters(4, 3)).toBe(2); // two counters and "+2"
    expect(shownCounters(1, 0)).toBe(1);
  });

  it("always shows one counter, even when zoomed out", () => {
    expect(shownCounters(2, 1)).toBe(1); // one counter and "+1"
    expect(shownCounters(5, 1)).toBe(1);
    expect(shownCounters(5, 0)).toBe(1);
  });
});

describe("zoneHues", () => {
  const gap = (x: number, y: number) => {
    const d = Math.abs(x - y) % 360;
    return Math.min(d, 360 - d);
  };

  it("keeps bordering zones apart in hue", () => {
    // 15 and 49 are 34 apart: 4.7° apart on a plain golden-angle walk.
    const plain = (id: number) => (id * 137.508) % 360;
    expect(gap(plain(15), plain(49))).toBeLessThan(5);
    const hues = zoneHues(60, [[15, 49]]);
    expect(gap(hues[15], hues[49])).toBeGreaterThanOrEqual(40);
    // Zones without neighbours keep the plain walk.
    expect(hues[7]).toBeCloseTo(plain(7));
  });

  it("finds room on a crowded grid", () => {
    // A 10 × 10 grid of zones with diagonals: up to 8 neighbours each.
    const pairs: [number, number][] = [];
    const id = (r: number, c: number) => r * 10 + c + 1;
    for (let r = 0; r < 10; r++)
      for (let c = 0; c < 10; c++)
        for (const [dr, dc] of [[0, 1], [1, 0], [1, 1], [1, -1]]) {
          const rr = r + dr;
          const cc = c + dc;
          if (rr < 10 && cc >= 0 && cc < 10) pairs.push([id(r, c), id(rr, cc)]);
        }
    const hues = zoneHues(100, pairs);
    for (const [a, b] of pairs) expect(gap(hues[a], hues[b])).toBeGreaterThanOrEqual(40);
  });
});

describe("networkWeights", () => {
  it("goes by the size of a cell on screen", () => {
    // 42 px a cell: the generated map at 1 px a km.
    expect(networkWeights(42)).toEqual({ zoom: 1, river: 1.6, sleepers: false });
    // Zoomed out, or a 5 km map at full view (cells about 15 px): thin and quiet.
    expect(networkWeights(15)).toMatchObject({ river: 1.2, sleepers: false });
    expect(networkWeights(15).zoom).toBeCloseTo(0.36, 2);
    expect(networkWeights(5).zoom).toBe(0.35);
    // Zoomed in: full width, sleepers.
    expect(networkWeights(60)).toMatchObject({ zoom: 1, sleepers: true });
    expect(networkWeights(200).river).toBe(3);
  });
});

describe("shownCities", () => {
  const city = (id: number, level: number, x: number, y = 0) => ({ id, level, x, y, w: 40, h: 16 });
  const ids = (cities: ReturnType<typeof city>[], most = 99) => shownCities(cities, most).map((c) => c.id);

  it("names the largest factories first, as many as asked", () => {
    expect(ids([city(1, 2, 0), city(2, 10, 100), city(3, 7, 200)], 2)).toEqual([2, 3]);
  });

  it("leaves out a name that would run into a larger city's, not one it would run into itself", () => {
    expect(ids([city(1, 5, 0), city(2, 9, 30)])).toEqual([2]);
    expect(ids([city(1, 5, 0), city(2, 9, 30), city(3, 2, 0, 20)])).toEqual([2, 3]);
    expect(ids([city(1, 5, 0), city(2, 9, 41)])).toEqual([2, 1]);
    expect(shownCities([city(1, 5, 0), city(2, 9, 41)], 99, 2).map((c) => c.id)).toEqual([2]);
  });

  it("lets a large city try its other places before a smaller one has its turn", () => {
    const second = { ...city(2, 9, 10), others: [{ x: 10, y: 8 }, { x: 10, y: 20 }] };
    const shown = shownCities([city(1, 10, 0), second, city(3, 3, 10, 22)], 99);
    expect(shown.map(({ id, x, y }) => [id, x, y])).toEqual([[1, 0, 0], [2, 10, 20]]);
  });

  it("does not depend on where the map is", () => {
    const cities = [city(1, 5, 0), city(2, 5, 30), city(3, 8, 65)];
    const moved = cities.map((c) => ({ ...c, x: c.x - 900, y: c.y + 70 }));
    expect(ids(moved)).toEqual(ids(cities));
  });
});

describe("waterLabelCells", () => {
  const water = 9;
  const passable = (t: number) => t !== water;
  // Cells in a row along y = 0 and one more far away; neighbours in the row share a border.
  const row = (names: string[]) => names.map((name, k) => ({ name, x: k * 10, y: 0, terrain: water }));
  const chain = (n: number) => Array.from({ length: n - 1 }, (_, k) => ({ p: k, q: k + 1 }));

  it("names each body of water once, in its middle cell", () => {
    const provinces = [
      ...row(["Lake Ash", "Lake Ash", "Lake Ash"]), // the middle one, 1, is named
      { name: "Lake Elm", x: 99, y: 99, terrain: water },
      { name: "", x: 50, y: 50, terrain: water }, // the open sea
      { name: "Plainsford", x: 5, y: 5, terrain: 0 }, // land is labelled elsewhere
    ];
    const borders = [...chain(3), { p: 2, q: -1 }];
    expect([...waterLabelCells(provinces, passable, borders)].sort()).toEqual([1, 3]);
  });

  it("names two separate lakes that share a name each", () => {
    // Mill Pond, open sea, Mill Pond: the two ponds do not touch.
    const provinces = row(["Mill Pond", "Mill Pond", "", "Mill Pond", "Mill Pond"]);
    const labels = [...waterLabelCells(provinces, passable, chain(5))].sort();
    expect(labels).toHaveLength(2);
    expect(labels[0]).toBeLessThan(2);
    expect(labels[1]).toBeGreaterThan(2);
  });
});
