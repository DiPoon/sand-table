import { describe, expect, it, vi } from "vitest";
import { Renderer } from "./render";
import { byCorps, IN_FULL, isCrowd, roads } from "./ways";

describe("the ways of a crowd", () => {
  it("are of a crowd from many on, and until few are left", () => {
    let was = false;
    const seen = [IN_FULL, IN_FULL + 1, IN_FULL, 31, 30, IN_FULL].map((n) => (was = isCrowd(was, n)));
    expect(seen).toEqual([false, true, true, true, false, false]);
  });

  it("are the steps that any of them takes, each once", () => {
    const { steps, ends } = roads([
      { province: 0, path: [1, 2, 3] },
      { province: 4, path: [1, 2] },
      { province: 3, path: [2, 1] }, // against the others
      { province: 5, path: [] },
    ], 6);
    expect(steps).toEqual([[0, 1], [1, 2], [2, 3], [4, 1]]);
    expect(ends).toEqual([3, 2, 1]);
  });

  it("are no more for thousands than for one", () => {
    const path = Array.from({ length: 60 }, (_, i) => i + 1);
    const { steps, ends } = roads(Array.from({ length: 3500 }, (_, i) => ({ province: i % 60, path: path.slice(i % 60) })), 61);
    expect(steps).toHaveLength(60);
    expect(ends).toEqual([60]);
  });
});

it("a crowd is drawn corps by corps, in the same order wherever its divisions stand", () => {
  // Those that are selected come last.
  expect(byCorps([5, Infinity, 2, 5], (corps) => corps)).toEqual([[2, [2]], [5, [5, 5]], [Infinity, [Infinity]]]);
});

describe("what is drawn of the ways", () => {
  // A row of provinces, 100 apart, and a renderer without a screen that counts what it draws.
  const LONG = 30;
  const drawn = (count: number, selected: boolean, queued = false) => {
    vi.stubGlobal("Path2D", class { moveTo() {} lineTo() {} arc() {} addPath() {} });
    const calls = { stroke: 0, fill: 0 };
    const counted = (name: string | symbol) => () => void (name in calls && calls[name as keyof typeof calls]++);
    const renderer = Object.assign(Object.create(Renderer.prototype), {
      ctx: new Proxy({}, { get: (_, name) => counted(name), set: () => true }),
      geo: { sites: Array.from({ length: LONG }, (_, i) => ({ x: 100 * i, y: 50 })) },
      st: {}, width: 100 * LONG, height: 100, crowds: { held: false, others: false },
    });
    const placed = Array.from({ length: count }, (_, id) => {
      const province = id % (LONG - 2);
      const path = [province + 1, province + 2];
      const d = { id, own: true, faction: 1, army: 7, province, path, waypoints: queued ? [LONG - 1] : [], post: queued ? -1 : LONG - 1, halt: 0, retreating: false };
      return { d, x: 100 * province, y: 50, w: 0, h: 0, route: { points: path.map((p) => ({ x: 100 * p, y: 50 })) } };
    });
    const hl = { army: 7, picked: new Set(), pending: [], selected: new Set(selected ? placed.map((p) => p.d.id) : []) };
    const cam = { scale: 1, toScreen: (p: { x: number; y: number }) => p };
    renderer.drawWays({ army: () => ({ place: 1 }), attacks: () => false }, cam, hl, placed, new Set([7]));
    vi.unstubAllGlobals();
    return calls;
  };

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
});
