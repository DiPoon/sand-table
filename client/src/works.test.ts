import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ClaimantKind, CommandSchema, Facility, MatchPhase, StaticDataSchema, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { ProductionKind as Line, ProductionPlanSchema, ProductionProgress, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { LINES, type OwnProvince, type Rail, Store, StaticInfo, type Work } from "./store";
import { lineStatus } from "./ui/works";
import { AUTOMATIC, edgesOf, moved, standard, switched, type WorksCommand } from "./works";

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
    hubStorage: [1n, 1n], hubThroughput: [1n, 1n], hubCost: [500_000n, 500_000n], hubPace: 25_000n,
    railCapacity: [1n, 1n, 1n], railCost: [30_000n, 30_000n, 60_000n], railPace: 15_000n,
  },
}));

const own = (more: Partial<OwnProvince> = {}): OwnProvince =>
  ({ stock: 0, load: 0, zone: -1, gathering: 0, delivery: 1000, beyond: 1000, factoryWork: 0, hubWork: 0, ...more });

function makeStore(rails: Rail[] = [], works: Partial<Work>[] = []) {
  const store = new Store();
  store.static = st;
  store.factionId = 1;
  store.provinces = Array.from({ length: 7 }, (_, i) => ({
    controller: i === 6 ? 2 : 1, visible: true, inBattle: false, factory: i === 1 ? 2 : 0, hub: i === 0 ? 1 : 0, own: i === 6 ? undefined : own(),
  }));
  store.rails = rails;
  store.works = works.map((w, i) => ({
    id: i + 1, kind: WorkKind.FACTORY, province: 0, other: 0, level: 1, unitType: 0, army: 0, progress: 0, paused: false, received: 0, shortage: 0, ...w,
  }));
  return store;
}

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

  it("puts what it ordered at its line, and does not take the places the staff gave them for the player's", () => {
    const store = makeStore([], [{}, { kind: WorkKind.RAISE }, on(0, 1, 1)]);
    planned(store, [[2, Line.FRONT], [3, Line.RAILS]]);
    store.order = [...AUTOMATIC, { kind: ClaimantKind.WORK, id: 2 }, { kind: ClaimantKind.WORK, id: 3 }];
    expect([Line.MANUAL, Line.FRONT, Line.RAILS].map((l) => ids(store).get(l))).toEqual([[1], [2], [3]]);
    expect(store.building.pinned()).toEqual([]);
    expect(store.building.isStandard()).toBe(true);
    expect(store.building.byList(store.works[0])).toBe(false);
  });

  it("takes a place after the classes for one of a list it does not know, not for the player's", () => {
    const store = makeStore([], [{}, { province: 2 }]);
    store.order = [{ kind: ClaimantKind.WORK, id: 2 }, ...AUTOMATIC, { kind: ClaimantKind.WORK, id: 1 }];
    expect(store.building.pinned()).toEqual([{ kind: ClaimantKind.WORK, id: 2 }]);
    expect(ids(store).get(Line.MANUAL)).toEqual([1]);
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

describe("the order of supply", () => {
  const work = { kind: ClaimantKind.WORK, id: 1 };
  const rails = { kind: ClaimantKind.RAILS, id: 0 };
  const fighting = { kind: ClaimantKind.FIGHTING, id: 0 };
  const move = (who: typeof work, before?: typeof work): WorksCommand => ({ case: "prioritize", value: { who, before } });

  it("puts what the player placed first before the lines, and back", () => {
    const store = makeStore([], [{}, { kind: WorkKind.RAISE }, on(0, 1, 1)]);
    const places = () => store.building.rows().map((r) => r.jobs.flatMap((j) => j.works.map((w) => w.id))).filter((ids) => ids.length);
    expect(places()).toEqual([[1, 2, 3]]);
    store.building.sent(1, move(work, fighting));
    expect(places()).toEqual([[1], [2, 3]]);
    expect(store.building.rows()[0].who).toEqual(work);
    expect(store.building.isStandard()).toBe(false);
    store.building.sent(2, { case: "resetPriority", value: { who: work } });
    expect(places()).toEqual([[1, 2, 3]]);
    expect(store.building.isStandard()).toBe(true);
  });

  it("follows the moves sent on top of the order in the view", () => {
    const store = makeStore();
    store.order = [rails, ...AUTOMATIC.filter((c) => c.kind !== ClaimantKind.RAILS)];
    expect(store.building.order()[0]).toEqual(rails);
    store.building.sent(1, move(rails));
    store.building.sent(2, move(rails, fighting));
    expect(store.building.order()[0]).toEqual(rails);
    store.building.rejected(2);
    expect(store.building.order().at(-1)).toEqual(rails);
    store.building.sent(3, { case: "resetPriority", value: {} });
    expect(store.building.order()).toEqual(AUTOMATIC);
  });

  it("puts several in front of everything else, also of one of them that is there already", () => {
    const { building } = makeStore();
    const division = (id: number) => ({ kind: ClaimantKind.DIVISION, id });
    building.sent(1, building.first([division(1)])[0]);
    building.first([division(1), division(2)]).forEach((cmd, i) => building.sent(2 + i, cmd));
    expect(building.order().slice(0, 3)).toEqual([division(1), division(2), fighting]);
  });

  it("keeps the edges of a railway that was moved together in one row", () => {
    const store = makeStore([], [on(0, 1, 1), on(1, 2, 1), {}]);
    store.building.sent(1, move(work, fighting));
    store.building.sent(2, move({ ...work, id: 2 }, fighting));
    const [first, second] = store.building.rows();
    expect(first.jobs.map((j) => j.works.map((w) => w.id))).toEqual([[1, 2]]);
    expect(second.line).toBe(Line.FIGHTING);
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
    // Nothing to raise, but not full: what is empty waits for its divisions.
    expect(says(Line.FRONT, ProductionProgress.WORKING, 0n)).toBe("자리로 돌아올 사단을 기다림");
    expect(says(Line.FRONT, ProductionProgress.WORKING, 1n, 1n)).toBe("만들고 있는 사단을 기다림 · 빈 칸 1 · 만드는 중 1");
    expect(says(Line.FRONT, ProductionProgress.WORKING)).toContain("지금은 차례가 오지 않음 · 빈 칸 2");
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
});

describe("where the products went", () => {
  const division = (id: number, more: object) =>
    ({ id, own: true, type: 0, province: 0, army: 0, strength: 90, received: 0, retreating: false, ...more }) as never;

  it("adds up the divisions of each place and the works", () => {
    const store = makeStore([], [{ province: 1, received: 7 }, { province: 2, received: 4 }, { province: 4, received: 0, kind: WorkKind.HUB }]);
    store.provinces[1].inBattle = true;
    store.divisions = [
      division(1, { province: 1, received: 10 }), // fights
      division(2, { province: 1, received: 20, retreating: true }), // leaves the fight
      division(3, { received: 30 }),
      division(4, { province: 1, received: 40, army: 1 }), // its corps has a place
      division(5, { province: 1, received: 50, army: 1 }), // and so has it
      division(6, { own: false, received: 99 }),
    ];
    store.order = [
      { kind: ClaimantKind.DIVISION, id: 5 }, { kind: ClaimantKind.ARMY, id: 1 }, { kind: ClaimantKind.WORK, id: 2 }, ...AUTOMATIC,
    ];
    expect(store.building.rows().map((r) => r.received)).toEqual([50, 40, 4, 10, 50, 7, 0, 0, 0, 0, 0, 0]);
  });

  it("says nothing where nobody wants any", () => {
    const store = makeStore([], [{ province: 1, paused: true }, { province: 2, kind: WorkKind.HUB }]);
    const strength = store.static!.unitTypes[0].maxStrength;
    store.divisions = [division(1, { strength })];
    expect(store.building.rows().map((r) => r.wanting)).toEqual([false, false, true, false, false, false, false, false, false]);
    store.divisions = [division(1, { strength: strength - 1 })];
    expect(store.building.rows()[1].wanting).toBe(true);
  });
});

describe("what it is worth", () => {
  it("counts what arrives at the hub, over all the provinces of a stroke", () => {
    const store = makeStore();
    store.provinces[0].own!.gathering = 1000;
    store.provinces[1].own!.gathering = 500; // level 2 already
    expect(store.building.extend(WorkKind.FACTORY, [0, 1, 2])).toMatchObject({ sites: 3, gain: 2 + 1, ticks: 20 });
    expect(store.building.extend(WorkKind.HUB, [4])).toMatchObject({ sites: 1, gain: 0 });
  });

  it("compares with the time that is left, if there is a limit", () => {
    const store = makeStore();
    store.tick = 100;
    expect(store.building.inTime(1e9, 0)).toBe(true);
    store.static = new StaticInfo(create(StaticDataSchema, {}));
    store.status = { phase: MatchPhase.RUNNING, paused: false, speed: 1, tick: 0, hostFaction: 1, players: [], defeats: [], timeLimit: 300, fillWithOpponents: false, opponents: [] };
    expect([200, 201].map((t) => store.building.inTime(t, 0))).toEqual([true, false]);
    // What is not in stock has to come in first.
    const { stock } = store.stockpile();
    store.books = { ...store.books, gathered: 10 };
    expect([2000, 2001].map((short) => store.building.inTime(1, stock + short))).toEqual([true, false]);
    store.books = { ...store.books, gathered: 0 };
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
