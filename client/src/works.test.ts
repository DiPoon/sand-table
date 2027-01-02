import { readFileSync } from "node:fs";
import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { CommandSchema, Facility, MatchPhase, StaticDataSchema, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, ProductionKind as Line, ProductionPlanSchema, ProductionProgress, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { type Division, LINES, type OwnProvince, type Rail, Store, StaticInfo, type Work } from "./store";
import { S } from "./strings";
import { heldWhileGathering, jobStatus, lineStatus } from "./ui/works";
import { edgesOf, MAX_WORKS, moved, repairedFrom, standard, switched, type WorksCommand } from "./works";

// Ours are 0–5. 3 is water, 6 is the enemy's.
//   0 - 1 - 2 - 6
//   |       |
//   4 ~ 3 ~ 5      (4 - 3 - 5 over water)
const edges = [[0, 1], [1, 2], [2, 6], [0, 4], [4, 3], [3, 5], [2, 5]].map(([a, b]) => ({ a, b }));
const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }, { passable: false }],
  provinces: Array.from({ length: 7 }, (_, i) => ({ name: `P${i}`, terrain: i === 3 ? 1 : 0 })),
  edges,
  unitTypes: [{ key: "infantry", maxStrength: 100, raiseCost: 13_000_000n, raisePace: 100_000n }],
  economy: {
    factoryOutput: [2000n, 4000n, 6000n], factoryCost: [100_000n, 200_000n, 400_000n], factoryPace: 20_000n,
    hubStorage: [1n, 1n], hubCost: [500_000n, 500_000n], hubPace: 25_000n,
    railCapacity: [1n, 1n, 1n], railCost: [30_000n, 30_000n, 60_000n], railPace: 15_000n, demolishTicks: 24n,
  },
}));

const own = (more: Partial<OwnProvince> = {}): OwnProvince =>
  ({ stock: 0, factoryWork: 0, hubWork: 0, ...more });

function makeStore(rails: Rail[] = [], works: Partial<Work>[] = []) {
  const store = new Store();
  store.static = st;
  store.factionId = 1;
  store.provinces = Array.from({ length: 7 }, (_, i) => ({
    controller: i === 6 ? 2 : 1, visible: true, inBattle: false, factory: i === 1 ? 2 : 0, hub: i === 0 ? 1 : 0, own: i === 6 ? undefined : own(),
  }));
  store.rails = rails;
  store.works = works.map((w, i) => ({
    id: i + 1, kind: WorkKind.FACTORY, province: 0, other: 0, level: 1, unitType: 0, army: 0, progress: 0, paused: false, received: 0, lack: 0, ...w,
  }));
  return store;
}

const work = (id: number, kind: WorkKind, province: number): Work =>
  ({ id, kind, province, other: 0, level: 1, unitType: 0, army: 0, progress: 0, paused: false, received: 0, lack: 0 });
const rail = (a: number, b: number, level: number, work = 0): Rail => ({ a, b, level, flow: 0, work });
const on = (a: number, b: number, level: number): Partial<Work> => ({ kind: WorkKind.RAIL, province: a, other: b, level });

describe("what one more level takes", () => {
  it("counts the orders outstanding, so that clicking twice asks for two levels", () => {
    const { building } = makeStore();
    const click = () => {
      const { cmds, cost } = building.extend(WorkKind.FACTORY, [0]);
      for (const cmd of cmds) building.sent(Math.random(), cmd);
      return [cmds.map((c) => c.case === "build" && c.value.level), cost];
    };
    expect([click(), click(), click(), click()]).toEqual([[[1], 100], [[2], 200], [[3], 400], [[], 0]]);
    expect(building.current()).toHaveLength(1);
  });

  it("raises painted provinces each by one level, and skips water, the enemy's and what is as high as it goes", () => {
    const store = makeStore([], [{ province: 2, level: 3 }]);
    const { cmds, cost, sites } = store.building.extend(WorkKind.FACTORY, [0, 1, 2, 3, 6, 0, 4, -1]);
    const build = (level: number, ...provinces: number[]) => ({ case: "build", value: { facility: Facility.FACTORY, provinces, level } });
    expect(cmds).toEqual([build(1, 0, 4), build(3, 1)]);
    expect([cost, sites]).toEqual([100 + 100 + 400, 3]);
  });

  it("orders what there is room for, from the start of the stroke, and tells how many go without", () => {
    const store = makeStore();
    const { building } = store;
    const other = (n: number) => Array.from({ length: n }, (_, i) => work(i + 10, WorkKind.RAISE, 0));
    const asked = () => {
      const { cmds, sites, left } = building.extend(WorkKind.FACTORY, [0, 1, 4]);
      return [cmds.flatMap((c) => (c.case === "build" ? c.value.provinces : [])), sites, left];
    };
    store.works = other(MAX_WORKS - 2);
    expect(asked()).toEqual([[0, 1], 2, 1]);
    expect(building.railway([4, 0, 1])).toMatchObject({ left: 0 });
    // One that has its work already needs no more room, nor one that is torn down.
    store.works = [...other(MAX_WORKS - 1), work(1, WorkKind.FACTORY, 4)];
    expect(asked()).toEqual([[4], 1, 2]);
    store.works = [...other(MAX_WORKS - 1), work(1, WorkKind.DEMOLISH_FACTORY, 4)];
    expect(asked()[2]).toBe(2);
    // A railway ends where the room does, and keeps its start.
    store.works = other(MAX_WORKS - 1);
    expect(building.railway([0, 1, 2, 5])).toMatchObject({ edges: 1, left: 2, cmds: [{ value: { route: [0, 1] } }] });
  });
});

describe("tearing down", () => {
  const raze = (store: Store, kind: WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL, a: number, b = 0) => store.building.raze(kind, a, b);

  it("takes what is there and in the player's hands, and says how long all of it takes", () => {
    const store = makeStore([rail(0, 1, 2), rail(2, 6, 1)]);
    expect(raze(store, WorkKind.FACTORY, 1)).toEqual({ cmd: { case: "demolish", value: { facility: Facility.FACTORY, provinces: [1] } }, level: 2, ticks: 48 });
    expect(raze(store, WorkKind.HUB, 0)).toMatchObject({ level: 1, ticks: 24 });
    expect(raze(store, WorkKind.RAIL, 1, 0)).toEqual({ cmd: { case: "demolishRail", value: { route: [1, 0] } }, level: 2, ticks: 48 });
    expect(raze(store, WorkKind.FACTORY, 0)).toBeNull(); // none there
    expect(raze(store, WorkKind.RAIL, 2, 6)).toBeNull(); // the other end is the enemy's
  });

  it("takes the place of building there, and building that of tearing down", () => {
    const store = makeStore([rail(0, 1, 2)], [{ province: 1, level: 3 }, { ...on(0, 1, 3) }]);
    const { building } = store;
    const kinds = () => building.current().map((w) => [w.kind, w.level]);
    building.sent(1, raze(store, WorkKind.FACTORY, 1)!.cmd);
    building.sent(2, raze(store, WorkKind.RAIL, 1, 0)!.cmd);
    expect(kinds()).toEqual([[WorkKind.DEMOLISH_FACTORY, 0], [WorkKind.DEMOLISH_RAIL, 0]]);
    expect(raze(store, WorkKind.FACTORY, 1)).toBeNull(); // under way
    // Building up to what is there only ends it.
    building.sent(3, { case: "build", value: { facility: Facility.FACTORY, provinces: [1], level: 2 } });
    building.sent(4, { case: "buildRail", value: { route: [0, 1], level: 3 } });
    expect(kinds()).toEqual([[WorkKind.RAIL, 3]]);
  });

  it("shows how far the level that goes now is, and how long all of it takes", () => {
    const store = makeStore([], [{ kind: WorkKind.DEMOLISH_FACTORY, province: 1, level: 0, progress: 6 }]);
    const [job] = store.building.jobs(store.works);
    expect(job).toMatchObject({ done: 6, total: 24, received: 0 });
    expect(jobStatus(store, job)).toEqual({ text: S.work.demolishing(2, 42), urgent: false });
  });
});

describe("a work that is held", () => {
  it("says so when it is for what is gathered there, and whether it goes on by itself", () => {
    const store = makeStore([], [
      { kind: WorkKind.RAISE, province: 1, paused: true }, { kind: WorkKind.RAISE, province: 1, paused: true },
      { kind: WorkKind.RAISE, province: 2, paused: true }, { kind: WorkKind.RAISE, province: 1, paused: true },
    ]);
    store.production = { ...store.production, held: new Set([1, 2, 3]), works: new Map([[2, Line.RAISE]]) };
    const said = () => store.works.map((w) => jobStatus(store, store.building.jobs([w])[0]).text);
    expect(said()).toEqual([S.work.held, S.work.held, S.work.held, S.work.paused]);
    store.supply = { ...store.supply, rally: [1] };
    expect(said()).toEqual([S.work.heldToGather, S.work.heldWhileGathering, S.work.held, S.work.paused]);
    const gathers = () => store.works.map((w) => heldWhileGathering(store, store.building.jobs([w])[0]));
    expect(gathers()).toEqual([false, true, false, false]);
    store.supply = { ...store.supply, rally: [0] }; // the other end of none of these
    expect(said()).toEqual([S.work.held, S.work.held, S.work.held, S.work.paused]);
    // A railway takes from the end that holds more.
    store.works = [{ ...work(1, WorkKind.RAIL, 0), other: 1, paused: true }];
    store.supply = { ...store.supply, rally: [1] };
    expect(said()).toEqual([S.work.held]);
    store.provinces[1] = { ...store.provinces[1], own: own({ stock: 9 }) };
    expect(said()).toEqual([S.work.heldToGather]);
    // It waits for the stock where that line is above its own.
    const [stock, rest] = [store.production.list.lines.filter((l) => l.kind === Line.STOCK), store.production.list.lines.filter((l) => l.kind !== Line.STOCK)];
    store.production = { ...store.production, list: { ...store.production.list, lines: [...stock.map((l) => ({ ...l, on: true })), ...rest.map((l) => ({ ...l, on: true }))] } };
    expect(said()).toEqual([S.work.heldForStock]);
    // But what the list raises or builds does not go on once the stock is met, for as long as products are gathered there.
    const railway = store.works;
    store.works = [{ ...work(2, WorkKind.RAISE, 1), paused: true }, { ...work(3, WorkKind.FACTORY, 1), paused: true }];
    store.production.works = new Map([[2, Line.RAISE], [3, Line.FACTORIES]]);
    expect(said()).toEqual([S.work.heldWhileGathering, S.work.heldWhileGathering]);
    // A railway of the list goes on with what comes from elsewhere.
    store.works = railway;
    store.production.works = new Map([[1, Line.RAILS]]);
    expect(said()).toEqual([S.work.heldForStock]);
    const met = { kind: Line.STOCK, progress: ProductionProgress.MET } as (typeof store.production.standings)[number];
    store.production = { ...store.production, standings: [met] };
    expect(said()).toEqual([S.work.heldForGood]);
    store.production.works = new Map();
    expect(said()).toEqual([S.work.heldToGather]);
  });
});

describe("what was spent before", () => {
  it("counts toward the next level, unless a higher one is asked for", () => {
    const store = makeStore([rail(0, 1, 1, 25), rail(1, 2, 0, 10)]);
    const { building } = store;
    store.provinces[0].own = own({ factoryWork: 90, hubWork: 40 });
    expect(building.extend(WorkKind.FACTORY, [0, 2]).cost).toBe(10 + 100);
    expect(building.extend(WorkKind.HUB, [0]).cost).toBe(460);
    expect(building.railway([0, 1, 2])).toMatchObject({ level: 1, cost: 20 });
    expect(building.railway([0, 1])).toMatchObject({ level: 2, cost: 5 });
    building.sent(1, building.extend(WorkKind.FACTORY, [0]).cmds[0]);
    expect(building.extend(WorkKind.FACTORY, [0]).cost).toBe(200);
  });

  it("shows as half-built where no work goes on", () => {
    const store = makeStore([rail(0, 1, 1, 25), rail(1, 2, 1)], [{ province: 2 }, { ...on(1, 2, 2), paused: true }]);
    store.provinces[0].own = own({ hubWork: 40 });
    store.provinces[2].own = own({ factoryWork: 5 });
    const { building } = store;
    const left = building.leftovers();
    expect(left.map((w) => [w.kind, w.province, w.other, w.level])).toEqual([[WorkKind.HUB, 0, 0, 2], [WorkKind.RAIL, 0, 1, 2]]);
    // It is not one job with the paused work next to it.
    expect(building.jobs([...building.current(), ...left]).map((j) => j.done)).toEqual([5, 0, 40, 25]);
    building.sent(1, building.railway([0, 1])!.cmds[0]);
    expect(building.leftovers()).toHaveLength(1);
  });

  it("says that the list does not go on with a factory where products are gathered", () => {
    const store = makeStore();
    store.provinces[0].own = own({ factoryWork: 90, hubWork: 40 });
    const said = () => store.building.leftovers().map((w) => [w.kind, jobStatus(store, store.building.jobs([w])[0]).text]);
    const on = (on: boolean) => {
      const lines = store.production.list.lines.map((l) => (l.kind === Line.FACTORIES ? { ...l, on } : l));
      store.production = { ...store.production, list: { ...store.production.list, lines } };
    };
    on(true);
    expect(said()).toEqual([[WorkKind.FACTORY, S.work.leftOff], [WorkKind.HUB, S.work.leftOff]]);
    store.supply = { ...store.supply, rally: [0] };
    expect(said()).toEqual([[WorkKind.FACTORY, S.work.leftWhileGathering], [WorkKind.HUB, S.work.leftOff]]);
    on(false); // nothing waits for the gathering to end
    expect(said()).toEqual([[WorkKind.FACTORY, S.work.leftOff], [WorkKind.HUB, S.work.leftOff]]);
  });
});

describe("railways", () => {
  it("finds the shortest way over own land between the clicked ends, and follows a drawn one", () => {
    const { building } = makeStore();
    expect(building.route([4, 2])).toEqual([4, 0, 1, 2]);
    expect(building.route([0, 1, 2, 5])).toEqual([0, 1, 2, 5]);
    expect(building.route([4, 5, 2])).toEqual([4, 0, 1, 2]); // there and back
    expect(building.route([0, 1, 2, 1, 0, 4])).toEqual([0, 4]);
    expect(building.route([0, 6])).toBeNull();
    expect(building.route([3])).toBeNull();
    expect(edgesOf([4, 0, 1, 0])).toEqual([[0, 4], [0, 1]]);
  });

  it("brings the narrowest part up first, counting what is ordered", () => {
    const store = makeStore([rail(0, 1, 2), rail(1, 2, 1)], [on(2, 5, 1)]);
    const { building } = store;
    expect(building.railway([0, 1, 2, 5])).toMatchObject({ level: 2, edges: 2, cost: 60 });
    expect(building.railway([4, 0, 1])).toMatchObject({ level: 1, edges: 1, cost: 30 });
    expect(building.railway([0])).toBeNull();
    store.rails = [rail(0, 1, 3)];
    expect(building.railway([0, 1])).toBeNull(); // as high as it goes
  });

  it("orders only the stretches below the new level, so that a higher goal stays", () => {
    const lay = (route: number[], level: number): WorksCommand => ({ case: "buildRail", value: { route, level } });
    const after = (store: Store, route: number[]) => {
      const { building } = store;
      building.railway(route)!.cmds.forEach((cmd, i) => building.sent(i + 1, cmd));
      return building.current().map((w) => [w.province, w.other, w.level]);
    };
    // 0-1 was ordered up to 3, and the line is drawn on to 2.
    let store = makeStore([], [on(0, 1, 3)]);
    expect(store.building.railway([0, 1, 2])).toMatchObject({ cmds: [lay([1, 2], 1)], level: 1, edges: 1, cost: 30 });
    expect(after(store, [0, 1, 2])).toEqual([[0, 1, 3], [1, 2, 1]]);
    // In the middle of the line it leaves two pieces, also drawn the other way.
    store = makeStore([], [on(1, 2, 3)]);
    expect(store.building.railway([4, 0, 1, 2, 5])).toMatchObject({ cmds: [lay([4, 0, 1], 1), lay([2, 5], 1)], edges: 3, cost: 90 });
    expect(after(store, [5, 2, 1, 0, 4])).toEqual([[1, 2, 3], [2, 5, 1], [0, 1, 1], [0, 4, 1]]);
  });

  it("shows alike stretches that touch as one job with the sum of their progress", () => {
    const store = makeStore([rail(0, 1, 1, 10)], [
      { ...on(0, 1, 2), received: 15 }, on(2, 5, 1), on(1, 2, 2), { ...on(0, 4, 2), paused: true }, { kind: WorkKind.HUB, province: 0, level: 2 },
    ]);
    const jobs = store.building.jobs(store.works);
    expect(jobs.map((j) => j.works.map((w) => w.id))).toEqual([[1, 3], [2], [4], [5]]);
    expect(jobs[0]).toMatchObject({ done: 10, total: 30 + 60, received: 15, pace: 30 });
  });
});

/** What the staff says of the list: the works it ordered, by line, and the lines that are on. */
function planned(store: Store, works: [id: number, line: Line][], lines: readonly Line[] = LINES) {
  store.planned(create(StaffPlanSchema, {
    production: create(ProductionPlanSchema, {
      list: { lines: lines.map((kind) => ({ kind, on: true })), stock: 500, raiseType: 0, perCorps: 0, works: 12 },
      standings: lines.map(() => ({})),
      works: works.map(([id, line]) => ({ id, line })),
    }),
  }));
}

describe("the production list", () => {
  const ids = (store: Store) => new Map(store.building.rows().map((r) => [r.line, r.jobs.flatMap((j) => j.works.map((w) => w.id))]));

  it("shows the lines in their order, switched off without a plan, with the player's own works in one", () => {
    const store = makeStore([], [{}, { kind: WorkKind.RAISE }, on(0, 1, 1)]);
    expect(store.building.rows().map((r) => r.line)).toEqual(LINES);
    expect(store.building.list().lines.filter((l) => l.on).map((l) => l.kind)).toEqual([Line.FIGHTING, Line.RESTING, Line.MANUAL]);
    expect(ids(store).get(Line.MANUAL)).toEqual([1, 2, 3]);
    expect(store.building.isStandard()).toBe(true);
  });

  it("puts what it ordered at its line", () => {
    const store = makeStore([], [{}, { kind: WorkKind.RAISE }, on(0, 1, 1)]);
    planned(store, [[2, Line.FRONT], [3, Line.RAILS]]);
    expect([Line.MANUAL, Line.FRONT, Line.RAILS].map((l) => ids(store).get(l))).toEqual([[1], [2], [3]]);
    expect(store.building.isStandard()).toBe(true);
    expect(store.building.byList(store.works[0])).toBe(false);
  });

  it("shows a change at once, and takes it back when it is refused", () => {
    const store = makeStore();
    const { building } = store;
    const list = moved(switched(building.list(), Line.STOCK, true), Line.STOCK, Line.FIGHTING);
    building.listSent(7, list);
    expect(building.rows()[0].line).toBe(Line.STOCK);
    expect(building.isStandard()).toBe(false);
    expect(standard(list).lines.map((l) => l.kind)).toEqual(LINES);
    expect(standard(list).lines.find((l) => l.kind === Line.STOCK)!.on).toBe(true);
    expect(building.rejected(7)).toBe(true);
    expect(building.rows()[0].line).toBe(Line.FIGHTING);
  });

  it("moves a line before another or last, and leaves alone what cannot be switched", () => {
    const list = makeStore().building.list();
    expect(moved(list, Line.FRONT, undefined).lines.at(-1)!.kind).toBe(Line.FRONT);
    expect(moved(list, Line.RAISE, Line.RESTING).lines.map((l) => l.kind).slice(0, 3)).toEqual([Line.FIGHTING, Line.RAISE, Line.RESTING]);
    expect(switched(list, Line.FIGHTING, false)).toEqual(list);
  });
});

describe("what a line of the list says", () => {
  it("names the hub that is missing: for the front one that can reach what is empty", () => {
    const store = makeStore();
    const says = (kind: Line, progress = ProductionProgress.NO_HUB, goal = 2n, done = 0n) => {
      store.planned(create(StaffPlanSchema, {
        production: {
          list: { lines: LINES.map((kind) => ({ kind, on: true })), stock: 500, works: 12 },
          standings: LINES.map((kind) => ({ kind, progress, goal: kind === Line.FRONT ? goal : 0n, done })),
        },
      }));
      const row = store.building.rows().find((r) => r.line === kind)!;
      return lineStatus(store, { ...row, unreached: false }).text;
    };
    expect(says(Line.FRONT)).toContain("빈 칸까지 걸어갈 수 있는 허브가 없음 · 빈 칸 2");
    expect(says(Line.RAISE)).toContain("창설할 허브가 없음");
    expect(says(Line.FRONT, ProductionProgress.BARREN)).toContain("사단을 만들 땅에 재고도 생산 시설도 없음 · 빈 칸 2");
    expect(says(Line.RAISE, ProductionProgress.BARREN)).toContain("사단을 만들 땅에 재고도 생산 시설도 없음");
    // The player gathers products at every hub: that is why no division is made there.
    expect(says(Line.FRONT, ProductionProgress.GATHERING)).toContain("사단을 만들 허브가 모두 먼저 모으는 칸이라 만들지 않음 · 빈 칸 2");
    expect(says(Line.RAISE, ProductionProgress.GATHERING)).toContain("사단을 만들 허브가 모두 먼저 모으는 칸이라 만들지 않음");
    expect(says(Line.FACTORIES, ProductionProgress.GATHERING)).toContain("생산 시설을 지을 칸이 모두 먼저 모으는 칸이라 짓지 않음");
    expect(says(Line.CONNECT, ProductionProgress.BARREN)).toContain("철도를 놓을 생산품이 모자람");
    // Nothing to raise, but not full: what is empty waits for its divisions.
    expect(says(Line.FRONT, ProductionProgress.WORKING, 0n)).toBe("자리로 돌아올 사단을 기다림");
    expect(says(Line.FRONT, ProductionProgress.WORKING, 1n, 1n)).toBe("만들고 있는 사단을 기다림 · 빈 칸 1 · 만드는 중 1");
    expect(says(Line.FRONT, ProductionProgress.WORKING)).toContain("지금은 차례가 오지 않음 · 빈 칸 2");
  });
});

describe("a line that waits for a little more stock", () => {
  // The line of the works has one held work in P1, and another line above it one in P2.
  const says = ({ stock = ProductionProgress.MET, held = true, taken = 0, stockOn = true, rally = [] as number[], first = LINES, front = ProductionProgress.WORKING, refilled = 0 } = {}) => {
    const store = makeStore([], [{ province: 1, paused: true }, { province: 2, received: taken }]);
    store.planned(create(StaffPlanSchema, {
      supply: { rally },
      production: {
        list: { lines: first.map((kind) => ({ kind, on: kind !== Line.STOCK || stockOn })), stock: 500, works: 12 },
        standings: first.map((kind) => ({ kind, progress: kind === Line.STOCK ? stock : kind === Line.FRONT ? front : ProductionProgress.WORKING })),
        works: [{ id: 1, line: Line.FACTORIES }, { id: 2, line: Line.FRONT }],
        held: held ? [1] : [],
      },
    }));
    store.divisions = [{ own: true, province: 0, type: 0, strength: 50, received: refilled } as Division];
    const row = store.building.rows().find((r) => r.line === Line.FACTORIES)!;
    return lineStatus(store, { ...row, unreached: false }).text;
  };

  it("says so once the goal is met and nothing above takes the products", () => {
    expect(says()).toBe(S.line.pilingUp);
  });

  it("does not say so when something else keeps the works", () => {
    expect(says({ stock: ProductionProgress.WORKING })).not.toContain(S.line.pilingUp);
    expect(says({ held: false })).not.toContain(S.line.pilingUp);
    expect(says({ taken: 5 })).not.toContain(S.line.pilingUp);
    expect(says({ refilled: 5 })).not.toContain(S.line.pilingUp); // a division, not a work
    expect(says({ front: ProductionProgress.SAVING })).not.toContain(S.line.pilingUp);
    expect(says({ stockOn: false })).not.toContain(S.line.pilingUp);
    expect(says({ rally: [1] })).not.toContain(S.line.pilingUp);
    const below = [...LINES.filter((l) => l !== Line.STOCK), Line.STOCK];
    expect(says({ first: below })).not.toContain(S.line.pilingUp);
  });
});

describe("orders outstanding", () => {
  it("are shown until their tick, and come back with a reconnect", () => {
    const store = makeStore([], [{}]);
    const { building } = store;
    const raise: WorksCommand = { case: "raise", value: { province: 0, unitType: 0, armyId: 4, count: 2 } };
    building.sent(1, raise);
    building.sent(2, { case: "cancelWorks", value: { workIds: [1] } });
    expect(building.current().map((w) => [w.kind, w.army, w.id < 0])).toEqual([[WorkKind.RAISE, 4, true], [WorkKind.RAISE, 4, true]]);
    building.accepted(1, 5);
    building.accepted(2, 6);
    building.reached(5);
    expect(building.current()).toEqual([]);
    const cmds: WorksCommand[] = [raise, { case: "pauseWorks", value: { workIds: [1], paused: true } }];
    building.restore([...cmds.map((cmd) => create(CommandSchema, { cmd })), create(CommandSchema, { cmd: { case: "setCommander", value: { armyId: 1, commander: 1 } } })], 8);
    expect(building.current().map((w) => [w.kind, w.paused])).toEqual([[WorkKind.FACTORY, true], [WorkKind.RAISE, false], [WorkKind.RAISE, false]]);
    building.reached(9);
    expect(building.current()).toEqual(store.works);
  });

  it("raise for no corps what was for one that is told to dissolve, unless that is refused", () => {
    const store = makeStore([], [{ kind: WorkKind.RAISE, army: 4 }, { kind: WorkKind.RAISE, army: 5 }]);
    const { building, plans } = store;
    building.sent(1, { case: "raise", value: { province: 0, unitType: 0, armyId: 4, count: 1 } });
    const into = () => building.current().map((w) => w.army);
    expect(into()).toEqual([4, 5, 4]);
    plans.sent(2, { case: "dissolveCorps", value: { armyId: 4 } });
    expect(into()).toEqual([0, 5, 0]);
    plans.rejected(2);
    expect(into()).toEqual([4, 5, 4]);
  });
});

describe("where the products went", () => {
  const division = (id: number, more: object) =>
    ({ id, own: true, type: 0, province: 0, army: 0, strength: 90, received: 0, retreating: false, ...more }) as never;

  it("adds up the divisions of each place and the works", () => {
    const store = makeStore([], [{ province: 1, received: 7 }, { province: 2, received: 4 }, { province: 4, received: 0, kind: WorkKind.HUB }]);
    store.divisions = [
      division(1, { province: 2, received: 10 }), // next to the enemy
      division(2, { province: 2, received: 20, retreating: true }), // on its way out
      division(4, { province: 6 }), // in the enemy's land: nothing gets there
      division(3, { received: 30 }),
      division(6, { own: false, received: 99 }),
    ];
    expect(store.building.rows().map((r) => r.received)).toEqual([10, 50, 11, 0, 0, 0, 0, 0, 0]);
  });

  it("counts who fights in the enemy's land where it draws from", () => {
    const store = makeStore();
    // 2 borders on the land of the enemy, 6. One of them came from there, one stands there, one came by sea.
    store.divisions = [
      division(1, { province: 6, enteredFrom: 2, received: 10 }), division(2, { province: 2, enteredFrom: -1, received: 3 }),
      division(3, { province: 6, enteredFrom: -1 }), division(4, { province: 6, enteredFrom: 2, own: false, received: 99 }),
    ];
    expect([2, 6, 0].map((p) => repairedFrom(store, p))).toEqual([13, 0, 0]);
    const [front] = store.building.rows();
    expect(front).toMatchObject({ line: Line.FIGHTING, received: 13, wanting: true });
    store.divisions = store.divisions.slice(0, 1).map((d) => ({ ...d, received: 0, lack: Lack.FIGHTING }));
    expect(store.building.rows()[0].lack).toBe(Lack.FIGHTING);
  });

  it("says nothing where nobody wants any", () => {
    const store = makeStore([], [{ province: 1, paused: true }, { province: 2, kind: WorkKind.HUB }]);
    const strength = store.static!.unitTypes[0].maxStrength;
    store.divisions = [division(1, { strength })];
    expect(store.building.rows().map((r) => r.wanting)).toEqual([false, false, true, false, false, false, false, false, false]);
    // Nor does one that is cut off, but whole.
    store.divisions = [division(1, { strength, lack: Lack.CUT })];
    expect(store.building.rows()[1].wanting).toBe(false);
    expect(store.building.rows()[1].lack).toBeUndefined();
    store.divisions = [division(1, { strength: strength - 1 })];
    expect(store.building.rows()[1].wanting).toBe(true);
    store.divisions = [division(1, { province: 6, strength: strength - 1 })];
    expect(store.building.rows().slice(0, 2).map((r) => r.wanting)).toEqual([false, false]);
  });
});

describe("what it is worth", () => {
  it("counts what is made, over all the provinces of a stroke", () => {
    const store = makeStore();
    expect(store.building.extend(WorkKind.FACTORY, [0, 1, 2])).toMatchObject({ sites: 3, gain: 2 + 2 + 2, ticks: 20 });
    expect(store.building.extend(WorkKind.HUB, [4])).toMatchObject({ sites: 1, gain: 0 });
  });

  it("compares with the time that is left, if there is a limit", () => {
    const store = makeStore();
    store.tick = 100;
    expect(store.building.inTime(1e9, 0)).toBe(true);
    store.static = new StaticInfo(create(StaticDataSchema, {}));
    store.status = { phase: MatchPhase.RUNNING, paused: false, pauseCause: 0, speed: 1, tick: 0, hostFaction: 1, hostSeat: 1, newcomer: false, scenario: "sample", players: [], defeats: [], timeLimit: 300, fillWithOpponents: false, opponents: [] };
    expect([200, 201].map((t) => store.building.inTime(t, 0))).toEqual([true, false]);
    // What is not in stock has to come in first.
    const { stock } = store.stockpile();
    store.books = { ...store.books, made: 10 };
    expect([2000, 2001].map((short) => store.building.inTime(1, stock + short))).toEqual([true, false]);
    store.books = { ...store.books, made: 0 };
    expect([stock, stock + 1].map((cost) => store.building.inTime(1, cost))).toEqual([true, false]);
  });

  it("offers the hubs that no battle has stopped", () => {
    const store = makeStore();
    store.provinces[2].hub = 1;
    store.provinces[6].hub = 1; // the enemy's
    expect(store.building.raisingHubs()).toEqual([0, 2]);
    store.provinces[0].inBattle = true;
    expect(store.building.raisingHubs()).toEqual([2]);
  });
});

describe("how a line of the list is getting on", () => {
  const status = (store: Store, kind: Line) => lineStatus(store, store.building.rows().find((r) => r.line === kind)!);

  it("says why its divisions go short, and blames the lines above only where they are the reason", () => {
    const store = makeStore();
    const hurt = (id: number, province: number, lack: Lack) =>
      ({ id, own: true, faction: 1, type: 0, province, strength: 50, received: 0, retreating: false, lack }) as Store["divisions"][number];
    // 2 is next to the enemy, 0 is not.
    store.divisions = [hurt(1, 2, Lack.NARROW), hurt(2, 2, Lack.NARROW), hurt(3, 2, Lack.EMPTY), hurt(4, 0, Lack.CUT)];
    expect(status(store, Line.FIGHTING).text).toBe(S.lackShort[Lack.NARROW]);
    expect(status(store, Line.RESTING).text).toBe(S.lackShort[Lack.CUT]);
    store.divisions = [hurt(1, 2, Lack.UNSPECIFIED)];
    expect(status(store, Line.FIGHTING).text).toBe(S.line.waiting);
    store.divisions = [];
    expect(status(store, Line.FIGHTING).short).toBe(S.line.met);
  });

  it("says in words that a work waits for a send, and what the line of railways found", () => {
    const waiting = makeStore([], [{ kind: WorkKind.FACTORY, province: 2, level: 1 }]);
    waiting.works[0].lack = Lack.WAITING;
    expect(status(waiting, Line.MANUAL).text).toBe("보낼 차례를 기다림");
    const store = makeStore();
    store.production.list.lines.find((l) => l.kind === Line.RAILS)!.on = true;
    const standing = store.production.standings.find((s) => s.kind === Line.RAILS)!;
    Object.assign(standing, { progress: ProductionProgress.BARREN, goal: 2 });
    store.supply.walled = [1, 2];
    expect(status(store, Line.RAILS).text).toContain("막힌 곳에서 더 나를 길을 찾지 못함");
    store.supply.unpaid = [2];
    expect(status(store, Line.RAILS).text).toContain("철도를 놓을 생산품이 모자람");
  });

  it("says that divisions are raised without end, also where the number for each corps counts none", () => {
    const store = makeStore();
    const { list, standings } = store.production;
    list.lines.find((l) => l.kind === Line.RAISE)!.on = true;
    Object.assign(standings.find((s) => s.kind === Line.RAISE)!, { progress: ProductionProgress.WORKING, goal: 0, done: 0 });
    const row = { ...store.building.rows().find((r) => r.line === Line.RAISE)!, received: 5 };
    const says = (perCorps: number, receivers: number) => {
      list.perCorps = perCorps;
      store.production.receivers = Array.from({ length: receivers }, (_, i) => ({ army: i + 1, progress: ProductionProgress.WORKING }));
      return lineStatus(store, row).text.includes(S.line.endless);
    };
    expect([says(0, 1), says(0, 0), says(3, 1), says(3, 0)]).toEqual([true, true, false, true]);
  });

  it("takes tearing down for what it is, and lets it hide no reason", () => {
    const raze = { kind: WorkKind.DEMOLISH_FACTORY, province: 1, level: 0 };
    const store = makeStore([], [raze]);
    expect(status(store, Line.MANUAL).text).toBe(S.line.razing);
    store.works = [...store.works, { ...store.works[0], id: 2, kind: WorkKind.FACTORY, province: 2, level: 1, lack: Lack.CUT }];
    expect(status(store, Line.MANUAL).text).toBe(S.work.lack[Lack.CUT]);
  });
});

it("names the kind that the staff raises for the fronts: the land unit with the highest defence, the cheaper of two", () => {
  const units = readFileSync(new URL("../../data/units.yaml", import.meta.url), "utf8").split(/^- id: /m).slice(1).map((unit) => ({
    name: /^ +name: (.+)$/m.exec(unit)![1],
    naval: /^ +naval: true$/m.test(unit),
    defense: Number(/^ +defense: (\d+)$/m.exec(unit)![1]),
    cost: Number(/^ +raise_cost: (\d+)$/m.exec(unit)![1]),
  }));
  const [best] = units.filter((u) => !u.naval).sort((a, b) => b.defense - a.defense || a.cost - b.cost);
  expect(S.line.nameHint[Line.FRONT]).toContain(`허브에서 ${best.name}`);
});
