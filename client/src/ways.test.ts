import { describe, expect, it, vi } from "vitest";
import { Renderer } from "./render";
import { byCorps, crosses, IN_FULL, isCrowd, roads } from "./ways";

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

it("a crowd is drawn corps by corps, in the same order wherever its divisions stand", () => {
  // Those that are selected come last.
  expect(byCorps([5, Infinity, 2, 5], (corps) => corps)).toEqual([[2, [2]], [5, [5, 5]], [Infinity, [Infinity]]]);
});

describe("what is drawn of the ways", () => {
  // A row of provinces, 100 apart, and a renderer without a screen that counts what it draws.
  const LONG = 30;
  interface Scene { count: number; selected?: number; queued?: boolean; width?: number; army?: number; at?: (id: number) => number }
  const draw = ({ count, selected = 0, queued = false, width = 100 * LONG, army = 7, at = (id) => id % (LONG - 2) }: Scene) => {
    vi.stubGlobal("Path2D", class { moveTo() {} lineTo() {} arc() {} addPath() {} closePath() {} });
    const calls = { stroke: 0, fill: 0 };
    const lines: string[] = []; // the colour and width of each stroke
    const pen: Record<string | symbol, unknown> = {};
    const counted = (name: string | symbol) => () => {
      if (name in calls) calls[name as keyof typeof calls]++;
      if (name === "stroke") lines.push(`${String(pen.strokeStyle)} ${String(pen.lineWidth)}`);
    };
    const renderer = Object.assign(Object.create(Renderer.prototype), {
      ctx: new Proxy({}, { get: (_, name) => counted(name), set: (_, name, value) => ((pen[name] = value), true) }),
      geo: { sites: Array.from({ length: LONG }, (_, i) => ({ x: 100 * i, y: 50 })) },
      st: {}, width, height: 100, crowds: { held: false, others: false },
    });
    const placed = Array.from({ length: count }, (_, id) => {
      const province = at(id);
      const path = [province + 1, province + 2];
      const d = { id, own: true, faction: 1, army: 7, province, path, waypoints: queued ? [LONG - 1] : [], post: queued ? -1 : LONG - 1, halt: 0, retreating: false };
      return { d, x: 100 * province, y: 50, w: 0, h: 0, route: { points: path.map((p) => ({ x: 100 * p, y: 50 })) } };
    });
    const hl = { army, picked: new Set(), pending: [], selected: new Set(placed.slice(0, selected).map((p) => p.d.id)) };
    const cam = { scale: 1, toScreen: (p: { x: number; y: number }) => p };
    renderer.drawWays({ army: () => ({ place: 1 }), attacks: () => false }, cam, hl, placed, new Set([7]));
    vi.unstubAllGlobals();
    return { calls, lines, crowds: (renderer as unknown as { crowds: object }).crowds };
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

  it("is the selected ones over the others of their corps, and broader", () => {
    const { lines } = draw({ count: 200, selected: 20 });
    const wide = (line: string) => Number(line.split(" ").at(-1));
    const roads = lines.filter((line) => !line.startsWith("rgba(15") && wide(line) !== 2); // without the edges and the dots
    expect(roads).toHaveLength(2);
    expect(roads[1]).toContain("#fff6c8");
    expect(wide(roads[1])).toBeGreaterThan(wide(roads[0]));
  });
});
