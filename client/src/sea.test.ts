// The sea as the page knows it: how far it is by ship, what its provinces are called, what is lost
// there, what those on it are doing, and what the player is told of it.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it } from "vitest";
import { designatorOf, mapOf } from "./testkit";
import {
  type DeltaSchema as Delta, DeltaSchema, DivisionViewSchema, FactionViewSchema, Halt, RemoveReason, SnapshotSchema, WelcomeSchema, WorkKind,
} from "./gen/sandtable/v1/sandtable_pb";
import { comeAlone, dangers, elsewhere, gathersIn, onwardFrom, restAshore, together, waitBare, type Way, waysOver } from "./crossing";
import { shoreOf, placeName } from "./names";
import { BrokenEscort_Reason, Lack, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { lackText, landsWithoutPort, portHint, remedyText, shortIn, shutHint, urgent } from "./lack";
import { byDanger, danger, EnemyShips, huntable, supplied } from "./enemy-ships";
import { calledOff, convoyText, FLEET, FleetWatch, isFleet, laneWithin, organization, Prey, Sorties, vacantFleets, watched, watchFacts, watchOf, wholeFleets, wouldWatch } from "./fleets";
import { countOf, doing, leftOut, portOf, sections } from "./roster";
import { Repeats, type SeaEvent, seaNotices, SeaWatch } from "./sea-news";
import { type Division, RAIL_DAY, Store, type Work } from "./store";
import { S, subject, toward } from "./strings";
import { jobStatus } from "./ui/works";

const [INFANTRY, SHIP] = [0, 1];
// West(0) - port(1) ~ near(2) ~ open(3) ~ far(4) ~ landing(5) - east(6), and a lake(7).
const NAMES = ["서쪽", "나루", "", "", "", "", "동쪽", ""];
const TERRAIN = [0, 0, 1, 1, 1, 0, 0, 2];

const map = mapOf({
  terrains: [
    { key: "plains", moveCost: 1000n, passable: true },
    { key: "sea", moveCost: 1000n, passable: false, sea: true },
    { key: "lake", name: "호수", moveCost: 1000n, passable: false },
  ],
  unitTypes: [
    { key: "infantry", speed: 4n, maxOrg: 100, maxStrength: 100, raiseCost: 50_000n, raisePace: 1000n },
    { key: "warship", speed: 10n, maxOrg: 100, maxStrength: 100, raiseCost: 400_000n, raisePace: 1000n, naval: true },
    { key: "hulk", speed: 1n, maxOrg: 100, maxStrength: 100, raiseCost: 400_000n, raisePace: 1000n, naval: true },
  ],
  provinces: NAMES.map((name, i) => ({ key: `p${i}`, name, terrain: TERRAIN[i] })),
  edges: [{ a: 0, b: 1, distance: 40n }, { a: 5, b: 6, distance: 40n }],
  lanes: [
    { a: 1, b: 2, distance: 20n }, { a: 2, b: 3, distance: 40n }, { a: 3, b: 4, distance: 40n }, { a: 4, b: 5, distance: 30n },
  ],
  factions: [{ key: "azure" }, { key: "crimson" }],
  operations: { minAdvanceOrg: 250n, thresholds: [{}, {}, {}] },
  naval: { transportSpeed: 8n, laneCapacity: 240_000n, raid: 60_000n, routLoss: 500n },
});

type Troop = MessageInitShape<typeof DivisionViewSchema>;
const ours = (id: number, province: number, more: Troop = {}): Troop =>
  ({ id, faction: 1, own: true, type: INFANTRY, name: `${id}사단`, province, strength: 100, org: 100, ...more });
const ship = (id: number, province: number, more: Troop = {}) => ours(id, province, { type: SHIP, name: `${id}함`, ...more });

let store: Store;
let tick: number;

function start(divisions: Troop[], hub = 1) {
  store = new Store();
  store.welcome(create(WelcomeSchema, { factionId: 1, static: map }));
  tick = 0;
  store.snapshot(create(SnapshotSchema, {
    provinces: NAMES.map((_, id) => ({
      id, visible: true, controller: [1, 1, 0, 0, 0, 2, 2, 0][id], hub: id === 1 ? hub : 0,
      own: id < 2 ? { stock: 5000n } : undefined,
    })),
    divisions,
    faction: create(FactionViewSchema, {}),
  }));
}

function next(delta: MessageInitShape<typeof Delta>) {
  store.delta(create(DeltaSchema, { tick: BigInt(++tick), ...delta }));
}

describe("a corps that lies at sea", () => {
  const troop = (id: number, province: number) => ours(id, province, { army: 1 });
  const plan = (liesAt?: number, ...uncalled: number[]) => create(StaffPlanSchema, { armies: [{ id: 1, gathered: true, liesAt }], divisions: [1, 2, 3].map((id) => ({ id, uncalled: uncalled.includes(id) })) });
  const apart = () => store.divisions.filter((d) => leftOut(store, d)).map((d) => d.id);

  it("does not count one that was driven back to its ships among those cut off, though the staff said so a tick ago", () => {
    start([ours(1, 5, { enteredFrom: 4 }), ours(2, 5, { enteredFrom: 4 })]);
    const told = () => {
      store.planned(create(StaffPlanSchema, { supply: { divisions: [{ id: 1, why: Lack.CUT }, { id: 2, why: Lack.CUT }] } }));
      return store.divisions.map((d) => d.lack);
    };
    expect(told()).toEqual([Lack.CUT, Lack.CUT]);
    store.division(2)!.province = 4;
    expect(told()).toEqual([Lack.CUT, Lack.UNSPECIFIED]);
  });

  it("leaves nobody behind any more once it has landed, though no division disappeared", () => {
    start([troop(1, 2), troop(2, 2), troop(3, 0)]);
    store.delta(create(DeltaSchema, { tick: BigInt(++tick), armies: [{ id: 1 }] }), plan(2, 3));
    expect(apart()).toEqual([3]);
    store.delta(create(DeltaSchema, { tick: BigInt(++tick), divisions: [troop(1, 1), troop(2, 1)] }), plan());
    expect(apart()).toEqual([]);
    // An order between two views, as in a match that is paused.
    store.planned(plan(3, 1));
    expect(apart()).toEqual([1]);
    store.planned(plan(3));
    expect(apart()).toEqual([]);
  });
});

describe("a map with a sea", () => {
  beforeEach(() => start([]));

  it("is walked on land and sailed at sea", () => {
    const st = store.static!;
    expect([0, 3, 7].map((p) => [st.passable(p), st.isSea(p), st.reachable(p)])).toEqual([[true, false, true], [false, true, true], [false, false, false]]);
    expect(st.lanes[2]).toEqual([1, 3]);
    expect(st.neighbours[1]).toEqual([0]);
    expect([0, 1, 2].map((p) => st.isHarbor(p))).toEqual([false, true, false]);
    expect([st.distance(1, 2), st.laneLength(1, 2), st.stepCost(1, 2)]).toEqual([undefined, 20, 20_000]);
  });

  it("has no port on a bay that leads nowhere", () => {
    const bay = create(WelcomeSchema, { factionId: 1, static: { ...map, lanes: map.lanes.slice(0, 1) } });
    store = new Store();
    store.welcome(bay);
    expect(store.static!.isHarbor(1)).toBe(false);
  });

  it("takes whole ticks for each step: on foot, by ship, and a warship at its own speed", () => {
    const st = store.static!;
    // 40/4, then 20, 40, 40 and 30 km at 8, then 40/4 again.
    expect(st.ticks(INFANTRY, 0, [1, 2, 3, 4, 5, 6])).toBe(10 + 3 + 5 + 5 + 4 + 10);
    expect(st.ticks(SHIP, 2, [3, 4])).toBe(8);
  });

  it("calls the sea after the nearest shore, one with a name first", () => {
    const st = store.static!;
    expect([1, 2, 3, 4, 5, 7].map((p) => placeName(st, p))).toEqual(["나루", "나루 앞바다", "나루 먼바다", "p5 앞바다", "p5", "호수"]);
    expect([2, 3].map((p) => shoreOf(st, p))).toEqual([1, -1]);
    expect(placeName(st, 99)).toBe("#99");
    // The open sea goes by the land with a name that is the fewest seas away, and not by one without.
    const called = (...names: string[]) => placeName(Object.assign(Object.create(Object.getPrototypeOf(st)), st, { provinces: st.provinces.map((p) => ({ ...p, name: names[p.id] ?? "" })) }) as typeof st, 3);
    expect(called("서쪽", "", "", "", "", "끝")).toBe("끝 먼바다");
    expect(called("서쪽", "나루", "", "", "", "끝")).toBe("나루 먼바다"); // as few, and nearer
    expect(called()).toBe("먼바다");
  });

  it("has a port where a hub of the player's stands by the sea", () => {
    expect([0, 1, 5].map((p) => store.isPort(p))).toEqual([false, true, false]);
    start([], 0);
    expect(store.isPort(1)).toBe(false);
  });
});

it("warships are mended by a port that is not fought over, where no enemy warship is in sight", () => {
  start([ship(1, 2)]);
  expect(store.havens()).toEqual([2]);
  expect([store.naval(1), store.naval(2)]).toEqual([true, false]);
  next({ divisions: [ship(2, 2, { faction: 2, own: false })] });
  expect(store.havens()).toEqual([]);
  start([]);
  store.provinces[1].inBattle = true;
  expect(store.havens()).toEqual([]);
  start([], 0);
  expect(store.havens()).toEqual([]);
});

it("the staff tells which way a division would go over the sea, and that a lake is out of reach", async () => {
  start([]);
  const designator = await designatorOf(map);
  const way = (type: number, from: number, to: number) => designator.route(store.provinces, 1, type, from, to);
  expect(way(INFANTRY, 0, 6)).toEqual([1, 2, 3, 4, 5, 6]);
  expect(way(INFANTRY, 0, 1)).toEqual([1]);
  expect(way(INFANTRY, 0, 7)).toBeNull();
  expect(way(SHIP, 2, 4)).toEqual([3, 4]);
  expect(way(SHIP, 2, 1)).toBeNull();
  expect(way(INFANTRY, 2, 1)).toEqual([1]); // the same places, and another kind
  // The same question has the same answer, and who holds the land is part of it.
  expect(way(INFANTRY, 0, 6)).toBe(way(INFANTRY, 0, 6));
  const before = way(INFANTRY, 0, 1);
  store.provinces[1].controller = 0;
  expect(way(INFANTRY, 0, 1)).not.toBe(before);
});

describe("the ways over the sea of an order about to be given", () => {
  const from = (id: number) => store.division(id)?.province ?? -1;
  const ways = (ids: number[], dest: number) => waysOver(store, ids, dest, from);

  it("are one for each place they start from, the one with the most divisions first", async () => {
    start([ours(1, 0), ours(2, 1), ours(3, 1), ours(4, 3), ours(5, 5)]);
    expect(ways([1, 2], 6)).toBeUndefined(); // nobody here can tell yet
    Object.assign(store, { designator: await designatorOf(map) });
    expect(ways([1, 2, 3, 4], 6)).toEqual([
      { type: INFANTRY, from: 1, path: [2, 3, 4, 5, 6], boards: 1, lands: 5, divisions: [2, 3] },
      { type: INFANTRY, from: 0, path: [1, 2, 3, 4, 5, 6], boards: 1, lands: 5, divisions: [1] },
      { type: INFANTRY, from: 3, path: [4, 5, 6], boards: -1, lands: 5, divisions: [4] },
    ]);
    // Those that walk, or are there, take no ship.
    expect(ways([5], 6)).toEqual([]);
    expect(ways([5], 5)).toEqual([]);
    expect(ways([2, 5], 6)).toMatchObject([{ divisions: [2] }]);
    expect(ways([1, 2], 7)).toBeNull();
  });

  it("are asked for a few at a time, and the oldest answers are the first to be renewed", async () => {
    start([ours(1, 0), ours(2, 1), ours(3, 3)]);
    Object.assign(store, { designator: await designatorOf(map) });
    const asked: number[] = [];
    const { designator } = store;
    const ask = designator["askWay"].bind(designator);
    designator["askWay"] = (faction, type, from, to) => {
      asked.push(from);
      return ask(faction, type, from, to);
    };
    const later: string[] = [];
    const few = () => waysOver(store, [1, 2, 3], 6, from, 0, (left) => later.push(left))?.map((w) => w.from);
    // One each time, until all are there.
    expect([few(), few(), few(), few()]).toEqual([[0], [0, 1], [0, 1, 3], [0, 1, 3]]);
    expect([asked, later]).toEqual([[0, 1, 3], ["missing", "missing"]]);
    // Whoever holds what changes, all of them still show. What is out of date is asked for again in turn.
    for (const holder of [2, 1, 2]) {
      store.provinces[4].controller = holder;
      expect(few()).toEqual([0, 1, 3]);
    }
    expect(asked.slice(3)).toEqual([0, 1, 3]);
    expect(later.slice(2)).toEqual(["old", "old", "old"]);
    few();
    few();
    expect(few()).toEqual([0, 1, 3]);
    expect(later.slice(5)).toEqual(["old"]);
    expect(asked).toHaveLength(8);
  });

  it("say what is in sight on them, and of the seas out of sight only that they are", () => {
    const enemy = (id: number, province: number) => ship(id, province, { faction: 2, own: false });
    start([enemy(1, 3), enemy(2, 4), ship(3, 3), ours(4, 3, { faction: 2, own: false })]);
    store.provinces[2].visible = false;
    store.provinces[6].visible = false;
    const way = { from: 1, boards: 1, lands: -1 };
    expect(dangers(store, [{ ...way, path: [2, 3] }])).toEqual({ unseen: 1, ships: 1, lost: [] });
    expect(dangers(store, [{ ...way, path: [2, 3] }, { ...way, path: [2, 3, 4, 5, 6] }])).toEqual({ unseen: 1, ships: 2, lost: [] });
    // Where supplies were sunk is known, for a day.
    next(lose(4));
    expect(dangers(store, [{ ...way, path: [2, 3] }]).lost).toEqual([3]);
    expect(dangers(store, [{ ...way, path: [2] }]).lost).toEqual([]);
    for (let i = 0; i < 24; i++) next(lose(0));
    expect(dangers(store, [{ ...way, path: [2, 3] }]).lost).toEqual([]);
  });

  it("tell how many walk instead, and how many have no way there", async () => {
    start([ours(1, 0), ours(2, 1), ours(3, 3), ship(4, 4)]);
    Object.assign(store, { designator: await designatorOf(map) });
    const others = (ids: number[], dest: number) => {
      const rest = { walk: 0, ticks: 0, stay: 0 };
      const over = waysOver(store, ids, dest, from, Infinity, undefined, rest);
      return { over: over?.length, ...rest };
    };
    expect(others([1, 2, 3], 1)).toEqual({ over: 1, walk: 1, ticks: store.static!.ticks(INFANTRY, 0, [1]), stay: 0 }); // the second is there
    expect(others([1, 3, 4], 1)).toMatchObject({ over: 1, walk: 1, stay: 1 });
  });

  it("tell how many land elsewhere than most of them", () => {
    const way = (lands: number, ...divisions: number[]): Way => ({ type: INFANTRY, from: 1, path: [], boards: 1, lands, divisions });
    expect(elsewhere([way(5, 1, 2, 3), way(6, 4), way(5, 5), way(0, 6, 7), way(6, 8, 9), way(-1, 10)])).toEqual([[6, 3], [0, 2]]);
    expect(S.landElsewhere([["A", 3], ["B", 2]])).toBe("3개는 A에 내림 · 2개는 B에 내림");
    expect(S.landElsewhere([["A", 3], ["B", 2], ["C", 1], ["D", 1]])).toBe("3개는 A에 내림 · 2개는 B에 내림 · 2개는 다른 2곳에 내림");
  });
});

describe("the ways of divisions that warships go with", () => {
  const way = (from: number, boards: number, ...divisions: number[]): Way => ({ type: INFANTRY, from, path: [2, 5], boards, lands: 5, divisions });

  it("begin where most of them take the ship, but for those that cannot walk there", () => {
    start([]);
    // 0 and 1 are the player's and lie side by side, 5 and 6 are the enemy's.
    const near = together(store, [way(0, 0, 1), way(1, 1, 2, 3), way(6, 5, 4)]);
    expect(near).toEqual({ gather: 1, waters: 2, ways: [way(1, 1, 2, 3, 1), way(6, 5, 4)].map((w, i) => (i ? w : { ...w, divisions: [1, 2, 3] })), apart: 1, back: [] });
    // By the water off the shore as well, as the staff counts them.
    const off = (w: Way, sea: number): Way => ({ ...w, path: [sea, 5] });
    expect(together(store, [off(way(1, 1, 1, 2), 2), off(way(1, 1, 3, 4), 3), way(0, 0, 5, 6, 7)]).gather).toBe(0);
    // From a province that they fight for: there they cannot wait, so all gather in the waters off it.
    expect(together(store, [way(0, 0, 1), way(6, 6, 2, 3)])).toMatchObject({ gather: 2, waters: 2, apart: 0, back: [] });
    // As many take it at either: where the first of them does.
    expect(together(store, [way(0, 0, 2), way(1, 1, 1)]).gather).toBe(1);
    // The walk to where they gather is not part of the way from there.
    expect(onwardFrom({ from: 0, path: [1, 2, 5], boards: 1, lands: 5 }, 1)).toEqual({ from: 1, path: [2, 5] });
    expect(onwardFrom(way(1, 1, 1), 1)).toEqual({ from: 1, path: [2, 5] });
    expect(S.escortPreview("A", "B", 15, 18)).toBe("A에 모두 모이면(15시간) 군함과 함께 떠남 · B에 내림(18시간 더)");
    expect(S.escortPreview("A", "B", undefined, 18)).toBe("A에 모두 모이면 군함과 함께 떠남 · B에 내림(18시간)");
  });

  it("begin at sea once one of them is there, and tell who comes there alone and who turns back", async () => {
    start([ours(1, 3), ours(2, 3), ours(3, 4), ours(4, 1), ours(5, 0), ours(6, 1)]);
    Object.assign(store, { designator: await designatorOf(map) });
    const from = (id: number) => store.division(id)!.province;
    const sent = (...ids: number[]) => {
      const { gather, waters, ways, apart, back } = together(store, waysOver(store, ids, 5, from)!);
      const alone = comeAlone(store, gather, ways[0].divisions).flatMap((w) => w.divisions);
      return { gather, waters, apart, back: back.length, alone: alone.sort() };
    };
    // Most are at sea: those on land come there, over a sea with no warship. The one ahead of them turns round.
    expect(sent(1, 2, 4)).toEqual({ gather: 3, waters: 3, apart: 0, back: 0, alone: [4] });
    expect(sent(1, 2, 3, 5)).toEqual({ gather: 3, waters: 3, apart: 0, back: 1, alone: [3, 5] });
    // Most are on land: in the waters off their shore, where they are beside the warships at once.
    expect(sent(1, 4, 6)).toEqual({ gather: 2, waters: 2, apart: 0, back: 1, alone: [1] });
    // One that is on its way over that sea anyway does not turn round.
    expect(sent(3, 1)).toEqual({ gather: 3, waters: 3, apart: 0, back: 1, alone: [3] });
    expect(together(store, waysOver(store, [2, 3], 5, from)!.map((w) => (w.from === 4 ? { ...w, divisions: [3, 9] } : w)))).toMatchObject({ gather: 4, back: [] });
    // Nobody is at sea: on land as before, and nobody comes over the water.
    expect(sent(4, 5, 6)).toEqual({ gather: 1, waters: 2, apart: 0, back: 0, alone: [] });
  });

  it("have those at sea wait ashore for warships that are far, or go on by themselves from there", async () => {
    start([ours(1, 2), ours(2, 4), ours(3, 1), ship(8, 4), ship(9, 4, { type: 2 })]);
    Object.assign(store, { designator: await designatorOf(map) });
    const st = store.static!;
    // The shore of the player's is a short way from the first, and the warship that crawls is far longer under way.
    expect(st.ticks(2, 4, [3, 2])).toBeGreaterThan(2 * (st.ticks(INFANTRY, 4, [3, 2, 1]) + st.ticks(INFANTRY, 1, [2])));
    expect(restAshore(store, 2, 5, [1, 2, 3], [9])).toEqual({ ashore: [1, 2], onward: [] });
    expect(restAshore(store, 2, 5, [1, 2, 3], [8, 9])).toEqual({ ashore: [1, 2], onward: [] }); // the last of them counts
    expect(restAshore(store, 2, 5, [1, 2, 3], [8])).toEqual({ ashore: [], onward: [] });
    expect(restAshore(store, 2, 0, [1, 2, 3], [9])).toEqual({ ashore: [], onward: [{ from: 2, path: [1, 0], boards: -1, lands: 1, type: INFANTRY, divisions: [1] }, { from: 4, path: [3, 2, 1, 0], boards: -1, lands: 1, type: INFANTRY, divisions: [2] }] });
    expect(restAshore(store, 1, 5, [1, 2, 3], [9])).toEqual({ ashore: [], onward: [] }); // they gather on land
    // A walk that takes longer than to wait for the warships and cross with them: they wait.
    const { designator } = store;
    const around = Array.from({ length: 2 * st.ticks(2, 4, [3, 2]) + 1 }, (_, i) => i % 2);
    const routes: typeof designator.routes = (...of) => (of[2][0].from === 1 && of[3] === 0 ? { paths: [around], left: "" } : designator.routes(...of));
    Object.assign(store, { designator: { routes } });
    expect(restAshore(store, 2, 0, [1, 2, 3], [9])).toEqual({ ashore: [1, 2], onward: [] });
    // The warship is near, but one of them walks from afar: those at sea wait ashore for it too.
    store.division(3)!.province = 0;
    const slowly: typeof routes = (...of) => {
      const { paths, left } = designator.routes(...of);
      return { paths: of[2].map(({ from }, i) => (from === 0 ? [...around, 1, 2] : paths[i])), left };
    };
    Object.assign(store, { designator: { routes: slowly } });
    expect(restAshore(store, 2, 5, [1, 2, 3], [8])).toEqual({ ashore: [1, 2], onward: [] });
    expect(restAshore(store, 2, 5, [1, 2], [8])).toEqual({ ashore: [], onward: [] });
    store.division(3)!.province = 1;
    Object.assign(store, { designator });
    // Of two shores the nearer one, unless supply gets only to the other: there it walks on to the other place.
    for (const id of [5, 6]) Object.assign(store.provinces[id], { controller: 1, own: { stock: 0, factoryWork: 0, hubWork: 0 } });
    store.division(1)!.province = 3;
    expect(restAshore(store, 3, 6, [1], [9])).toEqual({ ashore: [1], onward: [] });
    [store.provinces[1].hub, store.provinces[5].hub] = [0, 1];
    store.division(9)!.province = 2;
    expect(restAshore(store, 3, 6, [1], [9])).toMatchObject({ ashore: [], onward: [{ from: 3, path: [4, 5, 6], lands: 5, divisions: [1] }] });
    for (const p of store.provinces) p.own = undefined;
    expect(restAshore(store, 2, 5, [1, 2], [9])).toEqual({ ashore: [], onward: [] });
  });

  it("tell of those that lie at sea until the first warship is with them, and not of those on land", async () => {
    start([ours(1, 3), ours(2, 4), ours(3, 1), ship(8, 4), ship(9, 2), ship(10, 3)]);
    Object.assign(store, { designator: await designatorOf(map) });
    const st = store.static!;
    const far = st.ticks(SHIP, 4, [3, 2]);
    // The first is a sea away from the shore they gather off, and there before a warship that comes over two.
    expect(st.ticks(INFANTRY, 3, [2])).toBeLessThan(far);
    expect(waitBare(store, 2, [1, 3], [8])).toEqual({ divisions: 1, ticks: far });
    expect(waitBare(store, 2, [3], [8])).toBeNull();
    expect(waitBare(store, 2, [1, 3], [8, 9])).toBeNull(); // one is there
    expect(waitBare(store, 3, [1, 2], [10])).toBeNull();
    // A weary one guards nobody.
    store.division(9)!.org = 0;
    expect(waitBare(store, 2, [1], [8, 9])).toEqual({ divisions: 1, ticks: far });
    expect(waitBare(store, 1, [1], [8])).toBeNull(); // they gather on land
  });

  it("tell how long it takes until the last of them is there, warship or division", async () => {
    start([ours(1, 1), ours(2, 0), ship(8, 4), ship(9, 2)]);
    const before = store.designator;
    Object.assign(store, { designator: await designatorOf(map) });
    const there = { gather: 1, waters: 2 };
    const st = store.static!;
    const [walk, sail] = [st.ticks(INFANTRY, 0, [1]), st.ticks(SHIP, 4, [3, 2])];
    expect(walk).toBeGreaterThan(0);
    expect(sail).toBeGreaterThan(0);
    expect(gathersIn(store, there, [1], [9])).toBe(0);
    expect(gathersIn(store, there, [1, 2], [9])).toBe(walk);
    expect(gathersIn(store, there, [1], [8, 9])).toBe(sail);
    expect(gathersIn(store, there, [1, 2], [8, 9])).toBe(Math.max(walk, sail));
    expect(gathersIn(store, { gather: 1, waters: 6 }, [1], [9])).toBeNull(); // no warship gets onto the land
    store.divisions.find((d) => d.id === 8)!.retreating = true;
    expect(gathersIn(store, { gather: 1, waters: 6 }, [1], [8, 9])).toBeNull();
    Object.assign(store, { designator: before });
    expect(gathersIn(store, there, [1, 2], [9])).toBeUndefined(); // nobody here can tell yet
  });
});

describe("what those at sea are doing", () => {
  const what = (d: Troop) => {
    start([d]);
    return doing(store, store.divisions[0]).what;
  };

  it("of a division: it crosses, waits, or cannot land", () => {
    expect(what(ours(1, 3, { path: [4, 5] }))).toBe("sailing");
    expect(what(ours(1, 3, { org: 40 }))).toBe("adrift"); // nothing comes back at sea
    expect(what(ours(1, 4, { path: [5], halt: Halt.ORGANIZATION }))).toBe("unfit");
    expect(what(ours(1, 4, { retreating: true }))).toBe("retreating");
    expect(what(ours(1, 5))).toBe("fighting"); // ashore on hostile ground
    // Beside somebody else's units it is no more in a fight than elsewhere: only the warships are.
    for (const [id, province, more, is] of [
      [1, 3, { path: [4, 5] }, "sailing"], [2, 3, {}, "adrift"], [3, 4, { path: [5], halt: Halt.ORGANIZATION }, "unfit"],
    ] as const) {
      start([ours(id, province, { ...more, path: [..."path" in more ? more.path : []] }), ship(9, province)]);
      store.provinces[province].inBattle = true;
      expect(store.divisions.map((d) => doing(store, d).what)).toEqual([is, "fighting"]);
    }
  });

  it("of one that gathers with others: it waits for the warships by the order of the player", () => {
    start([ours(1, 1, { army: 3 }), ours(2, 0, { army: 3 }), ours(3, 1, { army: 3, path: [0] }), ship(8, 2), ship(9, 4)]);
    const convoy = { ships: [9], troops: [1, 2, 3], gather: 1, waters: 2, to: 5, sailing: false };
    store.escorts = [convoy];
    const all = () => store.divisions.filter((d) => !store.isShip(d)).map((d) => doing(store, d));
    expect(all()).toEqual([{ what: "waiting", direct: true }, { what: "holding", direct: false }, { what: "moving", direct: true }]);
    store.provinces[1].inBattle = true;
    expect(all()[0].what).toBe("fighting");
    store.provinces[1].inBattle = false;
    store.escorts = [{ ...convoy, sailing: true }];
    expect(all()[0]).toEqual({ what: "holding", direct: false });
    // They gather at sea: on any shore it waits for the warships to come near.
    store.escorts = [{ ...convoy, gather: 2 }];
    expect(all().map((d) => d.what)).toEqual(["waiting", "waiting", "moving"]);
    // All the warships are there: now it is the others that it waits for.
    store.division(9)!.province = 2;
    expect(all().map((d) => d.what)).toEqual(["others", "others", "moving"]);
    store.escorts = [{ ...convoy, ships: [8, 9] }];
    store.division(8)!.province = 3;
    expect(all()[0].what).toBe("waiting");
  });

  it("of an escort whose divisions were driven back: it waits with them until they are sent again", () => {
    const convoy = { ships: [9], troops: [1, 2], gather: 1, waters: 2, to: 5, sailing: true };
    const card = (...divisions: Parameters<typeof start>[0]) => {
      start([...divisions, ship(9, 4)]);
      const { short, stuck } = convoyText(store, convoy);
      return [short, stuck];
    };
    const waits = [S.lanes.drivenBack(0), true];
    expect(card(ours(1, 4), ours(2, 4))).toEqual(waits);
    expect(card(ours(1, 4))).toEqual(waits); // the other is ashore, or lost
    expect(convoyText(store, convoy).text).toBe("밀려난 사단 1개 곁에서 기다림 · 그 사단을 골라 내 해안이나 가던 해안으로 우클릭하세요");
    // Not while one still falls back or has somewhere to go, nor as they are about to go on board.
    expect(card(ours(1, 4), ours(2, 4, { retreating: true }))[1]).toBe(false);
    expect(card(ours(1, 4), ours(2, 4, { path: [5] }))[1]).toBe(false);
    expect(card(ours(1, 1), ours(2, 1))[1]).toBe(false);
  });

  it("of an escort: its time runs down on the way too, and at the shore it says that they fight for it", () => {
    const convoy = { ships: [9], troops: [1], gather: 1, waters: 2, to: 5, sailing: true };
    const text = (at: number, more: Troop) => {
      start([ours(1, at, more), ship(9, 4)]);
      return convoyText(store, convoy).short;
    };
    start([]);
    const way = store.static!;
    const ticks = way.ticks(INFANTRY, 3, [4, 5]);
    expect(text(3, { path: [4, 5] })).toBe(S.lanes.escorting(0, placeName(store.static, 5), ticks));
    expect(text(3, { path: [4, 5], progress: 16_000n })).toBe(S.lanes.escorting(0, placeName(store.static, 5), ticks - 2));
    expect(way.ticks(INFANTRY, 3, [4, 5], 16_001)).toBe(ticks - 2);
    expect(text(5, {})).toBe(S.lanes.storming(0, placeName(store.static, 5)));
    // It goes on from there once the shore is theirs: until then no time is told.
    expect(text(5, { path: [6] })).toBe(S.lanes.storming(0, placeName(store.static, 5)));
    expect(convoyText(store, { ...convoy, to: 6 }).short).toBe(S.lanes.storming(0, placeName(store.static, 5)));
  });

  it("of a warship: it is mended off a port alone", () => {
    expect(what(ship(1, 3))).toBe("holding");
    expect(what(ship(1, 3, { strength: 40 }))).toBe("damaged");
    expect(what(ship(1, 2, { strength: 40 }))).toBe("recovering");
    expect(portOf(store, store.divisions[0])).toBe(1);
    expect(what(ship(1, 2, { path: [3] }))).toBe("moving");
  });

  it("a warship too worn to hold anything up", () => {
    start([ship(1, 3, { org: 24 }), ship(2, 3, { org: 25 }), ours(3, 3, { org: 0 })]);
    expect(store.divisions.map((d) => store.isWeary(d))).toEqual([true, false, false]);
    // On the card of a fleet: of all that they can have together, and how many cannot strike.
    expect(organization(store, store.divisions.slice(0, 2))).toEqual({ org: 24, weary: 1 });
    expect(organization(store, store.divisions.slice(1, 2))).toEqual({ org: 25, weary: 0 });
    expect(organization(store, [])).toEqual({ org: 0, weary: 0 });
  });

  it("a warship goes short for the port it lies off, whose panel says so as well", () => {
    start([ship(1, 2), ship(2, 3), ours(3, 0)]);
    store.divisions[0].lack = Lack.EMPTY; // the staff says so
    const why = S.lackPort("나루");
    expect(lackText(store, store.divisions[0])).toBe(why);
    expect(shortIn(store, 1)).toEqual([{ why, divisions: 1, urgent: false }]);
    expect(shortIn(store, 0)).toEqual([]);
  });

  it("units are called what they are", () => {
    start([ours(1, 0), ship(2, 3), ship(3, 2)]);
    const [d, a, b] = store.divisions;
    expect([[d], [a, b], [d, a]].map((units) => countOf(store, units))).toEqual(["사단 1", "군함 2척", "부대 2"]);
  });

  it("nobody attacks the sea by lying in it", () => {
    start([ours(1, 3), ship(2, 3), ours(3, 5)]);
    expect(store.divisions.map((d) => store.attacks(d))).toEqual([false, false, true]);
  });

  it("the fleet is listed by itself, and not among those in no corps", () => {
    start([ours(1, 0), ship(2, 3), ship(3, 2)]);
    const listed = (chosen: number[]) => sections(store, chosen).map((s) => [s.corps, s.divisions.map((d) => d.id)]);
    expect(listed([0])).toEqual([[0, [1]]]);
    expect(listed([FLEET])).toEqual([[FLEET, [2, 3]]]);
    start([ours(1, 0)]);
    expect(listed([FLEET])).toEqual([]);
  });

  it("each fleet is listed by itself, and those in none after them", () => {
    start([ours(1, 0), ship(2, 3), ship(3, 2), ship(4, 2), ship(5, 3)]);
    store.fleets = [{ number: 2, ships: [2, 4] }, { number: 9, ships: [5] }];
    const listed = (chosen: number[]) => sections(store, chosen).map((s) => [s.corps, s.divisions.map((d) => d.id)]);
    expect(listed([FLEET, FLEET + 9, FLEET + 2])).toEqual([[FLEET + 2, [2, 4]], [FLEET + 9, [5]], [FLEET, [3]]]);
    expect(listed([FLEET + 1])).toEqual([]);
    expect([FLEET, FLEET + 9, -9, 0, 3].map(isFleet)).toEqual([true, true, false, false, false]);
    expect(vacantFleets(store)).toEqual([1, 3, 4, 5, 6, 7, 8]);
    // An order to all of a fleet is one to the fleet.
    expect(wholeFleets(store, [1, 2, 4, 3])).toEqual({ fleets: [2], others: [1, 3] });
    expect(wholeFleets(store, [2, 5])).toEqual({ fleets: [9], others: [2] });
  });
});

/** A send from the port over the sea to the landing, and what was sunk of it, in products. */
const lose = (lost: number) => ({
  sends: [{ id: 1, path: [0, 1, 2, 3, 4, 5, 6], left: 90_000n, moved: 10_000n, lost: BigInt(lost * 1000) }],
  faction: create(FactionViewSchema, { sunk: lost ? [{ province: 3, amount: BigInt(lost * 1000) }] : [] }),
});

describe("supplies sunk at sea", () => {
  it("are counted for a day, where it happened and at the port they were bound for", () => {
    start([]);
    next(lose(4));
    next(lose(2));
    expect([store.lostAt(3), store.lostAt(2), store.lostTo(5), store.lostTo(6)]).toEqual([6, 0, 6, 0]);
    expect([...store.lostIn()]).toEqual([[3, 2]]);
    for (let i = 0; i < 23; i++) next(lose(0));
    expect([store.lostAt(3), store.lostTo(5)]).toEqual([2, 2]);
    next(lose(0));
    expect([store.lostAt(3), store.lostTo(5)]).toEqual([0, 0]);
  });

  it("are not counted again in a tick that tells nothing of them", () => {
    start([]);
    next(lose(4));
    next({ finishedSends: [1], faction: create(FactionViewSchema, {}) });
    expect([store.lostAt(3), store.lostTo(5)]).toEqual([4, 4]);
  });
});

describe("news of the sea", () => {
  let watch: SeaWatch;
  const begin = (divisions: Troop[]) => {
    start(divisions);
    watch = new SeaWatch();
    watch.observe(store);
  };
  const after = (delta: MessageInitShape<typeof Delta>) => {
    next(delta);
    return watch.observe(store);
  };

  /** Makes the landing a port of the player's. */
  const harbour = () => Object.assign(store.provinces[5], { controller: 1, hub: 1, own: store.provinces[1].own });

  it("tells of losses at once, and then each day what they have come to, as one story", () => {
    begin([]);
    harbour();
    const sunk = { kind: "sunk", story: 1, province: 3, seas: 1, ports: [5], seen: 0, advice: "all" };
    expect(after(lose(4))).toEqual([{ ...sunk, again: true, amount: 4, days: 1 }]);
    for (let i = 0; i < 23; i++) expect(after(lose(1))).toEqual([]);
    expect(after(lose(1))).toEqual([{ ...sunk, again: false, amount: 28, days: 2 }]);
    // The rest of a day is told even if nothing more is lost after it.
    expect(after(lose(7))).toEqual([]);
    for (let i = 0; i < 22; i++) expect(after(lose(0))).toEqual([]);
    expect(after(lose(0))).toEqual([{ ...sunk, again: false, amount: 35, days: 2 }]);
    for (let i = 0; i < 47; i++) expect(after(lose(0))).toEqual([]);
    // It goes on, some days after it was last worth a look, and has come to more than twice as much.
    expect(after(lose(1))).toEqual([{ ...sunk, again: true, amount: 36, days: 5, advice: "port" }]);
    // After days without any loss it is another one.
    for (let i = 0; i < 73; i++) expect(after(lose(0))).toEqual([]);
    expect(after(lose(2))).toEqual([{ ...sunk, story: 2, again: true, amount: 2, days: 1, advice: "" }]);
  });

  it("tells how to give up a port that losses go on with, though the others of the story are closed", () => {
    const lost = (port: number, forbidden: number[]) => {
      next(lose(4));
      store.boundOver = () => [port];
      store.planned(create(StaffPlanSchema, { supply: { forbidden } }));
      return watch.observe(store).filter((e) => e.kind === "sunk");
    };
    begin([]);
    harbour();
    expect(lost(1, [])).toMatchObject([{ story: 1, again: true, advice: "all", ports: [1] }]);
    expect(lost(5, [2])).toMatchObject([{ story: 2, again: true, amount: 4, days: 1, advice: "port", ports: [5] }]); // a notice of its own
    expect(lost(5, [2])).toEqual([]);
    // Both were closed at once: what was on its way is no reason to tell it again.
    begin([]);
    harbour();
    lost(1, []);
    expect(lost(5, [2, 4])).toEqual([]);
    // The first is still open: it is the same story.
    begin([]);
    harbour();
    lost(1, []);
    expect(lost(5, [])).toEqual([]);
  });

  it("does not tell the player again to close seas that are closed", () => {
    const told = (forbidden: number[], port = true) => {
      begin([]);
      if (port) harbour();
      next(lose(4));
      store.planned(create(StaffPlanSchema, { supply: { forbidden } })); // each view comes with a plan
      return watch.observe(store);
    };
    begin([]);
    const all = store.static!.lanes[5].filter((p) => store.static!.isSea(p));
    expect(told([])).toMatchObject([{ kind: "sunk", advice: "all" }]);
    expect(told([2])).toMatchObject([{ kind: "sunk", advice: "port" }]);
    expect(told([7])).toMatchObject([{ kind: "sunk", advice: "all" }]); // far from there
    expect(told(all)).toMatchObject([{ kind: "sunk", advice: "" }]);
    // The first port of a coast is still being built: there is nothing to close.
    expect(told([], false)).toMatchObject([{ kind: "sunk", advice: "ways" }]);
    // Closed since: the notice is written anew the day after, and does not ask for it.
    expect(told([])).toMatchObject([{ advice: "all" }]);
    for (let i = 0; i < 23; i++) expect(after(lose(1))).toEqual([]);
    next(lose(1));
    store.planned(create(StaffPlanSchema, { supply: { forbidden: all } }));
    expect(watch.observe(store)).toMatchObject([{ again: false, advice: "" }]);
    // The same if it was the brush: all the seas where some was lost are closed, and the port is not.
    expect(told([])).toMatchObject([{ advice: "all" }]);
    for (let i = 0; i < 23; i++) expect(after(lose(1))).toEqual([]);
    next(lose(1));
    store.planned(create(StaffPlanSchema, { supply: { forbidden: [3] } }));
    expect(watch.observe(store)).toMatchObject([{ again: false, advice: "" }]);
  });

  it("tells of an enemy that warships went after and lost, and that they wait for it no more", () => {
    const chase = (wait?: { until: number; beaten: boolean }) => ({ ships: [8, 9], prey: [20], at: 3, wait: wait && { until: BigInt(wait.until), beaten: wait.beaten } });
    const fleet = (...ships: number[]) => ({ number: 1, ships, watch: { home: 2, reach: 12 } });
    const over = (more: MessageInitShape<typeof StaffPlanSchema>, ticks = 1) => {
      for (let i = 0; i < ticks; i++) next({});
      store.planned(create(StaffPlanSchema, more));
      return watch.observe(store).filter((e) => e.kind === "lost" || e.kind === "gaveUp" || e.kind === "arrived");
    };
    const start = (at = 3) => {
      begin([ship(8, at), ship(9, at)]);
      store.planned(create(StaffPlanSchema, { chases: [chase()] }));
      watch.observe(store);
      return store.tick + 24;
    };
    for (const [fleets, home] of [[[], "none"], [[fleet(8, 9)], "all"], [[fleet(8)], "some"]] as const) {
      const until = start();
      const waits = { chases: [chase({ until, beaten: false })], fleets: [...fleets] };
      const told = { ships: [8, 9], name: "8함", province: 3, home, ashore: "", foes: { nation: "?", count: 0 } };
      expect(over(waits)).toEqual([{ kind: "lost", ...told }]);
      expect(over(waits)).toEqual([]);
      expect(over({ fleets: [...fleets] }, 23)).toEqual([{ kind: "gaveUp", ...told }]);
    }
    // That it was beaten is told as a victory, and only the end of the wait here.
    const until = start();
    expect(over({ chases: [chase({ until, beaten: true })] })).toEqual([]);
    expect(over({}, 24)).toMatchObject([{ kind: "gaveUp" }]);
    // Lost once more after it came back. Called off while they wait there is nothing to tell.
    const again = start();
    over({ chases: [chase({ until: again, beaten: false })] });
    expect(over({ chases: [chase()] })).toEqual([]);
    expect(over({ chases: [chase({ until: again + 2, beaten: false })] })).toMatchObject([{ kind: "lost" }]);
    expect(over({})).toEqual([]);
    // An enemy that went ashore is not out of sight.
    begin([ship(8, 3), ship(9, 3), ours(20, 1, { faction: 2, own: false })]);
    store.planned(create(StaffPlanSchema, { chases: [chase()] }));
    watch.observe(store);
    const [ashore] = over({ chases: [chase({ until: store.tick + 24, beaten: false })] });
    expect(ashore).toMatchObject({ kind: "lost", ashore: "land" });
    // Back on its own land it did not get to where it was going.
    begin([ship(8, 3), ship(9, 3), ours(20, 5, { faction: 2, own: false })]);
    store.planned(create(StaffPlanSchema, { chases: [chase()] }));
    watch.observe(store);
    expect(over({ chases: [chase({ until: store.tick + 24, beaten: false })] })).toMatchObject([{ kind: "lost", ashore: "home" }]);
    // Land that they took from the player some ticks ago is not their own, though.
    begin([ship(8, 3), ship(9, 3), ours(20, 3, { faction: 2, own: false })]);
    store.planned(create(StaffPlanSchema, { chases: [chase()] }));
    watch.observe(store);
    for (let i = 0; i < 3; i++) {
      next({ divisions: [ours(20, 1, { faction: 2, own: false })], provinces: [{ id: 1, controller: 2 }] });
      store.planned(create(StaffPlanSchema, { chases: [chase()] }));
      watch.observe(store);
    }
    expect(over({ chases: [chase({ until: store.tick + 24, beaten: false })] })).toMatchObject([{ kind: "lost", ashore: "land" }]);
    // That is said once, not of those that came home as well.
    begin([ship(8, 3), ship(9, 3), ours(20, 3, { faction: 2, own: false })]);
    store.planned(create(StaffPlanSchema, { chases: [chase()] }));
    watch.observe(store);
    next({ divisions: [ours(20, 5, { faction: 2, own: false })] });
    store.planned(create(StaffPlanSchema, { chases: [chase({ until: store.tick + 24, beaten: false })] }));
    expect(watch.observe(store).map((e) => e.kind).filter((kind) => kind === "lost" || kind === "turned")).toEqual(["lost"]);
    expect(S.seaNews.lost("A", 1, "B", "land", { nation: "C", count: 7 })).toBe("A · B에서 쫓던 적이 뭍에 내렸습니다 · 하루 안에 바다로 나오면 이어서 쫓습니다");
    expect(S.seaNews.lost("A", 2, "B", "", { nation: "?", count: 0 })).toBe("A 외 1척 · B에서 적을 놓쳤습니다 · 하루 안에 다시 보이면 이어서 쫓습니다");
    expect(S.seaNews.lost("A", 1, "B", "home", { nation: "C", count: 7 })).toBe("C 사단 7개가 우리 땅에 내리지 못했습니다 · A · B에서 쫓던 적이 제 땅에 내렸습니다 · 하루 안에 바다로 나오면 이어서 쫓습니다");
    expect(S.seaNews.gaveUp("A", 1, "B", "all")).toContain("지키던 자리로 돌아갑니다");
  });

  it("counts all that a chase sent home, whichever of them was ashore first", () => {
    const foe = (id: number, at: number) => ours(id, at, { faction: 2, own: false });
    const all = [20, 21, 22];
    const chase = (wait?: object) => create(StaffPlanSchema, { chases: [{ ships: [8], prey: all, at: 3, ...(wait && { wait }) }] });
    const told = (divisions: Troop[], wait?: object) => {
      next({ divisions });
      store.planned(chase(wait));
      return watch.observe(store).filter((e) => e.kind === "lost" || e.kind === "turned");
    };
    begin([ship(8, 3), ...all.map((id) => foe(id, 3))]);
    store.planned(chase());
    watch.observe(store);
    expect(told([foe(20, 5)])).toEqual([]);
    expect(told([])).toEqual([]);
    const wait = { until: BigInt(store.tick + 25), beaten: false };
    expect(told([foe(21, 5), foe(22, 5)], wait)).toMatchObject([{ kind: "lost", ashore: "home", foes: { nation: "crimson", count: 3 } }]);
    expect(told([], wait)).toEqual([]);
    // One of them is out again and back: only that one is told of.
    expect(told([foe(20, 4)])).toEqual([]);
    expect(told([foe(20, 5)], wait)).toMatchObject([{ kind: "lost", ashore: "home", foes: { count: 1 } }]);
    // It was told already that they turned back, before the warship was there to see that nobody is left.
    begin([ship(8, 3), foe(20, 3)]);
    store.planned(chase());
    watch.observe(store);
    expect(told([foe(20, 4)])).toEqual([]);
    expect(told([foe(20, 5)])).toMatchObject([{ kind: "turned", count: 1 }]);
    expect(told([], wait)).toMatchObject([{ kind: "lost", ashore: "home", foes: { count: 0 } }]);
    expect(S.seaNews.lost("A", 1, "B", "home", { nation: "C", count: 0 })).toMatch(/^A · B에서 쫓던 적이 제 땅에/);
  });

  it("tells of a warship that is beaten and drops out, while the others go on", () => {
    const text = (news: SeaEvent[]) => seaNotices(news, (p) => `P${p}`, String).map((n) => n.text);
    const beaten = [ship(8, 3, { retreating: true })];
    const convoy = (...ships: number[]) => ({ ships, troops: [1], gather: 1, waters: 2, to: 5, sailing: true });
    const chase = (...ships: number[]) => ({ ships, prey: [20], at: 3 });
    const mine = { fleets: [{ number: 1, ships: [8, 9], watch: { home: 2, reach: 12 } }] };
    const after = (before: MessageInitShape<typeof StaffPlanSchema>, now: typeof before, divisions = beaten) => {
      begin([ours(1, 3, { path: [4, 5] }), ship(8, 3), ship(9, 3)]);
      store.planned(create(StaffPlanSchema, before));
      watch.observe(store);
      next({ divisions });
      store.planned(create(StaffPlanSchema, now));
      return text(watch.observe(store).filter((e) => e.kind === "dropped" || e.kind === "gaveIn"));
    };
    expect(after({ escorts: [convoy(8, 9)] }, { escorts: [convoy(9)] })).toEqual(["8함 · P3에서 져서 호위에서 빠졌습니다 · 나머지 1척이 이어서 지킵니다 · 고치려면 내 항구 앞바다로 우클릭하세요"]);
    expect(after({ ...mine, chases: [chase(8, 9)] }, { ...mine, chases: [chase(9)] })).toEqual(["8함 · P3에서 져서 쫓기에서 빠졌습니다 · 나머지 1척이 이어서 쫓습니다 · 적을 피해 쉬고 나서 지키던 자리로 돌아갑니다"]);
    // Sent away by the player, or the last of them, of which the end of it is told.
    expect(after({ escorts: [convoy(8, 9)] }, { escorts: [convoy(9)] }, [])).toEqual([]);
    expect(after({ escorts: [convoy(8)] }, {})).toEqual([]);
    expect(after({ chases: [chase(8)] }, {})).toEqual(["8함 · P3에서 적을 쫓다가 져서 물러납니다 · 쫓기는 끝났습니다 · 고치려면 내 항구 앞바다로 우클릭하세요"]);
    // It is not said to go on though it is worn, when it is beaten by then.
    expect(after({ ...mine, chases: [chase(8, 9, 10)] }, { ...mine, chases: [chase(9)] }, [...beaten, ship(10, 3, { retreating: true })])[0]).toContain("제자리로 돌아가고, 나머지를 고치려면");
    const worn = { kind: "weary" as const, ships: [8], names: ["8함"], province: 3 };
    const lost = { kind: "gaveIn" as const, name: "8함", province: 3, watched: "none" as const };
    expect(text([{ ...worn, ships: [8, 9], names: ["8함", "9함"] }, { ...lost, ships: [8] }])[0]).toMatch(/^9함 · 지쳤지만/);
    expect(text([worn, { ...lost, ships: [8] }])).toHaveLength(1);
    expect(text([worn, { ...lost, ships: [9] }])).toHaveLength(2);
  });

  it("does not tell that a warship is where a chase that is over led it, but where it was sent after", () => {
    const arrives = (goal: number, ends = true) => {
      begin([ship(8, 2, { path: [3] })]);
      const plan = create(StaffPlanSchema, { chases: [{ ships: [8], prey: [20], at: 3 }] });
      if (ends) store.planned(plan);
      watch.observe(store);
      next({ divisions: [ship(8, 2, { path: goal === 3 ? [3] : [3, 4] })] });
      store.planned(create(StaffPlanSchema, {}));
      watch.observe(store);
      next({ divisions: [ship(8, goal)] });
      store.planned(create(StaffPlanSchema, {}));
      return watch.observe(store).filter((e) => e.kind === "arrived").length;
    };
    expect([arrives(3), arrives(4), arrives(3, false)]).toEqual([0, 1, 1]);
    // The player sends it the same way anew: while it is on its way, or after it was beaten there.
    const plan = (chases: object[] = []) => create(StaffPlanSchema, { chases });
    const see = (at: number, path: number[] = [], chases: object[] = []) => {
      next({ divisions: [ship(8, at, { path })] });
      store.planned(plan(chases));
      return watch.observe(store).filter((e) => e.kind === "arrived").length;
    };
    for (const click of [true, false]) {
      begin([ship(8, 2, { path: [3] })]);
      store.planned(plan([{ ships: [8], prey: [20], at: 3 }]));
      watch.observe(store);
      see(2, [3]);
      if (click) watch.sent([8]);
      see(2, [3]);
      expect(see(3)).toBe(click ? 1 : 0);
    }
    begin([ship(8, 3)]);
    store.planned(plan([{ ships: [8], prey: [20], at: 3 }]));
    watch.observe(store);
    see(3);
    see(2);
    see(2, [3]);
    expect(see(3)).toBe(1);
  });

  it("takes back a chase first and the watch with the next press, of a fleet or of some of its warships", () => {
    begin([ship(8, 3), ship(9, 3), ship(10, 3)]);
    const fleet = { number: 1, ships: [8, 9, 10], watch: { home: 2, reach: 12 } };
    const plan = (chasing: number[]) => store.planned(create(StaffPlanSchema, { fleets: [fleet], chases: chasing.length ? [{ ships: chasing, prey: [20], at: 3 }] : [] }));
    plan([8]);
    expect(calledOff(store, [1], [])).toEqual({ called: [], led: [1], dropped: [] });
    expect(calledOff(store, [], [8, 9])).toEqual({ called: [8], led: [1], dropped: [] });
    expect(calledOff(store, [], [9])).toEqual({ called: [9], led: [], dropped: [1] });
    plan([]);
    expect(calledOff(store, [], [8, 9])).toEqual({ called: [8, 9], led: [], dropped: [1] });
  });

  it("tells that all are ashore, and where the warships go now", () => {
    begin([ours(1, 5), ship(8, 4, { path: [3] }), ship(9, 4)]);
    watch.observe(store); // the way of the first is known, and yet it is not told that it has arrived
    let watched: object = {};
    let members = [8, 9];
    const told = (home?: number, ...ships: number[]) => {
      const fleets = home === undefined ? [] : [{ number: 1, ships: members, ...(home >= 0 && { watch: { home, reach: 12, ...watched } }) }];
      next({ divisions: [ours(1, 5), ship(8, 4), ship(9, 4)] });
      store.planned(create(StaffPlanSchema, { fleets, landedEscorts: [{ ships, at: 5 }] }));
      const news = watch.observe(store).filter((e) => e.kind === "crossed" || e.kind === "arrived");
      expect(news).toHaveLength(1);
      return seaNotices(news, (p) => `P${p}`, String)[0].text;
    };
    expect(told(2, 8, 9)).toBe("호위한 사단이 P5에 모두 내렸습니다 · 1함대는 지키던 P2로 돌아갑니다 · 여기를 지키게 하려면 함대로 이 앞바다를 우클릭하세요");
    expect(told(4, 8, 9)).toBe("호위한 사단이 P5에 모두 내렸습니다 · 1함대는 P4를 이어서 지킵니다");
    expect(told(-1, 8, 9)).toBe("호위한 사단이 P5에 모두 내렸습니다 · 1함대는 앞바다에 서 있습니다 · V를 누르면 여기를 지킵니다");
    expect(told(undefined, 8, 9)).toBe("호위한 사단이 P5에 모두 내렸습니다 · 군함은 앞바다에 서 있습니다");
    // A part of a fleet: the key would not have it keep this sea.
    expect(told(-1, 8)).toBe("호위한 사단이 P5에 모두 내렸습니다 · 군함은 앞바다에 서 있습니다");
    members = [8];
    expect(told(4, 8, 9)).toBe("호위한 사단이 P5에 모두 내렸습니다 · 1함대는 P4를 이어서 지킵니다 · 나머지 군함은 앞바다에 서 있습니다");
    members = [8, 9];
    // It does not go home when an enemy is near it, or one too strong for it is there.
    const here = " · 여기를 지키게 하려면 함대로 이 앞바다를 우클릭하세요";
    watched = { out: 3 };
    expect(told(2, 8, 9)).toBe(`호위한 사단이 P5에 모두 내렸습니다 · 1함대는 지키러 P3로 나섭니다${here}`);
    for (watched of [{ outmatched: [2] }, { barred: true }]) {
      expect(told(2, 8, 9)).toBe(`호위한 사단이 P5에 모두 내렸습니다 · 1함대는 지키던 P2로 돌아가지 않고 기다립니다: 더 센 적이 있습니다${here}`);
    }
  });

  it("tells of warships that wear out while they go after an enemy, and that are beaten", () => {
    const chase = { ships: [8, 9], prey: [20], at: 3 };
    const told = (divisions: Troop[], chases = [chase]) => {
      next({ divisions });
      store.planned(create(StaffPlanSchema, { chases }));
      return watch.observe(store).filter((e) => e.kind === "weary" || e.kind === "gaveIn" || e.kind === "arrived");
    };
    begin([ship(8, 3), ship(9, 3)]);
    expect(told([])).toEqual([]);
    expect(told([ship(9, 3, { org: 10 })], [{ ...chase, wait: { until: store.tick + 24, beaten: true } } as typeof chase])).toEqual([]); // nobody to go after
    expect(told([ship(9, 3, { org: 10 })])).toEqual([{ kind: "weary", ships: [9], names: ["9함"], province: 3 }]);
    expect(told([ship(8, 3, { org: 10 })])).toEqual([]); // once
    // Those that come where they were sent are not told of either: it is another sea each hour.
    expect(told([ship(8, 2, { path: [3] })])).toEqual([]);
    expect(told([ship(8, 3)])).toEqual([]);
    expect(told([ship(8, 3, { retreating: true })], [{ ...chase, ships: [9] }])).toEqual([]);
    expect(told([ship(9, 3, { retreating: true })], [])).toEqual([{ kind: "gaveIn", ships: [9], name: "9함", province: 3, watched: "none" }]);
    // Called off, nobody was beaten.
    told([ship(8, 3), ship(9, 3)]);
    expect(told([], [])).toEqual([]);
    expect(S.seaNews.gaveIn("A", 3, "B", "all")).toBe("A 외 2척 · B에서 적을 쫓다가 져서 물러납니다 · 쫓기는 끝났습니다 · 적을 피해 쉬고 나서 지키던 자리로 돌아갑니다");
  });

  it("tells of divisions that no warships go with any more, and why", () => {
    begin([ours(1, 3, { path: [4, 5] }), ours(2, 1), ship(8, 3)]);
    const told = (reason: BrokenEscort_Reason, ...troops: number[]) => {
      next({});
      store.planned(create(StaffPlanSchema, { brokenEscorts: [{ troops, reason }] }));
      return watch.observe(store).filter((e) => e.kind === "unguarded");
    };
    const text = (news: SeaEvent[]) => seaNotices(news, (p) => `P${p}`, String)[0].text;
    const { WORN, SENT_AWAY, NO_WAY, LEFT_BEHIND, SHORE_LOST } = BrokenEscort_Reason;
    const news = told(WORN, 1, 2);
    expect(news).toEqual([{ kind: "unguarded", why: WORN, troops: [1, 2], province: 3, landing: 1, adrift: 0, fighting: 0, leaving: null, places: 1, gathered: false }]);
    expect(text(news)).toBe("함께 건너던 군함이 지거나 지쳐 호위가 끊겼습니다 · 바다의 사단 1개는 가던 해안에 내린 다음 멈춥니다 · 사단 1개는 멈췄습니다 · 돌아오려면 내 해안을 우클릭하세요");
    // Before they set out nobody goes over: it is a shore of the player's, and there is nothing to turn back from.
    store.planned(create(StaffPlanSchema, { escorts: [{ ships: [8], troops: [1, 2], gather: 3, waters: 3, to: 5, sailing: false }] }));
    watch.observe(store);
    expect(text(told(WORN, 1))).toBe("함께 건너던 군함이 지거나 지쳐 호위가 끊겼습니다 · 바다의 사단 1개는 가까운 내 해안에 내린 다음 멈춥니다");
    expect(text(told(SENT_AWAY, 2))).toBe("함께 건너던 군함에 다른 명령을 내려 호위가 끊겼습니다 · 사단 1개는 P1에서 멈췄습니다 · 그래도 건너려면 다시 우클릭하세요");
    expect(text(told(WORN, 2))).toContain("그래도 건너려면 사단만 골라 다시 우클릭하세요"); // with those warships it would end the same way
    expect(text(told(NO_WAY, 2))).toContain("바닷길이 없어져");
    expect(text(told(LEFT_BEHIND, 2))).toContain("사단 1개가 배를 타지 못해 군함과 함께 가지 못합니다 · P1");
    expect(text(told(SHORE_LOST, 2))).toBe("배를 탈 해안이나 거기로 갈 길을 빼앗겨 사단 1개가 군함과 함께 건너지 못합니다 · 1개는 P1에서 멈췄습니다 · 건너려면 해안을 되찾거나 다른 내 해안이 있을 때 다시 우클릭하세요");
    expect(told(WORN, 99)).toEqual([]); // it is no more
    begin([ours(1, 0), ours(2, 1), ours(3, 1), ship(8, 3)]);
    expect(text(told(SENT_AWAY, 1, 2, 3))).toContain("사단 3개는 P0 외 1곳에서 멈췄습니다");
    begin([ours(1, 3), ours(2, 5), ship(8, 3)]); // driven off to stand at sea, and in a fight ashore
    expect(text(told(WORN, 1, 2))).toBe("함께 건너던 군함이 지거나 지쳐 호위가 끊겼습니다 · 사단 1개는 바다에 멈췄습니다 · 적의 칸에서 싸우던 사단 1개는 그 칸까지 칩니다 · 돌아오려면 내 해안을 우클릭하세요");
    // It was on its way out of the fight, and has not come out yet.
    const leaves = (to: number) => {
      begin([ours(1, 1), ours(2, 5, { path: [to] }), ship(8, 3)]);
      return text(told(WORN, 1, 2));
    };
    expect(leaves(4)).toBe("함께 건너던 군함이 지거나 지쳐 호위가 끊겼습니다 · 적의 칸에서 싸우던 사단 1개는 P4로 나와 멈춥니다 · 이어 치려면 그 칸을 다시 우클릭하세요 · 사단 1개는 멈췄습니다 · 돌아오려면 내 해안을 우클릭하세요");
    expect(leaves(6)).toContain("P6으로 나와 멈춥니다 · 이어 치려면 그 칸을 다시 우클릭하세요 · 사단 1개는 멈췄습니다 · 그래도 건너려면");
    // One comes out, and one has no way out: it fights on.
    begin([ours(1, 5), ours(2, 5, { path: [4] }), ship(8, 3)]);
    expect(text(told(SENT_AWAY, 1, 2))).toBe("함께 건너던 군함에 다른 명령을 내려 호위가 끊겼습니다 · 적의 칸에서 싸우던 사단 1개는 그 칸까지 칩니다 · 적의 칸에서 싸우던 사단 1개는 P4로 나와 멈춥니다 · 이어 치려면 그 칸을 다시 우클릭하세요 · 돌아오려면 내 해안을 우클릭하세요");
    // Another shore is left to it: it stays with the convoy.
    begin([ours(1, 3), ours(2, 1), ship(8, 3)]);
    next({});
    const escorts = [{ ships: [8], troops: [1, 2], gather: 3, waters: 3, to: 5, sailing: false }];
    store.planned(create(StaffPlanSchema, { escorts, brokenEscorts: [{ troops: [2], reason: SHORE_LOST }] }));
    const rerouted = watch.observe(store).filter((e) => e.kind === "rerouted" || e.kind === "unguarded");
    expect(rerouted).toEqual([{ kind: "rerouted", troops: [2], province: 1 }]);
    expect(text(rerouted)).toBe("배를 탈 해안이나 거기로 갈 길을 빼앗겨 사단 1개가 다른 길로 돌아갑니다 · 군함과 함께 건너는 것은 그대로입니다");
    store.planned(create(StaffPlanSchema, {}));
    // One is in the fight for the shore already: the place told is where the others stopped.
    begin([ours(2, 5), ours(3, 1), ship(8, 3)]);
    expect(text(told(SHORE_LOST, 2, 3))).toContain("사단 2개가 군함과 함께 건너지 못합니다 · 1개는 P1에서 멈췄습니다 · 1개는 이미 적의 칸에 들어가 싸웁니다 · 건너려면");
    expect(text(told(SHORE_LOST, 2))).toBe("사단 1개는 이미 적의 칸에 들어가 싸우고 있어 군함과 함께 건너지 않습니다 · 그 칸을 차지할 때까지 칩니다 · 더 건너려면 그 뒤에 다시 우클릭하세요");
    next({});
    store.planned(create(StaffPlanSchema, {}));
    expect(watch.observe(store)).toEqual([]);
  });

  it("tells once of divisions that stand at sea with no order, and again of those that the others leave there", () => {
    begin([ours(1, 3), ours(2, 3), ours(3, 0)]);
    const idle = (divisions: Troop[] = [], ticks = 1) => {
      let news: SeaEvent[] = [];
      for (let i = 0; i < ticks; i++) news = [...news, ...after(i ? {} : { divisions })];
      return news.filter((e) => e.kind === "idle");
    };
    const text = (news: SeaEvent[]) => seaNotices(news, (p) => `P${p}`, String);
    const day = RAIL_DAY;
    expect(idle([], day - 1)).toEqual([]);
    const news = idle();
    expect(news).toMatchObject([{ troops: [1, 2], province: 3, left: false, again: true }]);
    expect(text(news)).toMatchObject([{ divisions: [1, 2], province: 3 }]);
    expect(text(news)[0].text).toBe("사단 2개가 P3에서 명령을 기다립니다 · 바다에서는 조직력이 돌아오지 않습니다 · 내 해안을 우클릭하면 내려서 회복하고, 군함과 함께 골라 건너편을 우클릭하면 함께 건넙니다");
    expect(idle([], 2 * day)).toEqual([]);
    // One that comes later only changes what that notice says.
    expect(idle([ours(3, 3)])).toMatchObject([{ troops: [1, 2, 3], again: false }]);
    // The others are sent on, and it stays: that is news.
    expect(idle([ours(1, 3, { path: [4, 5] }), ours(2, 3, { path: [4, 5] })], day)).toEqual([]);
    const left = idle();
    expect(left).toMatchObject([{ troops: [3], left: true, again: true }]);
    expect(text(left)[0].text).toContain("사단 1개가 P3에 남아 명령을 기다립니다");
    // Not of those that wait for a convoy, or for the rest of their corps.
    begin([ours(1, 3), ours(2, 3, { army: 1 }), ours(3, 3, { retreating: true }), ship(8, 3)]);
    const plan = create(StaffPlanSchema, { escorts: [{ ships: [8], troops: [1], gather: 3, waters: 3, to: 5, sailing: false }], armies: [{ id: 1, destination: 3 }] });
    const told = [];
    for (let i = 0; i < 2 * day; i++) {
      store.delta(create(DeltaSchema, { tick: BigInt(++tick), ...(i ? {} : { armies: [{ id: 1 }], divisions: [ours(3, 3)] }) }), plan);
      told.push(...watch.observe(store).filter((e) => e.kind === "idle"));
    }
    // One that was driven there is told of again after a day.
    expect(told).toMatchObject([{ troops: [3], again: true }]);
  });

  it("tells again of those that were driven back from the shore, however they were sent", () => {
    // Sent by themselves they have no way left; with warships they stay among those that these went with; and those of a corps
    // that gathers there keep the way that they are too worn to go.
    const worn = { path: [4], halt: Halt.ORGANIZATION };
    const ways: [string, { army?: number; path?: number[]; halt?: Halt }, MessageInitShape<typeof StaffPlanSchema>][] = [
      ["by themselves", {}, {}],
      ["called off, the shore they left is lost", { army: 1 }, { armies: [{ id: 1 }] }],
      ["with warships", {}, { escorts: [{ ships: [8], troops: [1], gather: 1, waters: 2, to: 4, sailing: true }] }],
      ["with their corps", { army: 1, ...worn }, { armies: [{ id: 1, destination: 4 }] }],
      ["with their corps, fit", { army: 1 }, { armies: [{ id: 1, destination: 4 }] }],
      ["with their field army", { army: 1, ...worn }, { armies: [{ id: 1, parent: 9 }, { id: 9, field: true, destination: 4 }] }],
    ];
    for (const [how, more, plan] of ways) {
      begin([ours(1, 3, { ...more, retreating: true }), ship(8, 3)]);
      const at: number[] = [];
      for (let i = 0; i < 3 * RAIL_DAY; i++) {
        store.delta(create(DeltaSchema, { tick: BigInt(++tick), ...(i ? {} : { armies: [{ id: 1 }], divisions: [ours(1, 3, more)] }) }), create(StaffPlanSchema, plan));
        at.push(...watch.observe(store).filter((e) => e.kind === "idle").map(() => i));
      }
      expect([how, at]).toEqual([how, [RAIL_DAY]]);
    }
    // Not of those that wait for the rest of their field army.
    begin([ours(1, 3, { army: 1 })]);
    const plan = create(StaffPlanSchema, { armies: [{ id: 1, parent: 9 }, { id: 9, field: true, destination: 3 }] });
    for (let i = 0; i < 2 * RAIL_DAY; i++) {
      store.delta(create(DeltaSchema, { tick: BigInt(++tick), ...(i ? {} : { armies: [{ id: 1 }] }) }), plan);
      expect(watch.observe(store).filter((e) => e.kind === "idle")).toEqual([]);
    }
  });

  it("puts losses close to each other in one story, with the sea where most of it was and the enemies seen there", () => {
    begin([]);
    const sunk = [{ province: 2, amount: 1000n }, { province: 3, amount: 5000n }];
    const raider = ship(9, 3, { faction: 2, own: false });
    const news = after({ ...lose(6), faction: create(FactionViewSchema, { sunk }), divisions: [raider] });
    expect(news.filter((e) => e.kind === "sunk")).toMatchObject([{ amount: 6, province: 3, seas: 2, seen: 1 }]);
    // Warships of the player's that are there are not enemies.
    begin([ship(8, 3)]);
    expect(after(lose(6))).toMatchObject([{ kind: "sunk", seen: 0 }]);
  });

  it("keeps losses in waters that are far from each other apart", () => {
    begin([]);
    const { lanes } = store.static!;
    [lanes[2], lanes[3]] = [[1], [4]];
    const sunk = [{ province: 2, amount: 1000n }, { province: 3, amount: 5000n }];
    expect(after({ ...lose(6), faction: create(FactionViewSchema, { sunk }) })).toMatchObject([
      { story: 1, amount: 1, province: 2, seas: 1 }, { story: 2, amount: 5, province: 3, seas: 1 },
    ]);
  });

  it("tells of enemies that show off the player's coast, once for all that come together", () => {
    const enemy = (id: number, province: number, more: Troop = {}) => ours(id, province, { faction: 2, own: false, ...more });
    begin([enemy(1, 4)]);
    // Far out, where a ship of the player's sees them, is not near.
    expect(after({ divisions: [enemy(2, 4)] })).toEqual([]);
    expect(after({ divisions: [enemy(1, 3)] })).toMatchObject([{ kind: "sighted", story: 1, again: true, ships: false, count: 1, province: 3 }]);
    expect(after({ divisions: [enemy(2, 3)] })).toMatchObject([{ kind: "sighted", story: 1, again: true, count: 2 }]);
    expect(after({ divisions: [enemy(3, 3)] })).toMatchObject([{ story: 1, again: false, count: 3 }]);
    // It says where they are as long as they are more than before, and nothing when they go or come back.
    expect(after({ divisions: [enemy(1, 2), enemy(2, 2)] })).toEqual([]);
    expect(after({ removed: [{ id: 1 }, { id: 2 }, { id: 3 }] })).toEqual([]);
    for (let i = 0; i < 30; i++) expect(after({})).toEqual([]);
    expect(after({ divisions: [enemy(1, 3)] })).toEqual([]);
    // Warships are told by themselves when they lie right off it, and those of the player not at all.
    expect(after({ divisions: [enemy(7, 3, { type: SHIP })] })).toEqual([]);
    expect(after({ divisions: [enemy(7, 2, { type: SHIP }), ship(8, 2)] })).toMatchObject([{ kind: "sighted", story: 2, ships: true, count: 1, province: 2, shore: 1 }]);
  });

  it("puts those that show in the same tick in one notice", () => {
    const enemy = (id: number, province: number) => ours(id, province, { faction: 2, own: false });
    begin([]);
    expect(after({ divisions: [enemy(1, 3), enemy(2, 3), enemy(3, 2)] })).toMatchObject([{ story: 1, count: 3, province: 3, shore: 1 }]);
  });

  it("does not tell of the same warships each time they come by", () => {
    const enemy = (id: number, province: number) => ship(id, province, { faction: 2, own: false });
    begin([]);
    expect(after({ divisions: [enemy(1, 2)] })).toHaveLength(1);
    after({ removed: [{ id: 1 }] });
    for (let i = 0; i < 200; i++) after({});
    expect(after({ divisions: [enemy(1, 2)] })).toEqual([]);
    expect(after({ divisions: [enemy(2, 2)] })).toMatchObject([{ again: true, count: 2 }]);
  });

  it("tells again of others that come a day later, and not of what the first view shows", () => {
    const enemy = (id: number, province: number) => ours(id, province, { faction: 2, own: false });
    start([enemy(1, 2)]);
    watch = new SeaWatch();
    expect(watch.observe(store)).toEqual([]);
    expect(after({})).toEqual([]);
    after({ removed: [{ id: 1 }] });
    for (let i = 0; i < 30; i++) after({});
    expect(after({ divisions: [enemy(2, 2)] })).toMatchObject([{ kind: "sighted", again: true, count: 1 }]);
  });

  it("tells that warships are where they were sent once all of them are, and not of those stopped on the way", () => {
    begin([ship(1, 2, { path: [3, 4] }), ship(2, 2, { path: [3, 4] }), ship(3, 2, { path: [3] })]);
    expect(after({ divisions: [ship(1, 4), ship(2, 3, { path: [4] }), ship(3, 2)] })).toEqual([]);
    expect(after({ divisions: [ship(2, 4)] })).toEqual([{ kind: "arrived", ships: [1, 2], name: "1함", province: 4 }]);
    expect(after({})).toEqual([]);
    // One that is beaten off from there has not arrived.
    begin([ship(1, 3, { path: [4] })]);
    expect(after({ divisions: [ship(1, 4, { retreating: true })] }).map((e) => e.kind)).toEqual(["routed"]);
    // A fleet on watch comes and goes on its own.
    begin([ship(1, 4, { path: [3] }), ship(2, 4, { path: [3] })]);
    next({ divisions: [ship(1, 3), ship(2, 3)] });
    store.fleets = [{ number: 1, ships: [1, 2], watch: { home: 4, reach: 1, out: 3, resting: [], outmatched: [], barred: false } }];
    expect(watch.observe(store)).toEqual([]);
  });

  it("tells of nothing once the whole map is seen", () => {
    begin([]);
    next(lose(4));
    store.supply.shut = [1];
    store.whole = true;
    expect(watch.observe(store)).toEqual([]);
    store.whole = false;
  });

  it("tells of a port that is cut off once for as long as it lasts", () => {
    begin([]);
    const shut = (...ports: number[]) => {
      store.supply.shut = ports;
      const news = watch.observe(store);
      next({});
      return news;
    };
    expect(shut(1)).toEqual([{ kind: "shut", province: 1, first: true }]);
    for (let i = 0; i < 60; i++) expect(shut(...(i % 24 ? [1] : []))).toEqual([]);
    expect(shut(1, 0)).toEqual([{ kind: "quay", province: 0 }]); // no port, but one that is being built
    for (let i = 0; i < 26; i++) expect(shut()).toEqual([]);
    expect(shut(1)).toEqual([{ kind: "shut", province: 1, first: false }]);
    // What was told of a port in the making did not say how to give it up.
    watch.reset();
    shut();
    const { hub } = store.provinces[1];
    store.provinces[1].hub = 0;
    expect(shut(1)).toEqual([{ kind: "quay", province: 1 }]);
    store.provinces[1].hub = hub;
    for (let i = 0; i < 26; i++) expect(shut()).toEqual([]);
    expect(shut(1)).toEqual([{ kind: "shut", province: 1, first: true }]);
    // Joining again shows a port that was cut off before: no news.
    watch.reset();
    expect([shut(1), shut(1)]).toEqual([[], []]);
    expect(seaNotices([{ kind: "shut", province: 1, first: true }], (p) => `P${p}`, String)[0]).toMatchObject({ text: S.seaNews.shut("P1", true), province: 1 });
    // How to give it up is said once.
    expect(S.seaNews.shut("P1", true)).toContain(S.waters.closePort);
    expect(S.seaNews.shut("P1", false)).not.toContain(S.waters.closePort);
    expect(seaNotices([{ kind: "shut", province: 1, first: false }], (p) => `P${p}`, String)[0].text).toBe(S.seaNews.shut("P1", false));
    const both = seaNotices([{ kind: "shut", province: 1, first: true }, { kind: "quay", province: 5 }], (p) => `P${p}`, String);
    expect(both.map((n) => [n.text, n.province])).toEqual([[S.seaNews.shut("P1", true), 1], [S.seaNews.quay("P5"), 5]]);
  });

  it("tells of a division under fire at sea once a day, and not of one that fights ashore", () => {
    begin([ours(1, 3, { path: [4] }), ours(2, 5), ship(3, 3)]);
    const hit = (strength: number) => after({ divisions: [ours(1, 3, { path: [4], strength }), ours(2, 5, { strength }), ship(3, 3, { strength })] });
    expect(hit(90)).toEqual([{ kind: "struck", name: "1사단", division: 1, province: 3, guard: false }]);
    expect(hit(80)).toEqual([]);
    // With a fleet to go with it that is what is told, but not of one that has it along.
    for (const escorts of [[], [{ ships: [3], troops: [1], gather: 1, waters: 2, to: 5, sailing: true }]]) {
      begin([ours(1, 3, { path: [4] }), ship(3, 3)]);
      next({ divisions: [ours(1, 3, { path: [4], strength: 90 }), ship(3, 3)] });
      store.planned(create(StaffPlanSchema, { fleets: [{ number: 1, ships: [3] }], escorts }));
      expect(watch.observe(store)).toMatchObject([{ kind: "struck", guard: !escorts.length }]);
    }
    expect(S.seaNews.struck("A", "B", false)).toBe("A이(가) B에서 적 군함에 맞고 있습니다");
    expect(S.seaNews.struck("A", "B", true)).toContain("군함이 지키며 건넙니다");
  });

  it("does not take what a rout costs for fire", () => {
    begin([ours(1, 5, { retreating: true, path: [4] })]);
    expect(after({ divisions: [ours(1, 4, { strength: 50 })] })).toEqual([{ kind: "driven", name: "1사단", division: 1, province: 4 }]);
  });

  it("tells of one that cannot land, at the shore it was to land on", () => {
    begin([ours(1, 4, { path: [5] })]);
    const stuck = { divisions: [ours(1, 4, { path: [5], halt: Halt.ORGANIZATION })] };
    expect(after(stuck)).toEqual([{ kind: "unfit", name: "1사단", division: 1, province: 5 }]);
    expect(after(stuck)).toEqual([]);
  });

  it("tells of enemies that come ashore on the player's land, and not of those that go home", () => {
    const enemy = (id: number, province: number) => ours(id, province, { faction: 2, own: false });
    begin([enemy(1, 2), enemy(2, 2), enemy(3, 4), enemy(4, 0)]);
    expect(after({ divisions: [enemy(1, 1), enemy(2, 1), enemy(3, 5), enemy(4, 1)] })).toEqual([{ kind: "landed", nation: store.static!.faction(2)?.name || store.static!.faction(2)?.key || "?", divisions: 2, province: 1, taken: false }]);
  });

  it("says whether the province where they come ashore is lost already", () => {
    const enemy = (id: number, province: number) => ours(id, province, { faction: 2, own: false });
    begin([enemy(1, 2), enemy(2, 2)]);
    const lost = { id: 1, visible: true, controller: 2 };
    expect(after({ provinces: [lost], divisions: [enemy(1, 1)] })).toMatchObject([{ kind: "landed", province: 1, taken: true }]);
    // Nobody's port any more: those who follow are no landing.
    expect(after({ divisions: [enemy(2, 1)] })).toEqual([]);
  });

  it("puts all of a kind in one line, that leads to them", () => {
    const events: SeaEvent[] = [
      { kind: "sunk", story: 1, again: true, amount: 4, days: 1, province: 3, seas: 1, ports: [], seen: 0, advice: "all" },
      { kind: "sunk", story: 1, again: false, amount: 9, days: 2, province: 3, seas: 1, ports: [5, 6], seen: 2, advice: "all" },
      { kind: "sighted", story: 2, again: true, nation: "A", ships: true, count: 2, province: 4, shore: 1 },
      { kind: "arrived", ships: [8, 9], name: "8함", province: 2 },
      { kind: "struck", name: "1사단", division: 1, province: 3, guard: false },
      { kind: "struck", name: "2사단", division: 2, province: 4, guard: false },
      { kind: "landed", nation: "A", divisions: 2, province: 1, taken: false },
      { kind: "landed", nation: "A", divisions: 1, province: 0, taken: false },
      { kind: "landed", nation: "A", divisions: 4, province: 5, taken: true },
      { kind: "landed", nation: "B", divisions: 1, province: 5, taken: false },
    ];
    const lines = seaNotices(events, (p) => `P${p}`, String);
    expect(lines.map(({ province, divisions }) => [province, divisions])).toEqual([[1, []], [5, []], [5, []], [3, [1, 2]], [2, [8, 9]], [3, []], [4, []]]);
    expect(lines[0].text).toBe("A 사단 3개가 P1 외 1곳에 상륙하고 있습니다");
    expect(lines[1].text).toBe("A 사단 4개가 P5에 상륙했습니다");
    expect(lines[2].text).toBe(S.seaNews.landed("B", 1, "P5", 1, false));
    expect(lines[3].text).toBe(S.seaNews.struck(S.seaNews.several("1사단", 2), "P3", false));
    expect(lines[4].text).toBe("8함 외 1척 · P2에 다 왔습니다");
    expect(lines[5]).toMatchObject({ story: 1, again: true });
    expect(lines[5].text).toBe("바다에서 잃은 보급 2일째, 모두 9 · P3 · P5 외 1곳으로 가던 것 · 보이는 적 군함 2척(함대로 우클릭하면 쫓아감) · 지키려면 함대에 바닷길 지키기(V) · 그 바다만 피하려면 경제 지도의 \"바닷길 막기\"로 칠하기 · P5로 아예 보내지 않으려면 그 항구를 눌러 \"뱃길 막기\"");
    expect(lines[6].text).toBe("A 군함 2척이 P1 가까운 바다에 보입니다");
  });
});

describe("land over the sea without a port", () => {
  // The player holds the far shore too: 5 by the sea, 6 inland.
  const land = (cut: Troop[] = [ours(1, 5), ours(2, 6)]) => {
    start(cut);
    for (const id of [5, 6]) store.provinces[id] = { ...store.provinces[id], controller: 1, own: { ...store.provinces[0].own! } };
    for (const d of store.divisions) Object.assign(d, { lack: Lack.CUT, strength: d.strength - 1 });
    const [shore, inland] = store.divisions;
    return { shore, inland };
  };
  const work = (more: Partial<Work> = {}): Work =>
    ({ id: 1, kind: WorkKind.HUB, province: 5, other: 0, level: 1, unitType: 0, army: 0, progress: 0, paused: false, received: 0, lack: Lack.COMING, ...more });
  const status = () => jobStatus(store, store.building.jobs(store.works)[0]);

  const no = (text: string) => `${text} · ${S.noRest}`; // without a hub nothing recovers there either
  const cut = { building: no(S.lackPortless.building), paused: no(S.lackPortless.paused), here: no(S.lackPortless.here), coast: no(S.lackPortless.coast) };

  it("says what gives it one", () => {
    const { shore, inland } = land();
    expect([lackText(store, shore), lackText(store, inland)]).toEqual([cut.here, cut.coast]);
    expect(urgent(store, shore)).toBe(true);
    store.works = [work()];
    expect([lackText(store, shore), lackText(store, inland)]).toEqual([cut.building, cut.building]);
    expect(urgent(store, inland)).toBe(false);
    store.works = [work({ paused: true })];
    expect(lackText(store, shore)).toBe(cut.paused);
    expect(urgent(store, shore)).toBe(true);
  });

  it("says so before a division there goes short, and nothing where none stands", () => {
    const { shore } = land([ours(1, 5)]);
    shore.lack = Lack.UNSPECIFIED;
    expect([portHint(store, 5), portHint(store, 6), portHint(store, 1)]).toEqual([S.lackPortless.here, "", ""]);
    // With a hub inland there may be all that it takes.
    store.provinces[6].hub = 1;
    expect(portHint(store, 5)).toBe("");
  });

  it("is told of before they go there", () => {
    start([ours(1, 1)]);
    const to = (...path: number[]) => landsWithoutPort(store, { path, lands: 5 });
    const over = [2, 3, 4, 5];
    expect([to(...over), to(...over, 6)]).toEqual([true, true]);
    expect(landsWithoutPort(store, { path: [2, 3], lands: -1 })).toBe(false);
    // A way that goes to sea once more does not hold what comes after that.
    expect(to(4, 5, 4, 3, 2, 1)).toBe(true);
    // Walking on they may join land that has a port.
    const { neighbours } = store.static!;
    const apart = [neighbours[0], neighbours[6]];
    [neighbours[0], neighbours[6]] = [[1, 6], [5, 0]];
    expect([to(...over), to(...over, 6)]).toEqual([true, false]);
    [neighbours[0], neighbours[6]] = apart;
    // Another's hub on the shore where they land is a port once they are there; one inland is not.
    store.provinces[6].hub = 1;
    expect(to(...over, 6)).toBe(true);
    store.provinces[5].hub = 1;
    expect(to(...over)).toBe(false);
    store.provinces[5].hub = 0;
    // Nor where one is being built already, but for one that stands still.
    store.provinces[5] = { ...store.provinces[5], controller: 1, own: { ...store.provinces[0].own! } };
    store.works = [work()];
    expect(to(...over)).toBe(false);
    store.works = [work({ paused: true })];
    expect(to(...over)).toBe(true);
    // Back home there is one, and without any no hub would help.
    expect(landsWithoutPort(store, { path: [3, 2, 1], lands: 1 })).toBe(false);
    store.provinces[1].hub = 0;
    expect(to(...over)).toBe(false);
  });

  it("tells one that is whole what a battle would cost it", () => {
    const { shore } = land();
    shore.strength += 1;
    expect(lackText(store, shore)).toBe(`${S.lackPortless.here} · ${S.cutWhole}`);
  });

  it("says what there is to do for a corps some of whose divisions are cut off, by what they need", () => {
    const { shore, inland } = land();
    const home = { ...shore, province: 0 };
    const text = (...divisions: Division[]) => remedyText(store, divisions);
    expect([text(shore), text(inland), text(shore, inland)]).toEqual(Array(3).fill(S.remedy.needed));
    expect(text(home)).toBe(S.remedy.way);
    expect(text(home, shore)).toBe(S.remedy.both(S.remedy.needed));
    // One that fights just off its ship needs what the land will once it is taken.
    store.provinces[5] = { ...store.provinces[5], controller: 2, own: undefined };
    const landed = { ...shore, enteredFrom: 3 };
    expect(text(landed)).toBe(S.remedy.needed);
    expect(lackText(store, landed)).toBe(`${S.lackBehind.sea} · ${S.remedy.needed}`);
    store.provinces[5] = { ...store.provinces[5], controller: 1, own: { ...store.provinces[0].own! } };
    store.works = [work()];
    expect(text(shore)).toBe(S.remedy.coming);
  });

  it("does not take a port that is fought over for none", () => {
    const { shore, inland } = land();
    store.provinces[5] = { ...store.provinces[5], hub: 1, inBattle: true };
    expect(lackText(store, inland)).toBe(S.lack[Lack.CUT]);
    // Nor can ships come from one.
    store.provinces[5] = { ...store.provinces[5], hub: 0, inBattle: false };
    expect(lackText(store, shore)).toBe(cut.here);
    store.provinces[1] = { ...store.provinces[1], inBattle: true };
    expect(lackText(store, shore)).toBe(S.lack[Lack.CUT]);
  });

  it("says so too where a factory or a hub inland has nothing left", () => {
    const { shore, inland } = land();
    store.provinces[6].hub = 1;
    for (const d of [shore, inland]) d.lack = Lack.EMPTY;
    expect([lackText(store, shore), lackText(store, inland)]).toEqual([S.lackPortless.here, S.lackPortless.coast]);
    store.works = [work()];
    expect(status().text).toBe(S.work.lackQuay[Lack.COMING]);
  });

  it("is only cut off where no port would help: the player has no other, it is on another sea, or there is a port", () => {
    const { shore } = land();
    store.provinces[1].hub = 0;
    expect(lackText(store, shore)).toBe(S.lack[Lack.CUT]);
    store.provinces[1].hub = 1;
    expect(lackText(store, shore)).toBe(cut.here);
    const { lanes } = store.static!;
    const [near, open] = [lanes[2], lanes[3]];
    [lanes[2], lanes[3]] = [near.filter((p) => p !== 3), open.filter((p) => p !== 2)];
    expect(lackText(store, shore)).toBe(S.lack[Lack.CUT]);
    [lanes[2], lanes[3]] = [near, open];
    store.provinces[5].hub = 1;
    expect(lackText(store, shore)).toBe(S.lack[Lack.CUT]);
  });

  it("tells whether the ships for its first port come, are stopped, or have nothing to bring", () => {
    land();
    for (const lack of [Lack.COMING, Lack.RAIDED, Lack.EMPTY] as const) {
      store.works = [work({ lack })];
      expect(status().text).toBe(S.work.lackQuay[lack]);
      expect(status().urgent).toBe(lack !== Lack.COMING);
    }
    // The panel says once that enemy warships stop it: beside the work, or by itself.
    expect(portHint(store, 5)).toBe(S.lackPortless.building);
    store.supply.shut = [5];
    store.works = [work({ lack: Lack.RAIDED })];
    expect([portHint(store, 5), shutHint(store, 5)]).toEqual(["", ""]);
    store.works = [work()];
    expect([portHint(store, 5), shutHint(store, 5)]).toEqual(["", S.seaNews.quay("p5")]);
    // A port that is cut off tells what to do, though its hub is being widened too.
    store.provinces[5].hub = 1;
    store.works = [work({ level: 2, lack: Lack.RAIDED })];
    expect(shutHint(store, 5)).toBe(S.seaNews.shut("p5", true));
    store.provinces[5].hub = 0;
    store.supply.shut = [];
    // A hub where there is a port already, and a factory, are built like any other.
    store.works = [work({ kind: WorkKind.FACTORY })];
    expect(status().text).toBe(S.work.lack[Lack.COMING]);
    store.provinces[5].hub = 1;
    store.works = [work({ level: 2 })];
    expect(status().text).toBe(S.work.lack[Lack.COMING]);
  });
});

describe("a click on an enemy at sea", () => {
  const foe = (id: number, at: number, retreating = false) => ship(id, at, { faction: 2, own: false, retreating });

  it("goes after those that are there, or were a moment ago", () => {
    const prey = new Prey();
    start([ship(1, 2), foe(5, 3), foe(6, 3), foe(7, 4, true)]);
    prey.observe(store, 0);
    const at = (sea: number, now: number) => prey.at(store, sea, now);
    expect(at(3, 0)).toEqual({ ids: [5, 6], sea: 3 });
    expect(at(4, 0)).toEqual({ ids: [], sea: 4 }); // beaten already
    expect(at(1, 0)).toEqual({ ids: [], sea: 1 });
    // One sails on and the other out of sight: the click that was meant for them is not lost.
    next({ divisions: [foe(5, 4)], removed: [{ id: 6 }] });
    prey.observe(store, 5000);
    expect(at(3, 5900)).toEqual({ ids: [5, 6], sea: 4 });
    expect(at(3, 6100)).toEqual({ ids: [], sea: 3 });
    expect(at(4, 5900)).toEqual({ ids: [5], sea: 4 });
    // At high speed it is two seas on before the click comes.
    next({ divisions: [foe(5, 3)] });
    prey.observe(store, 5950);
    expect(at(3, 5960).ids).toEqual([5]);
    next({ divisions: [foe(5, 2)] });
    prey.observe(store, 6300);
    expect([3, 4].map((sea) => at(sea, 6400).ids)).toEqual([[5], [5]]);
    expect([3, 4].map((sea) => at(sea, 7000).ids)).toEqual([[5], []]);
    // Out of sight after that, they go where it was last.
    next({ removed: [{ id: 5 }] });
    prey.observe(store, 6900);
    expect(at(3, 6950)).toEqual({ ids: [5], sea: 2 });
    next({ divisions: [foe(5, 4)] });
    // One that went down or was beaten there is not one that sailed on.
    next({ divisions: [foe(5, 4, true)] });
    prey.observe(store, 7000);
    expect(at(4, 7000).ids).toEqual([]);
    start([foe(5, 3)]);
    prey.reset();
    prey.observe(store, 0);
    next({ removed: [{ id: 5, reason: RemoveReason.DESTROYED }] });
    prey.observe(store, 10);
    expect(at(3, 20).ids).toEqual([]);
  });
});

describe("a fleet that keeps the sea lanes", () => {
  type Watch = NonNullable<Store["fleets"][number]["watch"]>;
  const fleet = (watch?: Partial<Watch>) => ({
    number: 1, ships: [2, 3], ...(watch && { watch: { home: 2, reach: 1, out: -1, resting: [], outmatched: [], barred: false, ...watch } }),
  });

  beforeEach(() => {
    start([ship(2, 2), ship(3, 2)]);
    store.planned(create(StaffPlanSchema, {}));
  });

  it("says what it does, and stands out where it waits for the player", () => {
    const says = (watch?: Partial<Watch>) => watchOf(store, fleet(watch));
    const ON = `지키는 중 · ${placeName(store.static, 2)}`;
    expect(says()).toEqual({ text: "", stuck: false });
    expect(says({})).toEqual({ text: ON, stuck: false });
    store.chases = [{ ships: [3], prey: [9], at: 4, wait: null }];
    expect(says({ out: 3 })).toEqual({ text: "1척이 쫓는 중 · p5 앞바다", stuck: false });
    expect(watchFacts(store, fleet({}), new Sorties())[0]).toBe("1척이 쫓는 중 · p5 앞바다");
    const all = { ships: [2, 3], prey: [9], at: 4 };
    store.chases = [{ ...all, wait: { until: 30, beaten: true } }];
    expect(says().text).toBe("물리침 · 1일 6시간 안에 다시 보이면 쫓음 · p5 앞바다");
    expect(watchFacts(store, fleet(), new Sorties())).toEqual([says().text]);
    expect(watchFacts(store, fleet({ home: 3 }), new Sorties())[1]).toBe(S.lanes.empty("나루 먼바다"));
    store.chases = [{ ...all, wait: { until: 30, beaten: false } }];
    expect(says().text).toBe("놓침 · 1일 6시간 안에 다시 보이면 쫓음 · p5 앞바다");
    store.chases = [{ ...all, wait: null }];
    Object.assign(store.division(2)!, { path: [3, 4] });
    expect(says().text).toMatch(/^쫓는 중 · p5 앞바다까지 .*시간$/);
    store.division(2)!.path = [];
    store.chases = [{ ships: [7], prey: [9], at: 4, wait: null }];
    expect(says({}).text).toBe(ON);
    store.chases = [];
    const convoy = { ships: [3], troops: [5, 6], gather: 1, waters: 2, to: 5, sailing: false };
    store.escorts = [convoy];
    expect(says({ out: 3 })).toEqual({ text: "사단 2개와 모이는 중 · 나루 · 떠나기까지 0시간", short: "모이는 중 · 나루 · 0시간", stuck: false });
    store.escorts = [{ ...convoy, sailing: true }];
    expect(says()).toEqual({ text: "사단 2개 호위 중 · p5까지 0시간", short: "호위 중 · p5 · 0시간", stuck: false });
    store.escorts = [{ ...convoy, ships: [7] }];
    expect(says({}).text).toBe(ON);
    store.escorts = [];
    // On its way home it does not keep it yet.
    store.division(3)!.path = [2];
    expect(says({}).text).toBe(`지키러 가는 중 · ${placeName(store.static, 2)}`);
    store.division(3)!.path = [];
    expect(says({ out: 3, outmatched: [4] })).toEqual({ text: S.lanes.out("나루 먼바다"), stuck: false });
    expect(says({ outmatched: [4] })).toEqual({ text: S.lanes.outmatched("p5 앞바다", 0), stuck: true });
    // One that rests leaves the other to keep the watch. By a port both come back on their own.
    expect(says({ resting: [2] }).text).toBe(ON);
    expect(says({ resting: [2, 3] })).toEqual({ text: S.lanes.resting, stuck: false });
    start([ship(2, 3), ship(3, 3)]);
    expect(says({ resting: [2, 3] })).toMatchObject({ text: "2함 외 1척이 지쳐서 나루 먼바다에서 기다림 · 제자리 둘레나 돌아갈 길에서 적 군함을 봄 · 여기서는 회복하지 못함", stuck: true });
    expect(watchFacts(store, fleet({ resting: [2, 3] }), new Sorties())[0]).toBe(says({ resting: [2, 3] }).text);
    store.division(2)!.path = [2];
    expect(says({ resting: [2, 3] })).toMatchObject({ text: S.lanes.outside("3함", 0, "나루 먼바다"), stuck: true });
    expect(says({ resting: [2] }).text).toBe(ON); // the one under way is off to rest
    expect(says({ resting: [3] }).text).toBe(S.lanes.outside("3함", 0, "나루 먼바다"));
    store.division(3)!.path = [2];
    expect(says({ resting: [2, 3] })).toEqual({ text: S.lanes.returning, stuck: false });
    start([ship(2, 3), ship(3, 3)]);
    expect(says({ resting: [2, 3], home: 3 })).toEqual({ text: S.lanes.spent, stuck: true });
    // One that has left the fleet does not count for one that rests.
    expect(says({ resting: [2, 5], home: 3 }).text).toBe(S.lanes.stranded("2함", 0, "나루 먼바다"));
    start([ship(2, 2), ship(3, 2)]);
    expect(says({ barred: true, outmatched: [4], resting: [2] })).toEqual({ text: S.lanes.shutOut, stuck: true });
    // Off another port, and on the way to one.
    expect(says({ barred: true, home: 3, resting: [2, 3] })).toEqual({ text: S.lanes.restingAt(placeName(store.static, 2)), stuck: false });
    start([ship(2, 3), ship(3, 3)]);
    for (const id of [2, 3]) store.division(id)!.path = [2];
    expect(says({ barred: true, home: 4, resting: [2, 3] })).toEqual({ text: S.lanes.toRest(placeName(store.static, 2)), stuck: false });
    // One is there, and one is still on its way, or steps aside to a sea by no port.
    Object.assign(store.division(3)!, { path: [], province: 2 });
    expect(says({ home: 4, resting: [2, 3] }).text).toBe(S.lanes.scattered);
    for (const id of [2, 3]) Object.assign(store.division(id)!, { province: 2, path: [3] });
    expect(says({ home: 2, resting: [2, 3] }).text).toBe(S.lanes.aside);
    expect(says({ home: 4, barred: true, resting: [2, 3] }).text).toBe(S.lanes.aside);
    // Beaten, it is bound nowhere yet.
    for (const id of [2, 3]) store.division(id)!.retreating = true;
    expect(says({ home: 4, resting: [2, 3] }).text).toBe(S.lanes.returning);
    // A fit one waits outside while the other holds the place, or sails there. When none does, the staff says so itself.
    start([ship(2, 2), ship(3, 3)]);
    const waits = { text: S.lanes.apart("3함", 0, "나루 먼바다"), short: S.lanes.apartShort, stuck: true };
    expect(says({})).toEqual(waits);
    expect(says({ outmatched: [4] })).toEqual(waits);
    expect(says({ out: 3 }).text).toBe(S.lanes.out("나루 먼바다"));
    expect(says({ barred: true }).text).toBe(S.lanes.shutOut);
    Object.assign(store.division(2)!, { province: 3, path: [2] });
    expect(says({})).toEqual(waits);
    store.division(2)!.path = [];
    expect(says({}).text).toBe(ON); // back from where it went out, it is on its way with the next view
    // Home by no port, a worn one does not mend there, whatever the rest does.
    start([ship(2, 2), ship(3, 3)]);
    const stranded = { text: S.lanes.stranded("3함", 0, "나루 먼바다"), short: S.lanes.strandedShort, stuck: true };
    expect(says({ home: 3, resting: [2, 3] })).toEqual(stranded);
    expect(says({ home: 3, resting: [3] })).toEqual(stranded);
    start([ship(2, 2), ship(3, 2)]);
    expect(says({ outmatched: [3, 4], home: 2 }).text).toBe(S.lanes.outmatched("나루 먼바다", 1));
    // An enemy warship at the port, or a fight, does not send it to look for another.
    store.provinces[1].inBattle = true;
    expect(says({ resting: [2, 3] })).toEqual({ text: S.lanes.resting, stuck: false });
  });

  it("reaches over the sea alone, as far as the staff says", () => {
    expect(watched(store, fleet())).toEqual([]);
    expect(watched(store, fleet({}))).toEqual([2, 3]);
    expect(watched(store, fleet({ reach: 9 }))).toEqual([2, 3, 4]);
  });

  it("shows before it is told to how much of the lanes it would keep, from where it is bound for", () => {
    const far = (more: Troop) => {
      start([ship(2, 2, more), ship(3, 2)]);
      return wouldWatch(store, fleet());
    };
    expect(far({})).toEqual([2, 3, 4]);
    expect(laneWithin(store, new Set([2, 3]))).toBeNull();
    next({ sends: [
      { id: 1, path: [0, 1, 2, 3, 4, 5, 6], left: 1n },
      { id: 2, path: [5, 4, 3, 2, 1, 0], left: 1n },
      { id: 3, path: [0, 1], left: 1n },
    ] });
    // Both have two of their three seas there. The port with the lower number stands for them.
    expect(laneWithin(store, new Set([2, 3]))).toEqual({ port: 1, all: 3, within: 2, others: 1 });
    expect(laneWithin(store, new Set())).toEqual({ port: 1, all: 3, within: 0, others: 0 });
  });

  it("says what was lost around it and beyond, and how often it went out in vain", () => {
    const sorties = new Sorties();
    const facts = (watch?: Partial<Watch>) => {
      store.fleets = [fleet(watch)];
      sorties.observe(store);
      return watchFacts(store, store.fleets[0], sorties);
    };
    expect(facts()).toEqual([]);
    expect(facts({})).toEqual([S.lanes.lost(0, 0)]);
    next(lose(4)); // in sea 3
    store.planned(create(StaffPlanSchema, {}));
    expect(facts({})).toEqual([S.lanes.lost(4, 0)]);
    expect(facts({ reach: 0 })).toEqual([S.lanes.lost(0, 4)]);
    expect(facts({ out: 3, reach: 0 })).toEqual([S.lanes.lost(0, 4)]);
    expect(facts({ reach: 0 })).toEqual([S.lanes.lost(0, 4), S.lanes.vain(1)]);
    // One that met an enemy, though it was gone again when the fleet turned back.
    facts({ out: 3, reach: 0 });
    store.division(2)!.faction = 2;
    facts({ out: 3, reach: 0 });
    store.division(2)!.faction = 1;
    facts({ out: 3, reach: 0 });
    expect(facts({ reach: 0 })).toEqual([S.lanes.lost(0, 4), S.lanes.vain(1)]);
    store.tick += 24;
    expect(facts({ reach: 0 })).toEqual([S.lanes.lost(0, 4)]);
    // Another watch starts from nothing.
    facts({ out: 3 });
    facts({});
    facts();
    expect(facts({ reach: 0 })).toEqual([S.lanes.lost(0, 4)]);
  });

  it("is told of once for each time it is kept from its watch, and not on joining", () => {
    const news = new FleetWatch();
    const told = (watch?: Partial<Watch>) => {
      store.fleets = [fleet(watch)];
      return news.observe(store).map(({ text, sea }) => [text, sea]);
    };
    expect(told({ outmatched: [4] })).toEqual([]);
    expect(told({ outmatched: [3, 4] })).toEqual([[S.lanes.toldOutmatched("1함대", "나루 먼바다"), 3]]);
    expect(told({ outmatched: [3, 4] })).toEqual([]);
    expect(told({ outmatched: [3] })).toEqual([]);
    expect(told({ outmatched: [3, 4] })).toEqual([]);
    expect(told({})).toEqual([]);
    store.tick += 24;
    expect(told({ outmatched: [3] })).toHaveLength(1);
    // Another soon after waits its turn, but is not lost.
    expect(told({ outmatched: [3, 4] })).toEqual([]);
    store.tick += 24;
    expect(told({ outmatched: [3, 4] })).toEqual([[S.lanes.toldOutmatched("1함대", "p5 앞바다"), 4]]);
    expect(told({ outmatched: [3, 4] })).toEqual([]);
    expect(told({ barred: true })).toEqual([[S.lanes.toldShutOut("1함대"), 2]]);
    const at = (sea: number) => [2, 3].forEach((id) => (store.division(id)!.province = sea));
    at(3);
    expect(told({ home: 3, resting: [2, 3] })).toEqual([]); // the staff may send it to another port yet
    expect(told({ home: 3, resting: [2, 3] })).toEqual([[S.lanes.toldSpent("1함대"), 3]]);
    expect(told({ home: 3, resting: [2, 3] })).toEqual([]);
    at(2);
    expect(told({ resting: [2, 3] })).toEqual([]);
    expect(told()).toEqual([]);
    // One that waits outside, but not one that has only just been beaten.
    store.tick += 24;
    at(3);
    expect(told({ resting: [3] })).toEqual([]);
    expect(told({})).toEqual([]);
    expect(told({ barred: true, resting: [3] })).toEqual([]);
    expect(told({ barred: true, resting: [3] })).toEqual([[S.lanes.toldOutside("3함", 0, placeName(store.static, 3)), 3]]); // and not that it cannot go home as well
    expect(told({ barred: true, resting: [3] })).toEqual([]);
    // Nor when all of it is beaten once more where it waits.
    store.tick += 24;
    for (const id of [2, 3]) store.division(id)!.retreating = true;
    expect(told({ barred: true, resting: [2, 3] })).toEqual([]);
    for (const id of [2, 3]) store.division(id)!.retreating = false;
    expect(told({})).toEqual([]);
    // One off a port of the player's rests there.
    store.tick += 24;
    at(2);
    expect(told({})).toEqual([]);
    for (let i = 0; i < 3; i++) expect(told({ home: 3, resting: [3] })).toEqual([]);
    // One that is home, where it does not mend, while the other rests off a port.
    store.tick += 24;
    store.division(3)!.province = 3;
    expect(told({ home: 3, resting: [2, 3] })).toEqual([]);
    expect(told({ home: 3, resting: [2, 3] })).toEqual([[S.lanes.toldStranded("3함", 0, "나루 먼바다"), 3]]);
    expect(told({ home: 3, resting: [2, 3] })).toEqual([]);
    store.division(3)!.province = 2;
    news.reset();
    expect(told({ home: 3, resting: [2, 3] })).toEqual([]);
  });

  describe("a fleet that an enemy keeps out", () => {
    const tells = () => {
      start([ship(2, 2), ship(3, 3)]);
      store.planned(create(StaffPlanSchema, {}));
      const news = new FleetWatch();
      const told = (watch: Partial<Watch>) => {
        store.fleets = [fleet(watch)];
        store.tick += 24;
        return news.observe(store).length;
      };
      told({});
      return told;
    };
    const go = (id: number, province: number, path: number[] = []) => Object.assign(store.division(id)!, { province, path });

    it("is told of once while a worn one starts for home and stops again, until it has been there or has mended", () => {
      const told = tells();
      const worn = { resting: [3] };
      expect([told(worn), told(worn), told(worn)]).toEqual([0, 1, 0]);
      for (let i = 0; i < 3; i++) {
        go(3, 3, [2]);
        expect(told(worn)).toBe(0);
        go(3, 3);
        expect([told(worn), told(worn)]).toEqual([0, 0]);
      }
      // It mends off its home, or is fit: the next time is another.
      for (const since of [() => { go(3, 2); return told(worn); }, () => told({})]) {
        expect(since()).toBe(0);
        go(3, 3);
        expect([told(worn), told(worn)]).toEqual([0, 1]);
      }
      // Another that waits there with it is news.
      go(3, 3, [2]);
      expect(told(worn)).toBe(0);
      go(2, 3);
      go(3, 3);
      expect([told({ resting: [2, 3] }), told({ resting: [2, 3] })]).toEqual([0, 1]);
    });

    it("is told of once while a part of it cannot join the rest", () => {
    const told = tells();
    go(3, 2);
    expect(told({})).toBe(0);
    go(3, 3);
    // Not while the fleet is out after an enemy.
    expect([told({ out: 3 }), told({ out: 3 })]).toEqual([0, 0]);
    expect([told({}), told({}), told({})]).toEqual([0, 1, 0]);
    go(3, 3, [2]);
    expect(told({})).toBe(0);
    go(3, 3);
    expect([told({}), told({})]).toEqual([0, 0]);
    go(3, 2);
    expect(told({})).toBe(0);
    go(3, 3);
    expect([told({}), told({})]).toEqual([0, 1]);
  });

  it("is told of once while the fit cannot get home, until one of them has", () => {
      const told = tells();
      go(2, 3);
      expect([told({ barred: true }), told({ barred: true })]).toEqual([1, 0]);
      expect([told({}), told({ barred: true })]).toEqual([0, 0]);
      go(2, 2);
      go(3, 2);
      expect(told({})).toBe(0);
      go(2, 3);
      go(3, 3);
      expect(told({ barred: true })).toBe(1);
    });
  });
});

describe("the enemies at sea that are in sight", () => {
  const enemy = (id: number, province: number, more: Troop = {}) => ship(id, province, { faction: 2, own: false, ...more });
  let enemies: EnemyShips;
  const begin = (divisions: Troop[]) => {
    start(divisions);
    enemies = new EnemyShips();
    return enemies.observe(store);
  };
  const after = (delta: MessageInitShape<typeof Delta>) => {
    next(delta);
    return enemies.observe(store);
  };

  it("can be gone after from the list, where most of them are", () => {
    begin([ship(1, 2), enemy(2, 4), enemy(3, 3), enemy(5, 3), enemy(6, 4, { retreating: true })]);
    expect(huntable(store, [1, 2, 3, 5, 6, 9])).toEqual({ prey: [2, 3, 5], sea: 3 });
    expect(huntable(store, [2, 3])).toEqual({ prey: [2, 3], sea: 3 });
    expect(huntable(store, [6, 9])).toEqual({ prey: [], sea: -1 });
  });

  it("are the warships and the divisions of others on the water, by nation", () => {
    const troops = { type: INFANTRY };
    expect(begin([ship(1, 2), enemy(2, 3), enemy(3, 3), enemy(4, 4, troops), enemy(5, 5, troops), enemy(6, 3, { faction: 3 })])).toMatchObject([
      { id: 1, faction: 2, ships: 2, divisions: 1, hidden: 0, province: 3 },
      { id: 2, faction: 3, ships: 1, divisions: 0, hidden: 0, province: 3 },
    ]);
    store.whole = true;
    expect(enemies.observe(store)).toEqual([]);
  });

  it("are remembered for a day where they were last seen, and not once they are ashore", () => {
    begin([enemy(1, 3), enemy(2, 4), enemy(3, 4, { type: INFANTRY })]);
    expect(after({ removed: [{ id: 2 }] })).toMatchObject([{ id: 1, ships: 1, divisions: 1, hidden: 1, province: 3 }]);
    expect(after({ divisions: [enemy(3, 5, { type: INFANTRY })] })).toMatchObject([{ id: 1, ships: 1, divisions: 0, hidden: 1 }]);
    expect(after({ removed: [{ id: 1 }] })).toMatchObject([{ id: 1, ships: 0, divisions: 0, hidden: 2, province: 3 }]);
    for (let i = 0; i < 22; i++) after({});
    expect(after({})).toMatchObject([{ id: 1, hidden: 1, province: 3 }]);
    expect(after({})).toEqual([]);
  });

  it("are one line where they are near each other, which stays the same as they move", () => {
    // A sea of nine in a row.
    begin([]);
    const st = store.static!;
    const sea = Array.from({ length: 9 }, (_, i) => 100 + i);
    const isSea = st.isSea.bind(st);
    st.isSea = (p) => sea.includes(p) || isSea(p);
    sea.forEach((p, i) => (st.lanes[p] = sea.filter((_, j) => Math.abs(i - j) === 1)));
    const at = (...where: number[]) => {
      store.divisions = where.map((i, id) => ({ ...store.divisions[0], id, faction: 2, type: SHIP, own: false, province: sea[i] }));
      store.tick++;
      return enemies.observe(store).map((g) => [g.id, g.units.map((u) => u.id)]);
    };
    expect(at(0, 0, 3, 8)).toEqual([[1, [0, 1, 2]], [2, [3]]]);
    // One that leaves the others is on its own, and one that comes to others is theirs.
    expect(at(0, 0, 4, 8)).toEqual([[1, [0, 1]], [2, [3]], [3, [2]]]);
    expect(at(1, 1, 4, 7)).toEqual([[1, [0, 1, 2]], [2, [3]]]);
    expect(at(5, 5, 5, 8)).toEqual([[1, [0, 1, 2, 3]]]);
  });

  it("come first where supplies of the player's go through, then by how near his land is, and those out of sight last", () => {
    const st = store.static!;
    begin([enemy(1, 4), enemy(2, 2, { faction: 3 })]);
    const all = () => enemies.observe(store).map((g) => [g, danger(store, store.static!, g, supplied(store))] as const).sort(byDanger);
    expect(st.isSea(4)).toBe(true);
    expect(all().map(([g, d]) => [g.faction, d])).toEqual([
      [3, { near: { land: 1, steps: 1 }, supply: false }],
      [2, { near: { land: 1, steps: 3 }, supply: false }],
    ]);
    const send = { id: 1, path: [1, 2, 3, 4, 5], left: 9_000n, moved: 1_000n, lost: 0n };
    after({ sends: [{ ...send, path: [4, 5] }] });
    expect(all().map(([g, d]) => [g.faction, d.supply])).toEqual([[2, true], [3, false]]);
    // A province away they can be there at any time; those two away are not at it.
    after({ divisions: [enemy(1, 3)] });
    expect(all().map(([g, d]) => [g.faction, d.supply])).toEqual([[2, true], [3, false]]);
    // A division takes nothing from supplies, and neither does what is not seen there.
    after({ divisions: [enemy(3, 3, { faction: 3, type: INFANTRY })], removed: [{ id: 1 }, { id: 2 }], sends: [send] });
    expect(all().map(([g, d]) => [g.faction, g.ships + g.divisions, d.supply])).toEqual([[3, 1, false], [2, 0, false]]);
  });
});

describe("news of the warships of the player's", () => {
  const enemy = (id: number, province: number, more: Troop = {}) => ship(id, province, { faction: 2, own: false, ...more });
  let watch: SeaWatch;
  /** Six more seas in a row after the one off the port (2): the last, 105, is six from there. */
  const begin = (divisions: Troop[], factory = 1) => {
    start(divisions);
    store.planned(create(StaffPlanSchema, {}));
    const st = store.static!;
    const isSea = st.isSea.bind(st);
    st.isSea = (p) => p >= 100 || isSea(p);
    st.lanes[2] = [1, 3, 100];
    for (let i = 0; i < 6; i++) st.lanes[100 + i] = [i ? 99 + i : 2, ...(i < 5 ? [101 + i] : [])];
    store.provinces[1].factory = factory;
    watch = new SeaWatch();
    return watch.observe(store);
  };
  const after = (delta: MessageInitShape<typeof Delta> = {}) => {
    store.delta(create(DeltaSchema, { tick: BigInt(++tick), ...delta }), create(StaffPlanSchema, {}));
    store.provinces[1].factory ||= 1;
    return watch.observe(store).filter((e) => e.kind === "bare" || (e.kind === "beaten" && !e.again));
  };
  const bare = [{ kind: "bare", ports: [1], guards: [0] }];

  it("tells of a port that counts as soon as the last warship that holds the sea off it is sent away", () => {
    expect(begin([ship(1, 2), ship(2, 104)])).toEqual([]);
    expect(after({ divisions: [ship(1, 2, { path: [100, 101, 102, 103, 104, 105] })] })).toEqual([]); // the other is five away
    expect(after({ divisions: [ship(2, 104, { path: [105] })] })).toEqual(bare);
    // Once, and not again soon however they come and go.
    expect(after({ divisions: [ship(2, 105)] })).toEqual([]);
    expect(after({ divisions: [ship(2, 105, { path: [104] })] })).toEqual([]);
    expect(after({ divisions: [ship(2, 104, { path: [105] })] })).toEqual([]);
    after({ divisions: [ship(2, 104)] });
    for (let i = 0; i < 240; i++) after();
    expect(after({ divisions: [ship(2, 104, { path: [105] })] })).toEqual(bare);
  });

  it("says how many divisions stand in such a port, and leads to one that has none", () => {
    // One that retreats does not hold it, nor does one next to it.
    begin([ship(1, 2), ours(3, 1), ours(4, 1), ours(5, 1, { retreating: true }), ours(6, 0)]);
    expect(after({ divisions: [ship(1, 2, { path: [100, 101, 102, 103, 104, 105] })] })).toEqual([{ kind: "bare", ports: [1], guards: [2] }]);
    const told = (ports: number[], guards: number[]) => {
      const [{ text, province }] = seaNotices([{ kind: "bare", ports, guards }], (p) => `P${p}`, String);
      return [text.split(" · ").slice(1).join(" · "), province];
    };
    expect(told([1], [2])).toEqual(["P1에 사단 2개가 있습니다", 1]);
    expect(told([1], [0])).toEqual(["P1에는 사단도 없습니다 · 군단에 전선(F)을 맡기세요", 1]);
    expect(told([1, 5], [1, 1])).toEqual(["항구마다 사단이 있습니다", 1]);
    expect(told([1, 5, 6], [2, 0, 0])).toEqual(["P5와 P6에는 사단도 없습니다 · 군단에 전선(F)을 맡기세요", 5]);
  });

  it("names both of two such ports, and does not say it twice when neither has any", () => {
    const names = ["런던", "카디프", "도버", "헐"];
    const said = (guards: number[]) => S.seaNews.bare(guards.map((divisions, i) => ({ name: names[i], divisions })));
    const gone = "앞바다를 지킬 성한 내 군함이 없습니다";
    const none = "사단도 없습니다 · 군단에 전선(F)을 맡기세요";
    expect(said([0, 0])).toBe(`런던과 카디프 ${gone} · 이 항구들에는 ${none}`);
    expect(said([1, 0])).toBe(`런던과 카디프 ${gone} · 카디프에는 ${none}`);
    expect(said([1, 0, 0])).toBe(`런던, 카디프 외 1곳 ${gone} · 카디프와 도버에는 ${none}`);
    expect(said([1, 0, 0, 0])).toBe(`런던, 카디프 외 2곳 ${gone} · 카디프, 도버 외 1곳에는 ${none}`);
  });

  it("does not tell of a port that none held, of one that does not count, nor of one that is lost", () => {
    begin([ship(1, 105)]);
    expect(after()).toEqual([]);
    begin([ship(1, 2)], 0);
    store.provinces[1].factory = 0;
    store.divisions = [];
    expect(watch.observe(store)).toEqual([]);
    begin([ship(1, 2)]);
    store.provinces[1].own = undefined;
    store.divisions = [];
    expect(watch.observe(store)).toEqual([]);
  });

  it("counts a fleet on watch as at home, and one that is worn out as gone", () => {
    begin([ship(1, 2)]);
    store.fleets = [{ number: 1, ships: [1], watch: { home: 2, reach: 9, out: 105, resting: [], outmatched: [], barred: false } }];
    store.divisions[0].path = [100, 105];
    expect(watch.observe(store)).toEqual([]);
    begin([ship(1, 2)]);
    expect(after({ divisions: [ship(1, 2, { org: 10 })] })).toEqual(bare);
    // Until the plan is there nobody knows where they go.
    begin([ship(1, 2)]);
    store.divisions = [];
    Object.defineProperty(store, "hasPlan", { value: false });
    expect(watch.observe(store)).toEqual([]);
  });

  it("tells that enemies were driven off once none is left there, with how many went down", () => {
    begin([ship(1, 3), enemy(2, 3), enemy(3, 3), enemy(4, 3)]);
    expect(after({ divisions: [enemy(2, 3, { retreating: true })] })).toEqual([]);
    expect(after({ removed: [{ id: 3, reason: RemoveReason.DESTROYED }] })).toEqual([]);
    const won = { kind: "beaten", nation: "crimson", ships: true, province: 3 };
    expect(after({ divisions: [enemy(4, 3, { retreating: true })] })).toEqual([{ ...won, count: 3, sunk: 1 }]);
    expect(after()).toEqual([]);
    expect(seaNotices([{ kind: "beaten", nation: "A", ships: true, count: 3, sunk: 1, province: 3 }], String, String)).toMatchObject([{ text: S.seaNews.beaten("A", true, 3, 1, "3"), urgent: false, province: 3 }]);
  });

  it("tells of divisions that were kept from landing as well", () => {
    begin([ship(1, 3), ours(2, 3, { faction: 2, own: false }), ours(3, 3, { faction: 2, own: false })]);
    expect(after({ divisions: [2, 3].map((id) => ours(id, 3, { faction: 2, own: false, retreating: true })) })).toEqual([
      { kind: "beaten", nation: "crimson", ships: false, count: 2, sunk: 0, province: 3 }]);
    expect(S.seaNews.beaten("A", false, 7, 2, "B")).toBe("A 사단 7개를 B에서 물리쳤습니다 · 2개는 가라앉음");
  });

  it("tells of divisions that met the player's warships and went home without being beaten", () => {
    const foe = (id: number, at: number, more: Troop = {}) => ours(id, at, { faction: 2, own: false, ...more });
    const turned = (divisions: Troop[]) => {
      store.delta(create(DeltaSchema, { tick: BigInt(++tick), divisions }), create(StaffPlanSchema, {}));
      return watch.observe(store).filter((e) => e.kind === "turned");
    };
    // 5 and 6 are theirs, 0 and 1 the player's.
    begin([ship(1, 3), foe(2, 3), foe(3, 3), foe(4, 4)]);
    turned([]);
    expect(turned([foe(2, 5), foe(4, 5)])).toEqual([]); // the other is still out there
    expect(turned([foe(3, 4)])).toEqual([]);
    expect(turned([foe(3, 5)])).toEqual([{ kind: "turned", nation: "crimson", count: 2, province: 3 }]);
    expect(turned([])).toEqual([]);
    // Out again and back within the day is not told anew, and one that is beaten then did not go home.
    turned([foe(3, 3)]);
    expect(turned([foe(3, 5)])).toEqual([]);
    begin([ship(1, 3), foe(2, 3), foe(3, 3)]);
    turned([]);
    turned([foe(2, 5)]);
    turned([foe(2, 4)]);
    turned([foe(2, 4, { retreating: true })]);
    expect(turned([foe(3, 5)])).toMatchObject([{ count: 1 }]);
    // Land that they take as they get there is not their own.
    begin([ship(1, 3), foe(2, 3)]);
    turned([]);
    store.delta(create(DeltaSchema, { tick: BigInt(++tick), divisions: [foe(2, 1)], provinces: [{ id: 1, controller: 2 }] }), create(StaffPlanSchema, {}));
    expect(watch.observe(store).filter((e) => e.kind === "turned")).toEqual([]);
    // Nor is it days later, or for one that joined since: the scenario gave it to the player.
    for (const again of [false, true]) {
      if (again) {
        begin([ship(1, 3), foe(3, 3)]);
        store.provinces[1].controller = 2;
        store.static!.provinces[1].startController = store.factionId;
      } else {
        turned([foe(3, 3)]);
        for (let i = 0; i < 100; i++) turned([]);
      }
      turned([]);
      expect(turned([foe(3, 1)])).toEqual([]);
    }
    // Not of those that land on the player's coast, or that were beaten.
    begin([ship(1, 3), foe(2, 3), foe(3, 3)]);
    turned([foe(3, 3, { retreating: true })]);
    expect(turned([foe(2, 1), foe(3, 5)])).toEqual([]);
    expect(seaNotices([{ kind: "turned", nation: "A", count: 7, province: 3 }], (p) => `P${p}`, String)).toMatchObject([
      { text: "A 사단 7개가 우리 땅에 내리지 못했습니다 · P3에서 내 군함과 마주친 뒤 제 땅에 내렸습니다", urgent: false, province: 3 }]);
  });

  describe("that neither chase nor escort", () => {
    const fights = (divisions: Troop[], plan: object = {}, removed: object[] = []) => {
      store.delta(create(DeltaSchema, { tick: BigInt(++tick), divisions, removed }), create(StaffPlanSchema, plan));
      return watch.observe(store).filter((e) => ["attacked", "routed", "dropped", "gaveIn", "arrived"].includes(e.kind));
    };
    const foe = { nation: "crimson", count: 1, others: false };
    const text = (news: SeaEvent[]) => seaNotices(news, (p) => `P${p}`, String).map((n) => n.text);

    it("are hit where they stand by an enemy that comes there: told once a day for each sea", () => {
      begin([ship(1, 3, { org: 900 }), ship(4, 3, { org: 900 }), enemy(2, 4)]);
      expect(fights([enemy(2, 3)])).toEqual([]); // it is here, and nothing is lost yet
      const news = fights([ship(1, 3, { org: 800 }), ship(4, 3, { org: 850 })]);
      expect(news).toEqual([{ kind: "attacked", ships: [1, 4], names: ["1함", "4함"], province: 3, foe, watched: "none", port: false }]);
      expect(text(news)).toEqual(["1함 외 1척 · P3로 들어온 crimson 군함 1척에 맞고 있습니다 · 피하려면 내 항구 앞바다로 우클릭하세요"]);
      expect(fights([ship(1, 3, { org: 700 })])).toEqual([]);
      for (let i = 0; i < 24; i++) expect(fights([])).toEqual([]);
      expect(fights([ship(1, 3, { org: 600 })])).toHaveLength(1);
      // Then it is beaten: that is told whatever was told before.
      const lost = fights([ship(1, 3, { org: 0, retreating: true, path: [2] })]);
      expect(lost).toEqual([{ kind: "routed", ships: [1], name: "1함", province: 3, foe, how: "stood", to: 2, watched: "none", port: true }]);
      expect(text(lost)).toEqual(["1함 · P3로 들어온 crimson 군함 1척에 져서 P2로 물러납니다"]);
      expect(fights([ship(1, 2, { org: 0 })])).toEqual([]);
    });

    it("are not sent to a port of the player's where they are off one", () => {
      begin([ship(1, 2, { org: 900 }), enemy(2, 3)]);
      fights([enemy(2, 2)]);
      expect(text(fights([ship(1, 2, { org: 800 })]))).toEqual(["1함 · P2로 들어온 crimson 군함 1척에 맞고 있습니다"]);
    });

    it("are told to be beaten in the very tick that an enemy comes in", () => {
      begin([ship(1, 3), enemy(2, 4)]);
      expect(fights([enemy(2, 3), ship(1, 3, { org: 0, retreating: true, path: [2] })])).toMatchObject([{ kind: "routed", how: "stood", foe }]);
    });

    it("know of the fight where they were sent to an enemy, and hear only that they lost", () => {
      begin([ship(1, 2, { path: [3] }), enemy(2, 3)]);
      expect(fights([ship(1, 3, { org: 900 })])).toEqual([{ kind: "arrived", ships: [1], name: "1함", province: 3 }]);
      expect(fights([ship(1, 3, { org: 800 })])).toEqual([]);
      const lost = fights([ship(1, 3, { org: 0, retreating: true, path: [2] })]);
      expect(lost).toMatchObject([{ kind: "routed", how: "went" }]);
      expect(text(lost)[0]).toBe("1함 · P3에서 crimson 군함 1척에 져서 P2로 물러납니다");
      const same = seaNotices(lost, () => "P3", String);
      expect(same[0].text).toBe("1함 · P3에서 crimson 군함 1척에 져서 옆 바다로 물러납니다");
      // Where it falls back to a sea without a port of the player's, it is told how to mend.
      begin([ship(1, 3), enemy(2, 3)]);
      expect(text(fights([ship(1, 3, { org: 0, retreating: true, path: [4] })]))[0]).toContain("P4로 물러납니다 · 고치려면 내 항구 앞바다로 우클릭하세요");
      // One that was met on its way did not stand there either.
      begin([ship(1, 3, { path: [4] }), enemy(2, 4)]);
      fights([enemy(2, 3)]);
      expect(fights([ship(1, 3, { org: 0, retreating: true, path: [2] })])).toMatchObject([{ kind: "routed", how: "went" }]);
      // One that wears for another reason is in no fight.
      begin([ship(1, 3, { org: 900 }), enemy(2, 4)]);
      expect(fights([ship(1, 3, { org: 800 })])).toEqual([]);
    });

    it("of a fleet on watch are said to have gone out for it, or to be hit at home", () => {
      const watched = (home: number, divisions: Troop[], out?: number) => fights(divisions, { fleets: [{ number: 1, ships: [1], watch: { home, reach: 3, out } }] });
      begin([ship(1, 3), enemy(2, 4)]);
      watched(2, [enemy(2, 3)], 3);
      expect(watched(2, [ship(1, 3, { org: 5 })], 3)).toEqual([]); // it went out to fight
      const lost = watched(2, [ship(1, 3, { org: 0, retreating: true, path: [2] })]);
      expect(lost).toMatchObject([{ kind: "routed", how: "out", watched: "all" }]);
      expect(text(lost)[0]).toBe("1함 · 지키러 나선 P3에서 crimson 군함 1척에 져서 P2로 물러납니다 · 적을 피해 쉬고 나서 지키던 자리로 돌아갑니다");
      // Nor is it any other on the way back, whether or not it was worn before.
      begin([ship(1, 3), enemy(2, 4)]);
      watched(2, [], 4);
      watched(2, [ship(1, 3, { org: 90, path: [2] })]);
      watched(2, [enemy(2, 3)]);
      expect(watched(2, [ship(1, 3, { org: 0, retreating: true, path: [4] })])).toMatchObject([{ kind: "routed", how: "out" }]);
      // But not one that the player has sent on.
      begin([ship(1, 3), enemy(2, 4)]);
      watched(2, [], 4);
      watched(5, [ship(1, 3, { path: [4, 5] })]);
      watched(5, [enemy(2, 3)]);
      expect(watched(5, [ship(1, 3, { org: 0, retreating: true, path: [4] })])[0]).not.toMatchObject({ how: "out" });
      begin([ship(1, 3), enemy(2, 3)]);
      watched(2, [], 4);
      expect(watched(5, [ship(1, 3, { org: 0, retreating: true, path: [4] })])[0]).not.toMatchObject({ how: "out" });
      begin([ship(1, 3), enemy(2, 5)]);
      // Beaten again where it waits then, it is hit there.
      watched(2, [ship(1, 4), enemy(2, 3)]);
      watched(2, [enemy(2, 4)]);
      expect(watched(2, [ship(1, 4, { org: 0, retreating: true, path: [3] })])).toMatchObject([{ kind: "routed", how: "stood" }]);
      // One that waits away from home, and has gone out to nobody, is hit where it stands.
      begin([ship(1, 3), enemy(2, 4)]);
      watched(2, [enemy(2, 3)]);
      expect(watched(2, [ship(1, 3, { org: 5 })])).toMatchObject([{ kind: "attacked", watched: "all" }]);
      expect(watched(2, [ship(1, 3, { org: 0, retreating: true, path: [2] })])).toMatchObject([{ kind: "routed", how: "stood" }]);
      // So is one that stays at home while others of its fleet are out.
      begin([ship(1, 2), enemy(2, 3)]);
      watched(2, [enemy(2, 2)], 4);
      expect(watched(2, [ship(1, 2, { org: 5 })], 4)).toMatchObject([{ kind: "attacked" }]);
      begin([ship(1, 3), enemy(2, 4)]);
      watched(3, [enemy(2, 3)]);
      expect(text(watched(3, [ship(1, 3, { org: 5 })]))[0]).toContain("지면 물러나 쉬었다가 돌아옵니다");
    });

    it("are not told of twice where a chase or a convoy has its own news", () => {
      const chase = { chases: [{ ships: [1], prey: [2], at: 3 }] };
      begin([ship(1, 3), enemy(2, 4)]);
      fights([enemy(2, 3)], chase);
      expect(fights([ship(1, 3, { org: 5 })], chase)).toEqual([]);
      expect(fights([ship(1, 3, { org: 0, retreating: true, path: [2] })])).toMatchObject([{ kind: "gaveIn" }]);
    });

    it("are told of where they are beaten as they leave a chase or a convoy for another order", () => {
      const beaten = ship(1, 3, { org: 0, retreating: true, path: [2] });
      begin([ship(1, 3), ship(4, 3), enemy(2, 3)]);
      fights([], { chases: [{ ships: [1, 4], prey: [2], at: 3 }] });
      expect(fights([beaten])).toMatchObject([{ kind: "routed", ships: [1] }]);
      const escort = { escorts: [{ ships: [1, 4], troops: [5], waters: 2, to: 1, sailing: true }] };
      for (const [reason, times] of [[BrokenEscort_Reason.SENT_AWAY, 1], [BrokenEscort_Reason.WORN, 0]]) {
        begin([ship(1, 3), ship(4, 3), ours(5, 3), enemy(2, 3)]);
        fights([], escort);
        expect(fights([beaten], { brokenEscorts: [{ troops: [5], reason }] }).filter((e) => e.kind === "routed")).toHaveLength(times);
      }
      // It is no news of its own while the others go on.
      begin([ship(1, 3), ship(4, 3), enemy(2, 3)]);
      fights([], { chases: [{ ships: [1, 4], prey: [2], at: 3 }] });
      expect(fights([beaten], { chases: [{ ships: [4], prey: [2], at: 3 }] })).toMatchObject([{ kind: "dropped" }]);
    });

    it("are not said to be hit where they were beaten, or have won, by the time it is told", () => {
      begin([ship(1, 3, { org: 900 }), ship(4, 3, { org: 900 }), enemy(2, 4)]);
      fights([enemy(2, 3)]);
      const hit = fights([ship(1, 3, { org: 800 }), ship(4, 3, { org: 800 })]);
      const lost = fights([ship(1, 3, { org: 0, retreating: true, path: [2] })]);
      const told = text([...hit, ...lost]);
      expect(told).toHaveLength(2);
      expect(told[0]).toMatch(/^4함 · P3로 들어온/);
      const won: SeaEvent = { kind: "beaten", nation: "A", ships: true, count: 1, sunk: 0, province: 3 };
      expect(text([...hit, won])).toHaveLength(1);
      expect(text([won, ...hit])).toHaveLength(2);
      // Nor where that is no news, since the same were beaten not long ago.
      expect(text([...hit, { ...won, again: true }])).toEqual([]);
      expect(text([...hit, { ...won, province: 4 }])).toHaveLength(2);
    });

    it("name who was beaten together with them", () => {
      begin([ship(1, 3), enemy(2, 4)]);
      fights([enemy(2, 3)]);
      expect(fights([enemy(2, 3, { retreating: true }), ship(1, 3, { org: 0, retreating: true, path: [2] })])).toMatchObject([{ kind: "routed", how: "stood", foe }]);
      // It is hit no more by one that falls back.
      begin([ship(1, 3, { org: 900 }), enemy(2, 4)]);
      fights([enemy(2, 3)]);
      expect(fights([enemy(2, 3, { retreating: true }), ship(1, 3, { org: 800 })])).toEqual([]);
    });

    it("are where the player sent them, though they went with a convoy till then", () => {
      const escort = { escorts: [{ ships: [1], troops: [5], waters: 2, to: 1, sailing: true }] };
      begin([ship(1, 2), ours(5, 2, { path: [3, 1] })]);
      fights([], escort);
      watch.sent([1]);
      fights([], escort); // it is not on its way yet
      fights([ship(1, 2, { path: [3] })]);
      expect(fights([ship(1, 3)])).toMatchObject([{ kind: "arrived" }]);
      // An order that came to nothing is forgotten by the time that the convoy breaks.
      begin([ship(1, 2, { path: [3] }), ours(5, 2, { path: [3, 1] })]);
      fights([], escort);
      watch.sent([1]);
      for (let i = 0; i < 8; i++) fights([], escort);
      fights([]);
      expect(fights([ship(1, 3)])).toEqual([]);
    });

    it("name whom they can: the nation with the most there, or nobody", () => {
      begin([ship(1, 3), enemy(2, 4), enemy(3, 4), enemy(4, 4, { faction: 3 })]);
      expect(fights([enemy(2, 3), enemy(3, 3), enemy(4, 3, { faction: 3 }), ship(1, 3, { org: 0, retreating: true, path: [2] })])).toMatchObject([{ foe: { nation: "crimson", count: 2, others: true } }]);
      const said = (foe: { nation: string; count: number; others: boolean }) => S.seaNews.routed("A", 1, "B", foe, "went", "", "none");
      expect(said({ nation: "C", count: 2, others: true })).toBe("A · B에서 C 등의 군함에 져서 물러납니다 · 고치려면 내 항구 앞바다로 우클릭하세요");
      expect(said({ nation: "", count: 0, others: false })).toContain("B에서 적 군함에 져서");
    });

    it("did not get where a convoy that broke led them", () => {
      for (const broken of [true, false]) {
        begin([ship(1, 2, { path: [3] }), ours(5, 2, { path: [3, 1] })]);
        fights([], broken ? { escorts: [{ ships: [1], troops: [5], waters: 2, to: 1, sailing: true }] } : {});
        expect(fights([ship(1, 3)])).toHaveLength(broken ? 0 : 1);
      }
    });
  });

  it("tells that an enemy was driven off in the very tick that it came in, once for one that tries again and again", () => {
    begin([ship(1, 3), enemy(2, 4)]);
    const comes = () => {
      after({ divisions: [enemy(2, 4)] });
      return after({ divisions: [enemy(2, 3, { retreating: true })] });
    };
    expect(comes()).toEqual([{ kind: "beaten", nation: "crimson", ships: true, count: 1, sunk: 0, province: 3 }]);
    for (let i = 0; i < 4; i++) {
      for (let j = 0; j < 12; j++) after();
      expect(comes()).toEqual([]);
    }
    // Nor when it was there for a while, unless it goes down.
    after({ divisions: [enemy(2, 3), ship(1, 3)] });
    expect(after({ divisions: [enemy(2, 3, { retreating: true })] })).toEqual([]);
    after({ divisions: [enemy(2, 3)] });
    expect(after({ removed: [{ id: 2, reason: RemoveReason.DESTROYED }] })).toMatchObject([{ count: 1, sunk: 1 }]);
    begin([ship(1, 3), enemy(2, 4)]);
    expect(comes()).toHaveLength(1);
    for (let i = 0; i < 100; i++) after();
    expect(comes()).toHaveLength(1);
  });

  it("counts all that were beaten together, and each landing that was kept off", () => {
    const back = (id: number) => enemy(id, 3, { retreating: true });
    begin([ship(1, 3), enemy(2, 3), enemy(6, 4)]);
    expect(after({ divisions: [back(2)] })).toMatchObject([{ count: 1 }]);
    after({ divisions: [enemy(2, 3), enemy(6, 3)] });
    expect(after({ divisions: [back(2), back(6)] })).toMatchObject([{ count: 2 }]);
    // Not told, since the player's left: then it is news the next time.
    begin([ship(1, 3), enemy(2, 3), enemy(6, 3)]);
    expect(after({ divisions: [back(2)] })).toEqual([]);
    expect(after({ divisions: [ship(1, 4)] })).toEqual([]);
    after({ divisions: [enemy(2, 3), enemy(6, 5), ship(1, 3)] });
    expect(after({ divisions: [back(2)] })).toMatchObject([{ count: 1 }]);
    const troop = (more: Troop = {}) => ours(7, 3, { faction: 2, own: false, ...more });
    begin([ship(1, 3), troop()]);
    for (let i = 0; i < 2; i++) {
      expect(after({ divisions: [troop({ retreating: true })] })).toMatchObject([{ ships: false, count: 1 }]);
      after({ divisions: [troop()] });
    }
  });

  it("does not claim those that sailed on, went out of sight, or beat the player's", () => {
    begin([ship(1, 3), enemy(2, 3)]);
    expect(after({ divisions: [enemy(2, 4)] })).toEqual([]);
    begin([ship(1, 3), enemy(2, 3)]);
    expect(after({ removed: [{ id: 2 }] })).toEqual([]);
    begin([ship(1, 3), enemy(2, 3), enemy(3, 3)]);
    after({ divisions: [enemy(2, 3, { retreating: true })] });
    expect(after({ divisions: [ship(1, 3, { retreating: true, org: 0 })] }).filter((e) => e.kind === "beaten")).toEqual([]);
    begin([ship(1, 3), enemy(2, 4)]);
    expect(after({ divisions: [enemy(2, 4, { retreating: true })] })).toEqual([]); // others beat it
  });
});

describe("the same warships beaten again and again", () => {
  it("are one story with the times counted, that comes up again after some days", () => {
    const repeats = new Repeats();
    const tell = (tick: number, ships = [1], what = "routed") => repeats.tell(what, ships, tick);
    const { story } = tell(0);
    expect(tell(10)).toEqual({ story, times: 2, again: false });
    expect(tell(71, [1, 2])).toEqual({ story, times: 3, again: false });
    expect(tell(72, [2])).toEqual({ story, times: 4, again: true });
    expect(tell(80, [2])).toMatchObject({ times: 5, again: false });
    // Others, something else, and after a long time are another story.
    for (const other of [tell(81, [3]), tell(81, [2], "attacked"), tell(400, [2])]) {
      expect(other).toMatchObject({ times: 1, again: true });
      expect(other.story).not.toBe(story);
    }
  });

  it("are told of as what can repeat itself, with who it is", () => {
    const foe = { nation: "A", count: 1, others: false };
    const routed: SeaEvent = { kind: "routed", ships: [7], name: "S7", province: 3, foe, how: "out", to: 4, watched: "all", port: false };
    expect(seaNotices([routed], String, String)).toMatchObject([{ repeats: "routed", divisions: [7] }]);
  });

  it("supplies lost are short over the map, and the list says what can be done", () => {
    const sunk: SeaEvent = { kind: "sunk", story: 1, again: true, amount: 125, days: 7, province: 3, seas: 5, ports: [5], seen: 0, advice: "all" };
    const [{ text, short }] = seaNotices([sunk], (p) => `P${p}`, String);
    expect(short).toBe('바다에서 잃은 보급 7일째, 모두 125 · P3 외 4곳 · 할 일은 "지난 알림"에');
    expect(text).toContain("바닷길 막기");
  });
});

describe("the particle after a name", () => {
  it("goes by how the name is read to its end", () => {
    const names = ["앞바다", "서울", "부산", "눔토 북서 2", "섬 1", "섬 3", "사단 10", "브레스트(피니스테르)", "부산 (항구)", "1사단"];
    expect(names.map(toward)).toEqual(["앞바다로", "서울로", "부산으로", "눔토 북서 2로", "섬 1로", "섬 3으로", "사단 10으로", "브레스트(피니스테르)로", "부산 (항구)으로", "1사단으로"]);
    expect(names.map(subject)).toEqual(["앞바다가", "서울이", "부산이", "눔토 북서 2가", "섬 1이", "섬 3이", "사단 10이", "브레스트(피니스테르)가", "부산 (항구)이", "1사단이"]);
  });

  it("is left open where that is not known", () => {
    expect(["Brest", "", "(Brest)"].map(toward)).toEqual(["Brest(으)로", "(으)로", "(Brest)(으)로"]);
    expect(subject("Brest")).toBe("Brest이(가)");
  });

  it("agrees with the count of divisions", () => {
    expect(S.seaNews.driven(S.seaNews.several("1사단", 2))).toContain(`${S.seaNews.several("1사단", 2)}이 바다로`);
  });
});
