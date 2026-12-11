import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ArmyWait, Execution, ExecutionMode, LineKind, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { between, eraseLine, eraseResult, frontPick, lineAt, MAX_LINE, Plans, Stroke, withoutReached } from "./ops";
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
  waiting: ArmyWait.UNSPECIFIED,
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
  it("takes enemy ground in the order drawn and replaces the last stage", () => {
    const s = store();
    const a = army({ front: [1, 5], stages: L([2], [3]) });
    const done = draw(new Stroke("offensive", s, sites, 1, 1, lines(a), false), [1, 6, 2, 6]);
    expect(done?.lines.stages).toEqual(L([2], [6, 2]));
    expect(done?.cmd).toEqual({
      case: "setOffensiveLines",
      value: {
        armyId: 1,
        lines: [
          { provinces: [2], kind: LineKind.LINE },
          { provinces: [6, 2], kind: LineKind.LINE },
        ],
      },
    });
  });

  it("chains a new stage with Shift or the chain switch", () => {
    const s = store();
    const a = army({ front: [1, 5], stages: L([2]) });
    expect(draw(new Stroke("offensive", s, sites, 1, 1, lines(a), true), [3, 7])?.lines.stages).toEqual(L([2], [3, 7]));
    const none = army({ front: [1] });
    expect(draw(new Stroke("offensive", s, sites, 1, 1, lines(none), false), [2])?.lines.stages).toEqual(L([2]));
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

describe("finished offensive lines", () => {
  it("are not sent again: leading lines held whole are left out of what a new line is built on", () => {
    const s = store();
    // Province 2 was taken: the first line is done, though the view still lists it.
    s.provinces[2] = { controller: 1, visible: true, inBattle: false };
    const a = army({ front: [2, 5], stages: L([2], [3], [7]) });
    const base = withoutReached(lines(a), s, 1);
    expect(base.stages).toEqual(L([3], [7]));
    // Chaining a stage, erasing a line: neither brings the finished one back.
    const chained = draw(new Stroke("offensive", s, sites, 1, 1, base, true), [6]);
    expect(chained?.lines.stages).toEqual(L([3], [7], [6]));
    expect(eraseLine(1, base, { kind: "offensive", index: 1 })?.lines.stages).toEqual(L([3]));
    // Only lines at the front: one held whole further back stays (the server keeps it too).
    const later = army({ stages: L([3], [2]) });
    expect(withoutReached(lines(later), s, 1).stages).toEqual(L([3], [2]));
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
    expect(plans.rejected(8)).toBe(true);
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
