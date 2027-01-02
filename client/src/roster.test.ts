import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Halt, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, Lack, Wait } from "./gen/sandtable/v1/staff_pb";
import { choose, doing, sections } from "./roster";
import { type Army, type Division, Store, StaticInfo } from "./store";

// Ours are 0 and 1, the enemy's is 2.
const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }],
  provinces: [{ terrain: 0 }, { terrain: 0 }, { terrain: 0 }],
  edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }],
  unitTypes: [{ key: "infantry", maxStrength: 100, maxOrg: 60 }, { key: "armor", maxStrength: 100, maxOrg: 60 }],
}));

const army = (id: number, more: Partial<Army> = {}): Army => ({
  id, name: `${id}`, commander: 0, founded: 0, place: id, queue: [], orderIds: [], lastOrderId: 0n, running: false, wait: Wait.UNSPECIFIED,
  field: false, dissolved: false, parent: 0, waypoints: [], pins: [], sectors: [], due: [], sweepLost: false, gathered: false, resumes: false,
  endedOrder: 0n, ending: Ending.UNSPECIFIED, ...more,
});

const division = (id: number, more: Partial<Division> = {}): Division => ({
  id, faction: 1, type: 0, name: `제${id}보병사단`, province: 0, strength: 100, org: 60, retreating: false, own: true,
  path: [], waypoints: [], progress: 0, lack: 0, received: 0, raided: false, army: 1, post: -1, landing: false, uncalled: false, unguarded: false,
  halt: Halt.UNSPECIFIED, enteredFrom: -1, walk: { path: [], progress: 0, halt: Halt.UNSPECIFIED }, ...more,
});

function makeStore(divisions: Division[], armies: Army[] = [army(1), army(2), army(3)]) {
  const store = new Store();
  store.static = st;
  store.factionId = 1;
  store.provinces = [1, 1, 2].map((controller) => ({ controller, visible: true, inBattle: false, factory: 0, hub: 0 }));
  store.armies = armies;
  store.divisions = divisions;
  return store;
}

const ids = (store: Store, chosen: number[]) => sections(store, chosen).map((s) => [s.corps, s.divisions.map((d) => d.id)]);

describe("sections", () => {
  it("puts divisions of a type together and orders them by the number in their name", () => {
    const store = makeStore([
      division(1, { name: "제10보병사단" }), division(2, { name: "제1기갑사단", type: 1 }), division(3, { name: "제9보병사단" }),
      division(4, { name: "제2보병사단" }), division(5, { name: "근위사단" }), division(6, { army: 2 }), division(7, { own: false, army: 0 }),
    ]);
    expect(ids(store, [1])).toEqual([[1, [4, 3, 1, 5, 2]]]);
  });

  it("lists a field army corps by corps, and the corps picked together", () => {
    const store = makeStore(
      [division(1), division(2, { army: 2 }), division(3, { army: 3 })],
      [army(1, { parent: 4 }), army(2), army(3, { parent: 4 }), army(4, { field: true })],
    );
    expect(ids(store, [4])).toEqual([[1, [1]], [3, [3]]]);
    expect(ids(store, [2, 1])).toEqual([[1, [1]], [2, [2]]]);
  });

  it("lists those in no corps only if there are any, but a corps also when it is empty", () => {
    expect(ids(makeStore([division(1), division(2, { army: 0 })]), [0])).toEqual([[0, [2]]]);
    expect(ids(makeStore([division(1)]), [0])).toEqual([]);
    expect(ids(makeStore([division(1)]), [2])).toEqual([[2, []]]);
    expect(ids(makeStore([division(1)]), [])).toEqual([]);
  });

  it("takes a division out as soon as it is ordered into another corps, and back in if that is refused", () => {
    const store = makeStore([division(1), division(2)]);
    store.plans.sent(1, { case: "assignDivisions", value: { divisionIds: [2], armyId: 3, newCorps: false } });
    expect(ids(store, [1, 3])).toEqual([[1, [1]], [3, [2]]]);
    store.plans.rejected(1);
    expect(ids(store, [1])).toEqual([[1, [1, 2]]]);
  });
});

describe("doing", () => {
  const of = (more: Partial<Division>) => {
    const d = division(1, more);
    return doing(makeStore([d]), d);
  };

  it("names the one thing that matters most", () => {
    expect(of({})).toEqual({ what: "holding", direct: false });
    expect(of({ org: 30 }).what).toBe("recovering");
    expect(of({ strength: 50 }).what).toBe("recovering");
    expect(of({ org: 30, lack: Lack.CUT }).what).toBe("stranded");
    expect(of({ lack: Lack.CUT }).what).toBe("stranded"); // whole as it is
    expect(of({ org: 30, path: [1], post: 1 })).toEqual({ what: "moving", direct: false });
    expect(of({ org: 10, path: [2], post: 2, halt: Halt.ORGANIZATION }).what).toBe("recovering"); // waits at the border
    expect(of({ org: 30, path: [2], halt: Halt.OPPOSED })).toEqual({ what: "blocked", direct: true });
    expect(of({ path: [2], post: 2, halt: Halt.OPPOSED })).toEqual({ what: "blocked", direct: false });
    expect(of({ path: [2], halt: 99 as Halt }).what).toBe("holding"); // a reason of a later server: no march either
    expect(of({ province: 2, path: [1], enteredFrom: 1, retreating: true, halt: Halt.OPPOSED }).what).toBe("retreating");
    expect(of({ province: 2, path: [1], enteredFrom: 1, retreating: true })).toEqual({ what: "retreating", direct: false });
    expect(of({ province: 2, enteredFrom: 1, post: 2, org: 30 })).toEqual({ what: "fighting", direct: false });
    const d = division(1);
    const store = makeStore([d]);
    store.provinces[0].inBattle = true;
    expect(doing(store, d).what).toBe("fighting");
    Object.assign(d, { path: [2], halt: Halt.OPPOSED });
    expect(doing(store, d).what).toBe("fighting");
  });

  it("tells an order of the player's own from those of the corps", () => {
    expect(of({ path: [1] }).direct).toBe(true);
    expect(of({ province: 2, enteredFrom: 1 }).direct).toBe(true);
    expect(of({ path: [1], army: 0 }).direct).toBe(false); // it has no corps to set it apart from
    expect(of({ path: [1], landing: true }).direct).toBe(false); // taken back at sea: only on its way ashore
    // Pulling out of a battle, as it does when its corps is stopped.
    expect(of({ province: 2, enteredFrom: 1, path: [1] })).toEqual({ what: "fighting", direct: false });
  });
});

describe("choose", () => {
  const order = [5, 3, 8, 1, 9];
  const pick = (selected: number[], anchor: number, id: number, add = false, range = false) =>
    choose(order, new Set(selected), anchor, id, { add, range });

  it("takes one alone, or one more or less with Ctrl", () => {
    expect(pick([5, 3], 3, 8)).toEqual([8]);
    expect(pick([5], 5, 8, true)).toEqual([5, 8]);
    expect(pick([5, 8], 8, 5, true)).toEqual([8]);
  });

  it("takes all up to there with Shift, either way", () => {
    expect(pick([3], 3, 1, false, true)).toEqual([3, 8, 1]);
    expect(pick([1], 1, 5, false, true)).toEqual([5, 3, 8, 1]);
    expect(pick([9, 5], 5, 8, true, true)).toEqual([9, 5, 3, 8]);
    expect(pick([], 77, 8, false, true)).toEqual([8]); // the last one clicked has left the list
  });
});
