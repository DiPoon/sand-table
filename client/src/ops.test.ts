import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ArmyNotice, Execution, ExecutionMode, LineKind, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import {
  between,
  cancelCommand,
  eraseLine,
  eraseResult,
  fillAlongShore,
  fillGap,
  frontPick,
  lineAt,
  MAX_LINE,
  MAX_OFFENSIVE_LINES,
  Plans,
  Stroke,
  withStage,
} from "./ops";
import { type Army, type Stage, StaticInfo, Store } from "./store";

// A 4×2 grid, 100 km apart: faction 1 holds x = 0..1, faction 2 holds x = 2..3.
//   0 1 | 2 3
//   4 5 | 6 7
const W = 4;
const sites = Array.from({ length: 8 }, (_, i) => ({ x: (i % W) * 100, y: Math.floor(i / W) * 100 }));

function store(): Store {
  const edges: { a: number; b: number; distance: bigint }[] = [];
  for (let i = 0; i < 8; i++) {
    if (i % W < W - 1) edges.push({ a: i, b: i + 1, distance: 100n });
    if (i < 4) edges.push({ a: i, b: i + W, distance: 100n });
  }
  const s = new Store();
  s.static = new StaticInfo(
    create(StaticDataSchema, {
      terrains: [{ key: "plains", moveCost: 1000n, passable: true }],
      provinces: sites.map((p, i) => ({ key: `p${i}`, terrain: 0, x: p.x, y: p.y })),
      edges,
      factions: [{ key: "a" }, { key: "b" }],
    }),
  );
  s.factionId = 1;
  s.tick = 10;
  s.provinces = sites.map((_, i) => ({ controller: i % W < 2 ? 1 : 2, visible: true, inBattle: false }));
  return s;
}

const army = (lines: Partial<Army> = {}): Army => ({
  id: 1,
  name: "1st Army",
  commander: 0,
  executing: Execution.HOLD,
  mode: ExecutionMode.BALANCED,
  readyTick: 0,
  front: [],
  stages: [],
  fallback: [],
  area: null,
  notice: ArmyNotice.UNSPECIFIED,
  ...lines,
});

const lines = (a: Army) => ({ front: a.front, stages: a.stages, fallback: a.fallback });

/** Offensive-line stages through these provinces. */
const L = (...ls: number[][]): Stage[] => ls.map((provinces) => ({ kind: "line", provinces }));

/** Draws through these provinces, at their sites. */
function draw(stroke: Stroke, provinces: number[]) {
  for (const p of provinces) stroke.add(p, sites[p]);
  return stroke.finish();
}

describe("the front tool", () => {
  it("snaps to the border: a contact province is picked, across the border the nearest one, far inside nothing", () => {
    const s = store();
    expect(s.isContact(1, 1)).toBe(true);
    expect(s.isContact(1, 0)).toBe(false);
    expect(frontPick(s, sites, 1, 1, sites[1])).toBe(1);
    // Over enemy province 2, near its lower edge: the contact neighbour of 2 is 1.
    expect(frontPick(s, sites, 1, 2, { x: 200, y: 40 })).toBe(1);
    // Over 6, the contact neighbour is 5.
    expect(frontPick(s, sites, 1, 6, sites[6])).toBe(5);
    // Deep in our own land, and outside the map.
    expect(frontPick(s, sites, 1, 0, sites[0])).toBe(-1);
    expect(frontPick(s, sites, 1, -1, sites[0])).toBe(-1);
    // Far across the border: 3 has no contact neighbour of ours.
    expect(frontPick(s, sites, 1, 3, sites[3])).toBe(-1);
  });

  it("replaces the front, or adds to it when the stroke starts on it or Shift is held", () => {
    const s = store();
    const a = army({ front: [1] });
    const fresh = new Stroke("front", s, sites, 1, 1, lines(a), false);
    expect(draw(fresh, [5, 0])?.lines.front).toEqual([5]);
    const onFront = new Stroke("front", s, sites, 1, 1, lines(army({ front: [5] })), false);
    expect(draw(onFront, [5, 1])?.lines.front).toEqual([1, 5]);
    const shifted = new Stroke("front", s, sites, 1, 1, lines(army({ front: [1] })), true);
    const done = draw(shifted, [5]);
    expect(done?.lines.front).toEqual([1, 5]);
    expect(done?.cmd).toEqual({ case: "setFrontLine", value: { armyId: 1, provinces: [1, 5] } });
    // A stroke that picks nothing sends nothing.
    expect(draw(new Stroke("front", s, sites, 1, 1, lines(a), false), [0, 4])).toBeNull();
  });
});

describe("the offensive tool", () => {
  it("takes ground in the order drawn, ours too, and replaces the last line stage", () => {
    const s = store();
    const a = army({ front: [1, 5], stages: L([2], [3]) });
    const done = draw(new Stroke("offensive", s, sites, 1, 1, lines(a), false), [1, 2, 6, 5]);
    expect(done?.lines.stages).toEqual(L([2], [1, 2, 6, 5]));
    expect(done?.cmd).toEqual({
      case: "setOffensiveLines",
      value: {
        armyId: 1,
        lines: [
          { provinces: [2], kind: LineKind.LINE },
          { provinces: [1, 2, 6, 5], kind: LineKind.LINE },
        ],
      },
    });
  });

  it("takes a province again unless it is the one just taken: back the same way is the narrowest road", () => {
    const s = store();
    const stroke = new Stroke("offensive", s, sites, 1, 1, lines(army({ front: [1] })), false);
    for (const p of [1, 2, 2, 3, 3, 2, 1]) stroke.add(p, sites[p]);
    expect(stroke.provinces).toEqual([1, 2, 3, 2, 1]);
  });

  it("fills a gap with the fewest provinces between", () => {
    const s = store();
    const stroke = new Stroke("offensive", s, sites, 1, 1, lines(army({ front: [1] })), false);
    for (const p of [1, 3]) stroke.add(p, sites[p]);
    expect(stroke.provinces).toEqual([1, 2, 3]);
  });

  it("chains a new stage with Shift or the chain switch", () => {
    const s = store();
    const a = army({ front: [1, 5], stages: L([2]) });
    expect(draw(new Stroke("offensive", s, sites, 1, 1, lines(a), true), [3, 7])?.lines.stages).toEqual(L([2], [3, 7]));
    const none = army({ front: [1] });
    expect(draw(new Stroke("offensive", s, sites, 1, 1, lines(none), false), [2])?.lines.stages).toEqual(L([2]));
  });

  it("goes after a pocket instead of replacing it", () => {
    const s = store();
    const a = army({ front: [1, 5], stages: [{ kind: "pocket", provinces: [3] }] });
    expect(draw(new Stroke("offensive", s, sites, 1, 1, lines(a), false), [2])?.lines.stages).toEqual([
      { kind: "pocket", provinces: [3] },
      { kind: "line", provinces: [2] },
    ]);
  });

  it("sends nothing past eight stages, or past 256 provinces", () => {
    const s = store();
    const full = army({ front: [1], stages: L(...Array.from({ length: MAX_OFFENSIVE_LINES }, () => [2])) });
    const chained = new Stroke("offensive", s, sites, 1, 1, lines(full), true);
    expect(draw(chained, [3])).toBeNull();
    expect(chained.stagesFull).toBe(true);
    // Without chaining it takes the last stage's place.
    expect(draw(new Stroke("offensive", s, sites, 1, 1, lines(full), false), [3])?.lines.stages?.length).toBe(MAX_OFFENSIVE_LINES);
    const long = new Stroke("offensive", s, sites, 1, 1, lines(army({ front: [1] })), false);
    for (let k = 0; k <= MAX_LINE; k++) long.add(k % 2 === 0 ? 1 : 2, sites[1]);
    expect(long.provinces.length).toBe(MAX_LINE);
    expect(draw(long, [])).toBeNull();
    expect(long.tooLong).toBe(true);
  });
});

/**
 * A 5×3 grid whose border is the edge of the map (coast). The middle row's
 * inner provinces touch the coast, so they are bridges.
 *   0 1 2 3 4
 *   5 6 7 8 9
 *   10 ...  14
 */
function shore(): StaticInfo {
  const w = 5;
  const n = 15;
  const edges: { a: number; b: number; distance: bigint }[] = [];
  for (let i = 0; i < n; i++) {
    if (i % w < w - 1) edges.push({ a: i, b: i + 1, distance: 100n });
    if (i + w < n) edges.push({ a: i, b: i + w, distance: 100n });
  }
  const coast = (i: number) => i % w === 0 || i % w === w - 1 || i < w || i >= n - w;
  return new StaticInfo(
    create(StaticDataSchema, {
      terrains: [{ key: "plains", moveCost: 1000n, passable: true }],
      provinces: Array.from({ length: n }, (_, i) => ({ key: `p${i}`, terrain: 0, x: (i % w) * 100, y: Math.floor(i / w) * 100, coast: coast(i) })),
      edges,
      factions: [{ key: "a" }, { key: "b" }],
    }),
  );
}

describe("a stroke that leaves the map", () => {
  it("comes back along the shore, coast before bridges, the smaller IDs first", () => {
    const st = shore();
    // From the left edge to the right edge of the middle row: across the bridges is shorter, but
    // the shore (the top row, by the smaller IDs) costs less.
    expect(fillAlongShore(st, 5, 9)).toEqual([0, 1, 2, 3, 4]);
    expect(fillGap(st, 5, 9)).toEqual([6, 7, 8]);
  });

  it("is filled along the shore when the pointer went off the map in between", () => {
    const s = store();
    s.static = shore();
    s.provinces = Array.from({ length: 15 }, (_, i) => ({ controller: i % 5 < 2 ? 1 : 2, visible: true, inBattle: false }));
    const stroke = new Stroke("offensive", s, sites, 1, 1, lines(army({ front: [1] })), false);
    stroke.add(5, sites[0]);
    stroke.add(-1, sites[0]); // off the map
    stroke.add(9, sites[0]);
    expect(stroke.provinces).toEqual([5, 0, 1, 2, 3, 4, 9]);
    // Without leaving the map, the fewest provinces.
    const inside = new Stroke("offensive", s, sites, 1, 1, lines(army({ front: [1] })), false);
    inside.add(5, sites[0]);
    inside.add(9, sites[0]);
    expect(inside.provinces).toEqual([5, 6, 7, 8, 9]);
  });
});

describe("stages", () => {
  it("a pocket always goes after; a ninth stage is refused", () => {
    const pocket = { kind: "pocket" as const, provinces: [3] };
    expect(withStage(L([2]), pocket, false)).toEqual([...L([2]), pocket]);
    expect(withStage(L(...Array.from({ length: MAX_OFFENSIVE_LINES }, () => [2])), pocket, false)).toBeNull();
  });

  it("cancel all is one command for the army", () => {
    expect(cancelCommand(3)).toEqual({ case: "cancelOrders", value: { armyId: 3 } });
  });

  it("the eraser's click takes a pocket off too", () => {
    const a = army({ front: [1, 5], stages: [{ kind: "line", provinces: [2] }, { kind: "pocket", provinces: [7] }] });
    const hit = lineAt(sites[7], lines(a), (p) => sites[p], 12);
    expect(hit).toEqual({ kind: "offensive", index: 1 });
    expect(eraseLine(1, lines(a), hit)?.lines.stages).toEqual(L([2]));
  });
});

describe("the fallback and erase tools", () => {
  it("draws a fallback line on our own ground", () => {
    const s = store();
    const done = draw(new Stroke("fallback", s, sites, 1, 1, lines(army()), false), [0, 4, 5, 6]);
    expect(done?.lines.fallback).toEqual([0, 4, 5]);
  });

  it("erases the front under the stroke, and a line under a click", () => {
    const s = store();
    const a = army({ front: [1, 5], stages: L([2], [3, 7]), fallback: [0, 4] });
    expect(draw(new Stroke("erase", s, sites, 1, 1, lines(a), false), [5])?.lines.front).toEqual([1]);
    expect(draw(new Stroke("erase", s, sites, 1, 1, lines(a), false), [0])).toBeNull();
    // Across the border the eraser does not snap to the front: over province 2 (just in front of
    // front cell 1) it takes nothing off the front.
    expect(draw(new Stroke("erase", s, sites, 1, 1, lines(a), false), [2, 6])).toBeNull();
    const toScreen = (p: number) => sites[p];
    const second = lineAt({ x: 305, y: 50 }, lines(a), toScreen, 12);
    expect(second).toEqual({ kind: "offensive", index: 1 });
    expect(eraseLine(1, lines(a), second)?.lines.stages).toEqual(L([2]));
    const back = lineAt({ x: 4, y: 60 }, lines(a), toScreen, 12);
    expect(eraseLine(1, lines(a), back)?.lines.fallback).toEqual([]);
    expect(lineAt({ x: 150, y: 150 }, lines(a), toScreen, 12)).toBeNull();
  });
});

describe("the eraser's click and drag", () => {
  const toScreen = (p: number) => sites[p];
  /** An eraser stroke through these provinces (at their sites), ending at the last one, having moved this far. */
  function erase(a: Army, provinces: number[], moved: number) {
    const s = store();
    const stroke = new Stroke("erase", s, sites, 1, 1, lines(a), false);
    for (const p of provinces) stroke.add(p, sites[p]);
    const end = sites[provinces[provinces.length - 1]];
    return eraseResult(stroke, lines(a), lineAt(end, lines(a), toScreen, 12), moved);
  }

  it("a click on the first offensive line, just in front of the front, removes that line and keeps the front", () => {
    const a = army({ front: [1, 5], stages: L([2, 6]) });
    expect(erase(a, [2], 0)?.lines).toEqual({ stages: [] });
  });

  it("a click on a fallback line over front cells removes the line, not the cell", () => {
    const a = army({ front: [1, 5], fallback: [1, 5] });
    expect(erase(a, [1], 0)?.lines).toEqual({ fallback: [] });
    // Also when the tap slid a little.
    expect(erase(a, [1], 15)?.lines).toEqual({ fallback: [] });
  });

  it("a click where there is no line takes the front cell under it", () => {
    const a = army({ front: [1, 5] });
    expect(erase(a, [5], 0)?.lines).toEqual({ front: [1] });
  });

  it("a tap that jitters more than a click still removes the line under it", () => {
    const a = army({ front: [1, 5], stages: L([2], [3, 7]) });
    expect(erase(a, [2], 6)?.lines).toEqual({ stages: L([3, 7]) });
    expect(erase(a, [3], 12)?.lines).toEqual({ stages: L([2]) });
    // Even on the first line, right in front of the front: the front stays whole.
    expect(erase(a, [2], 12)?.lines).toEqual({ stages: L([3, 7]) });
  });

  it("a drag along the front takes the cells it passed over, and nothing from across the border", () => {
    const a = army({ front: [1, 5], stages: L([2, 6]) });
    expect(erase(a, [1, 5], 100)?.lines).toEqual({ front: [] });
    // Across the border (over the offensive line) it takes no front cell, and a long drag that
    // missed the front erases nothing, not the line it happened to end on.
    expect(erase(a, [2, 6], 100)).toBeNull();
    expect(erase(a, [2, 6], 20)?.lines).toEqual({ stages: [] });
  });
});

describe("a fast pointer", () => {
  it("is followed through every point between two events", () => {
    const pts = between({ x: 0, y: 0 }, { x: 100, y: 0 }, 25);
    expect(pts.map((p) => p.x)).toEqual([25, 50, 75, 100]);
  });
});

describe("a front too long for a command", () => {
  it("is not cut down: nothing is sent", () => {
    const s = store();
    const big = Array.from({ length: MAX_LINE + 1 }, (_, i) => 100 + i);
    const stroke = new Stroke("front", s, sites, 1, 1, lines(army({ front: big })), true);
    expect(draw(stroke, [1])).toBeNull();
    expect(stroke.tooLong).toBe(true);
  });
});

describe("plans", () => {
  it("lay what was sent over the view until its tick has passed, and forget refusals", () => {
    const plans = new Plans();
    const a = army({ front: [1] });
    plans.sent(7, 1, { lines: { front: [1, 5] } });
    plans.sent(8, 1, { orders: { executing: Execution.OFFENSIVE } });
    expect(plans.lines(a).front).toEqual([1, 5]);
    expect(plans.orders(a).executing).toBe(Execution.OFFENSIVE);
    expect(plans.waiting(1)).toBe(true);
    plans.accepted(7, 12);
    plans.reached(11);
    expect(plans.lines(a).front).toEqual([1, 5]);
    plans.reached(12);
    expect(plans.lines(a).front).toEqual([1]);
    expect(plans.rejected(8)).toEqual({ army: 1, lines: undefined });
    expect(plans.rejected(8)).toBeNull();
    expect(plans.orders(a).executing).toBe(Execution.HOLD);
    expect(plans.waiting(1)).toBe(false);
  });

  it("build a second stroke on the first one, not on the view", () => {
    const s = store();
    const plans = new Plans();
    const a = army({ front: [1, 5], stages: L([2]) });
    const first = draw(new Stroke("offensive", s, sites, 1, 1, plans.lines(a), true), [3]);
    plans.sent(1, 1, { lines: first!.lines });
    const second = draw(new Stroke("offensive", s, sites, 1, 1, plans.lines(a), true), [7]);
    expect(second?.lines.stages).toEqual(L([2], [3], [7]));
  });
});
