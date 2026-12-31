import { describe, expect, it, vi } from "vitest";
import { Renderer } from "./render";
import { type Border, movementRoute } from "./geometry";
import { edgeKey } from "./store";
import { byCorps, crosses, IN_FULL, isCrowd, roads, Routes, shows } from "./ways";

describe("the ways of a crowd", () => {
  it("are of a crowd from many on, and until few are left", () => {
    let was = false;
    const seen = [IN_FULL, IN_FULL + 1, IN_FULL, 31, 30, IN_FULL].map((n) => (was = isCrowd(was, n)));
    expect(seen).toEqual([false, true, true, true, false, false]);
  });

  it("are the steps that any of them takes, each once", () => {
    const { steps, arrivals } = roads([
      { province: 0, path: [1, 2, 3] },
      { province: 4, path: [1, 2] },
      { province: 3, path: [2, 1] }, // against the others
      { province: 5, path: [] },
    ], 6);
    expect(steps).toEqual([[0, 1], [1, 2], [2, 3], [4, 1]]);
    expect(arrivals).toEqual([[2, 3], [1, 2], [2, 1]]);
  });

  it("are no more for thousands than for one", () => {
    const path = Array.from({ length: 60 }, (_, i) => i + 1);
    const { steps, arrivals } = roads(Array.from({ length: 3500 }, (_, i) => ({ province: i % 60, path: path.slice(i % 60) })), 61);
    expect(steps).toHaveLength(60);
    expect(arrivals).toEqual([[59, 60]]);
  });
});

it("a line is on the screen where any of it is", () => {
  const seen = (...[ax, ay, zx, zy]: number[]) => crosses({ x: ax, y: ay }, { x: zx, y: zy }, 100, 50, 10);
  expect(seen(20, 20, 30, 30)).toBe(true);
  expect([seen(-500, 20, 500, 20), seen(50, 500, 50, -500), seen(-50, -50, 150, 100)]).toEqual([true, true, true]); // right across
  expect([seen(-5, 20, -50, 20), seen(-15, 20, -50, 20), seen(20, 65, 90, 65)]).toEqual([true, false, false]);
  // Beyond the left at one end and above at the other: past the corner, not over the screen.
  expect([seen(-60, 20, 20, -60), seen(-60, 40, 60, -30)]).toEqual([false, true]);
});

describe("the routes of divisions", () => {
  const sites = Array.from({ length: 64 }, (_, i) => ({ x: (i % 8) * 10, y: Math.floor(i / 8) * 10 }));

  it("are kept while the way is the same array, and laid anew from another province or for another array", () => {
    const border: Border = { p: 1, q: 2, a: { x: 14, y: 3 }, b: { x: 16, y: 5 } } as Border;
    const segments = new Map([[edgeKey(1, 2, 64), [border]]]);
    const routes = new Routes(sites, segments);
    const path = [1, 2, 10];
    const first = routes.of({ province: 0, path })!;
    expect(first).toMatchObject(movementRoute(sites, 0, path, segments));
    expect(first.points).toHaveLength(4); // through the opening of the border too
    expect(routes.of({ province: 0, path })).toBe(first);
    const second = [2, 10];
    expect(routes.of({ province: 1, path: second })).toMatchObject(movementRoute(sites, 1, second, segments));
    // As when the plan is there before the server says that it arrived: the first step is another one.
    expect(routes.of({ province: 9, path })).toMatchObject({ ...movementRoute(sites, 9, path, segments), box: { x0: 10, y0: 0, x1: 20, y1: 10 } });
    expect(routes.of({ province: 0, path: [] })).toBeUndefined();
  });

  it("are one for all that go the same way from the same province", () => {
    const routes = new Routes(sites);
    const route = routes.of({ province: 0, path: [1, 2, 10] })!;
    expect(routes.of({ province: 0, path: [1, 2, 10] })).toBe(route);
    // By another way to the same place, only a part of it, or the same steps from another province.
    for (const [province, path] of [[0, [1, 9, 10]], [0, [1, 2]], [0, [1, 2, 10, 11]], [8, [1, 2, 10]]] as const) {
      expect(routes.of({ province, path })).toMatchObject(movementRoute(sites, province, path));
    }
    // Of a match that goes on for hours not all are kept, and what comes after is right all the same.
    for (let n = 0; n < 10_000; n++) {
      const path = [n % 64, (n >> 6) % 64, n % 7];
      expect(routes.of({ province: 5, path })!.points).toEqual(movementRoute(sites, 5, path).points);
    }
    expect(routes.of({ province: 0, path: [1, 2, 10] })).not.toBe(route);
  });

  it("show where any of their lines crosses the screen", () => {
    let seed = 5;
    const roll = (below: number) => Math.floor(((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648) * below);
    const routes = new Routes(sites);
    const seen = [0, 0];
    for (let n = 0; n < 4000; n++) {
      const path = Array.from({ length: 1 + roll(4) }, () => roll(64));
      const route = routes.of({ province: roll(64), path })!;
      const [scale, left, top] = [1 + roll(8), roll(500), roll(500)];
      const toScreen = ({ x, y }: { x: number; y: number }) => ({ x: x * scale - left, y: y * scale - top });
      const from = { x: roll(700) - 300, y: roll(700) - 300 }; // the counter may be beside its province
      const line = [from, ...route.points.map(toScreen)];
      const any = line.slice(1).some((to, i) => crosses(line[i], to, 100, 80, 6));
      expect(shows(from, route, toScreen, 100, 80, 6), `${n}`).toBe(any);
      seen[Number(any)]++;
      // The same for each of several that share it, whichever is asked for first.
      const beyond = new Map<typeof route, boolean>();
      for (const at of [from, { x: from.x + 400, y: from.y }, { x: from.x, y: from.y + 400 }, from]) {
        expect(shows(at, route, toScreen, 100, 80, 6, beyond), `${n}`).toBe(shows(at, route, toScreen, 100, 80, 6));
      }
    }
    expect(Math.min(...seen)).toBeGreaterThan(500);
  });
});

it("a crowd is drawn corps by corps, in the same order wherever its divisions stand", () => {
  // Those that are selected come last.
  expect(byCorps([5, Infinity, 2, 5], (corps) => corps)).toEqual([[2, [2]], [5, [5, 5]], [Infinity, [Infinity]]]);
});

describe("what is drawn of the ways", () => {
  // A row of provinces, 100 apart, and a renderer without a screen that counts what it draws.
  const LONG = 30;
  interface Scene { count: number; selected?: number; queued?: boolean; width?: number; army?: number; at?: (id: number) => number; walks?: (id: number) => boolean; left?: boolean; posts?: boolean;
    /** Other provinces, and the way that a division takes over them. */
    land?: { x: number; y: number }[]; way?: (id: number) => number[];
    /** How far down the land is on the screen in each drawing. Only the last one counts. */
    downs?: number[] }
  const draw = ({ count, selected = 0, queued = false, width = 100 * LONG, army = 7, at = (id) => id % (LONG - 2), walks = () => true, left = false, posts = false, land, way, downs = [0] }: Scene) => {
    // A path knows its circles, and its corners from one closing to the next.
    vi.stubGlobal("Path2D", class {
      arcs: number[] = [];
      shapes: number[][][] = [];
      private open: number[][] = [];
      moveTo(x: number, y: number) { this.open = [[x, y]]; }
      lineTo(x: number, y: number) { this.open.push([x, y]); }
      arc(x: number) { this.arcs.push(x); }
      addPath() {}
      closePath() { this.shapes.push(this.open); }
    });
    let filled: { arcs: number[]; shapes: number[][][] }[] = [];
    const calls = { stroke: 0, fill: 0 };
    const queues: string[] = []; // the colour of each broken line to what is queued
    let dash = "";
    const lines: string[] = []; // the colour and width of each stroke
    const pen: Record<string | symbol, unknown> = {};
    const counted = (name: string | symbol) => (what?: { arcs: number[]; shapes: number[][][] } | number[]) => {
      if (name === "fill" && what && "shapes" in what && what.shapes.length) filled.push(what);
      if (name === "setLineDash") dash = String(what);
      if (name === "restore") dash = "";
      if (name === "stroke" && dash === "2,6") queues.push(String(pen.strokeStyle));
      if (name in calls) calls[name as keyof typeof calls]++;
      if (name === "stroke") lines.push(`${String(pen.strokeStyle)} ${String(pen.lineWidth)}`);
    };
    const sites = land ?? Array.from({ length: LONG }, (_, i) => ({ x: 100 * i, y: 50 }));
    const routes = new Routes(sites);
    const renderer = Object.assign(Object.create(Renderer.prototype), {
      ctx: new Proxy({}, { get: (_, name) => counted(name), set: (_, name, value) => ((pen[name] = value), true) }),
      geo: { sites, spacing: Array(sites.length).fill(100) },
      st: {}, width, height: 100, crowds: { held: false, others: false, posts },
    });
    const placed = Array.from({ length: count }, (_, id) => {
      const province = at(id);
      const step = left ? -1 : 1;
      const path = way ? way(id) : walks(id) ? [province + step, province + 2 * step] : [];
      const d = { id, own: true, faction: 1, army: 7, province, path, waypoints: queued ? [LONG - 1] : [], post: queued ? -1 : LONG - 1, halt: 0, retreating: false };
      return { d, ...sites[province], w: 0, h: 0, route: routes.of(d) };
    });
    const hl = { army, picked: new Set(), pending: [], selected: new Set(placed.slice(0, selected).map((p) => p.d.id)) };
    for (const down of downs) {
      filled = [];
      const cam = { scale: 1, toScreen: (p: { x: number; y: number }) => ({ x: p.x, y: p.y + down }) };
      renderer.drawWays({ army: () => ({ place: 1 }), attacks: () => false }, cam, hl, placed.map((p) => ({ ...p, y: p.y + down })), new Set([7]));
    }
    vi.unstubAllGlobals();
    const { held, others } = (renderer as unknown as { crowds: { held: boolean; others: boolean } }).crowds;
    return { calls, lines, queues, filled, crowds: { held, others } };
  };
  const drawn = (count: number, selected: boolean, queued = false) => draw({ count, selected: selected ? count : 0, queued }).calls;

  it("is each way, its end and the post of a few divisions", () => {
    expect(drawn(10, false).fill).toBe(10);
    expect(drawn(10, false).stroke).toBeGreaterThan(20);
  });

  it("is no more for thousands than for a crowd", () => {
    for (const selected of [false, true]) {
      const some = drawn(IN_FULL + 1, selected);
      expect(some.stroke).toBeLessThan(10);
      expect(drawn(3500, selected)).toEqual(some);
    }
    // What is queued after the way is one line for all that go there together.
    expect(drawn(3500, false, true)).toEqual(drawn(IN_FULL + 1, false, true));
  });

  it("counts only those whose way or post is on the screen", () => {
    // The screen ends at 5. Of a crowd that walks from 10 on, to a post further on, nothing is seen.
    const near = (id: number) => (id < 5 ? 0 : 10);
    expect(draw({ count: 500, width: 500, at: near }).crowds).toEqual({ held: false, others: false });
    expect(draw({ count: 500, width: 500, at: near }).calls).toEqual(draw({ count: 5, width: 500, at: near }).calls);
    // The same of those that nobody has in hand.
    expect(draw({ count: 500, width: 500, army: 0, at: near }).crowds).toEqual({ held: false, others: false });
    expect(draw({ count: 500, army: 0, at: near }).crowds).toEqual({ held: false, others: true });
    expect(draw({ count: 500, at: near }).crowds).toEqual({ held: true, others: false });
  });

  it("is each way of a few though many stand away from their posts", () => {
    const ways = draw({ count: 2, walks: (id) => id < 2 });
    const posts = (count: number) => draw({ count: 2 + count, walks: (id) => id < 2 });
    for (const count of [35, 3500]) expect(posts(count).crowds.held).toBe(false);
    // The thin lines to posts are all there while they are few, and gone where they are too many.
    const thin = ({ lines }: { lines: string[] }) => lines.filter((line) => line.endsWith(" 1.5")).length;
    expect(thin(posts(35)) - thin(ways)).toBeGreaterThanOrEqual(35);
    expect(thin(posts(3500))).toBeLessThan(thin(ways));
    const broad = ({ lines }: { lines: string[] }) => lines.filter((line) => !line.endsWith(" 1.5"));
    expect(broad(posts(3500))).toEqual(broad(ways));
  });

  it("has no lines to posts, once there were too many, until few of them are left", () => {
    const lines = (count: number, posts: boolean) => draw({ count, walks: () => false, posts }).calls.stroke;
    expect([lines(35, false), lines(30, true)].every((n) => n >= 30)).toBe(true);
    expect([lines(35, true), lines(41, false)]).toEqual([0, 0]);
  });

  it("has heads that point at where a crowd goes, from the side it comes from", () => {
    for (const left of [false, true]) {
      const { filled } = draw({ count: 100, at: () => 10, left });
      expect(filled).toHaveLength(1);
      const [{ arcs, shapes }] = filled;
      const [end, back] = left ? [800, 1] : [1200, -1];
      expect(arcs).toEqual([end]);
      expect(shapes).toHaveLength(1);
      const [tip, ...wings] = shapes[0].map(([x]) => (x - end) * back); // how far back along the way
      expect(tip).toBeGreaterThan(0);
      expect(wings).toHaveLength(2);
      for (const wing of wings) expect(wing).toBeGreaterThan(tip);
    }
  });

  it("has every way of a crowd, though thousands share a few", () => {
    const ends = draw({ count: 300, at: (id) => [3, 10, 20][id % 3] }).filled.flatMap((f) => f.arcs);
    expect(ends.sort((a, b) => a - b)).toEqual([500, 1200, 2200]);
    // From one province to several others.
    const forks = draw({ count: 300, at: () => 10, way: (id) => [[11, 12], [11, 13], [9]][id % 3] }).filled.flatMap((f) => f.arcs);
    expect(forks.sort((a, b) => a - b)).toEqual([900, 1200, 1300]);
  });

  it("sees anew in each drawing which ways are on the screen", () => {
    // Around the corner of the screen, up and then to the right. Once the land is further down, the end is in sight.
    const land = [{ x: -200, y: 50 }, { x: -200, y: -100 }, { x: 50, y: -100 }];
    const seen = (downs: number[]) => draw({ count: 100, land, way: () => [1, 2], at: () => 0, width: 100, downs }).filled.flatMap((f) => f.arcs);
    expect(seen([0])).toEqual([]);
    expect(seen([150])).toEqual([50]);
    expect(seen([0, 150])).toEqual([50]);
    expect(seen([150, 0])).toEqual([]);
  });

  it("joins what is queued by how many are in hand, and by how many are not", () => {
    // All stand and go on together.
    const queues = (count: number, selected: number) => {
      const all = draw({ count, selected, queued: true, army: 0, at: () => 10 }).queues;
      const chosen = all.filter((color) => color === "#fff6c8").length;
      return [chosen, all.length - chosen];
    };
    // Five in hand among thousands have a line each, and the thousands one.
    expect(queues(3500, 5)).toEqual([5, 1]);
    // So have five others where a hundred are in hand.
    expect(queues(105, 100)).toEqual([1, 5]);
  });

  it("is the selected ones over the others of their corps, and broader", () => {
    const { lines } = draw({ count: 200, selected: 20 });
    const wide = (line: string) => Number(line.split(" ").at(-1));
    const roads = lines.filter((line) => !line.startsWith("rgba(15") && wide(line) !== 2); // without the edges and the dots
    expect(roads).toHaveLength(2);
    expect(roads[1]).toContain("#fff6c8");
    expect(wide(roads[1])).toBeGreaterThan(wide(roads[0]));
  });
});
