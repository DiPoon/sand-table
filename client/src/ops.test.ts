import { readFileSync } from "node:fs";
import { join } from "node:path";
import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ArmyViewSchema, CommandSchema, DeltaSchema, SnapshotSchema, WelcomeSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, MissionKind, TaskKind, Wait } from "./gen/sandtable/v1/staff_pb";
import { assignable, blocked, covers, frontSize, independent, LED_IN_FULL, orderCommand, orderMarkers, restOfCoast, shared, sharers, startable, stoppable, stopsOf, Stroke, unmanned } from "./ops";
import type { Staff } from "./staff";
import { type Army, type Mission, type Division, Store, StaticInfo, type Task } from "./store";
import { waitLabel } from "./strings";
import { designatorOf, gridEdges, mapOf } from "./testkit";

// Columns 0–1 are ours. Province 3 is unclaimed land, 9 is water.
//   0  1 | 2  3  4  5
//   6  7 | 8  ~ 10 11
const control = [1, 1, 2, 0, 3, 3, 1, 1, 2, 0, 3, 3];
const map = mapOf({
  terrains: [{ passable: true, moveCost: 1000n }, { passable: false }],
  provinces: control.map((_, i) => ({ terrain: i === 9 ? 1 : 0 })),
  edges: gridEdges(6, 2),
  factions: [{ key: "a" }, { key: "b" }, { key: "c" }],
  maxQueued: 3,
});
const st = new StaticInfo(map);
const designator = await designatorOf(map);
const designate = (task: Task) => designator.designate(control.map((controller) => ({ controller, factory: 0, hub: 0 })), 1, task)!;
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });
const destroy = (seed: number): Task => ({ kind: TaskKind.DESTROY, provinces: [seed] });
const front: Task = { kind: TaskKind.FRONT, provinces: [1] };
const armyId = 1;

function draw(stroke: Stroke, ...path: number[]) {
  for (const p of path) stroke.add(p);
  return stroke.task();
}

function makeStore() {
  const store = new Store();
  store.static = st;
  store.designator.setMap(map);
  store.designator.use((designator as unknown as { staff: Staff }).staff); // it has this map
  store.factionId = 1;
  store.provinces = control.map((controller) => ({ controller, visible: true, inBattle: false, factory: 0, hub: 0 }));
  return store;
}

function corps(...tasks: Task[]): Army {
  return {
    id: armyId, name: "A", commander: 1, founded: 0, place: 1, running: false, wait: Wait.UNSPECIFIED,
    field: false, dissolved: false, parent: 0, waypoints: [], pins: [], sectors: [], due: [], sweepLost: false, gathered: false, resumes: false,
    endedOrder: 0n, ending: Ending.UNSPECIFIED,
    queue: tasks.map((t) => designate(t)),
    orderIds: tasks.map((_, i) => BigInt(i + 1)), lastOrderId: BigInt(tasks.length),
  };
}

function click(army: Army, task: Task, orderId?: bigint) {
  return orderCommand(army, task, orderId);
}

describe("occupation brush", () => {
  it("accepts disconnected land of any faction and ignores off-map samples, repeats and water", () => {
    expect(draw(new Stroke(st, false, 1), 7, 8, 9, -1, 10, 8, 3)).toEqual(occupy(3, 7, 8, 10));
  });

  it("grows in graph steps, never reaching 10 through water 9", () => {
    expect(draw(new Stroke(st, false, 2), 8)).toEqual(occupy(2, 7, 8));
    expect(draw(new Stroke(st, false, 3), 8)).toEqual(occupy(1, 2, 3, 6, 7, 8));
  });

  it("erases exactly the footprint without changing the original list or previous result", () => {
    const initial = [1, 2, 7, 8, 10];
    const stroke = new Stroke(st, true, 2, initial);
    const first = draw(stroke, 8);
    expect(draw(stroke, 10, 1)).toEqual(occupy());
    expect(first).toEqual(occupy(1, 10));
    expect(initial).toEqual([1, 2, 7, 8, 10]);
  });

  it("turns into the eraser and back on the way, from the next province on", () => {
    const stroke = new Stroke(st, false, 1);
    draw(stroke, 0, 1, 2);
    stroke.take(true, 1);
    // The pointer still lies on 2, and goes back over what was painted.
    expect(draw(stroke, 2)).toEqual(occupy(0, 1, 2));
    expect(draw(stroke, 1)).toEqual(occupy(0, 2));
    expect(draw(stroke, 2, 8)).toEqual(occupy(0));
    stroke.take(false, 1);
    expect(draw(stroke, 8)).toEqual(occupy(0));
    expect(draw(stroke, 2, 1)).toEqual(occupy(0, 1, 2));
  });

  it("grows on the way", () => {
    const stroke = new Stroke(st, false, 1);
    draw(stroke, 6);
    stroke.take(false, 2);
    expect(draw(stroke, 7)).toEqual(occupy(1, 6, 7, 8));
  });
});

describe("overlapping mission markers", () => {
  it("separates two destroys of the same land and preserves queue positions", () => {
    const queue = [8, 2].map((p) => designate({ kind: TaskKind.DESTROY, provinces: [p] }));
    const province = queue[0].targets[queue[0].targets.length >> 1];
    queue.splice(1, 0, { kind: MissionKind.BREACHED, borders: [], territory: [], targets: [], nations: [], everyone: false, ports: [], coast: [], shore: false });
    expect(orderMarkers(queue)).toEqual([
      { province, index: 0, offset: -12 },
      { province, index: 2, offset: 12 },
    ]);
    expect(orderMarkers(queue, 0)).toEqual([{ province, index: 2, offset: 0 }]);
  });
});

describe("provinces of a front where nobody stands", () => {
  const at = (province: number, army: number) => ({ own: true, retreating: false, province, army }) as Division;
  /** Corps 1 and 2 hold the same border, provinces 1 and 7; corps 4 and 5 belong to field army 3, which holds it too. */
  function shared() {
    const store = makeStore();
    const holding = (id: number) => ({ ...corps(front), id, running: true });
    const [one, two] = [holding(1), holding(2)];
    const field = { ...holding(3), field: true, sectors: [{ province: 1, corps: 4 }, { province: 7, corps: 5 }] };
    const member = (id: number) => ({ ...corps(), id, parent: 3 });
    store.armies = [one, two, field, member(4), member(5)];
    return { store, one, two, field };
  }

  it("counts those of every front that holds the province, so that all show the same gaps", () => {
    const { store, one, two, field } = shared();
    store.divisions = [at(1, 2)];
    for (const army of [one, two, field]) expect(unmanned(store, army)).toEqual(new Set([7]));
    store.divisions = [at(1, 4)];
    for (const army of [one, two, field]) expect(unmanned(store, army)).toEqual(new Set([7]));
    // On its way through the sector of another corps of the field army: none of them counts it.
    store.divisions = [at(7, 4)];
    for (const army of [one, two, field]) expect(unmanned(store, army)).toEqual(new Set([1, 7]));
  });

  it("counts a port that divisions are set aside for, and no other", () => {
    const { store, one } = shared();
    one.queue = [{ ...one.queue[0], ports: [3, 4], coast: [5] }];
    one.due = [3];
    expect(unmanned(store, one)).toEqual(new Set([1, 7, 3]));
    expect(restOfCoast(store, one)).toEqual([0, 2]);
    store.divisions = [at(3, 1)];
    expect(unmanned(store, one)).toEqual(new Set([1, 7]));
  });

  it("does not count those who are only passing, retreating, or holding something else", () => {
    const { store, one, two } = shared();
    store.divisions = [at(1, 0), { ...at(7, 2), retreating: true }];
    expect(unmanned(store, one)).toEqual(new Set([1, 7]));
    store.divisions = [at(1, 2)];
    two.running = false;
    expect(unmanned(store, one)).toEqual(new Set([1, 7]));
    two.running = true;
    two.queue = [designate(occupy(1, 7))];
    expect(unmanned(store, one)).toEqual(new Set([1, 7]));
  });
});

describe("order identity across ticks and reconnects", () => {
  it.each([Wait.UNSPECIFIED, Wait.FAILED])("moves an edit with its mission after the predecessor leaves (%i)", (wait) => {
    const { plans } = makeStore();
    const before = corps(front, front, occupy(3));
    const after = { ...before, orderIds: [2n, 3n], queue: before.queue.slice(1), wait };
    const cmd = click(before, destroy(8), before.orderIds[1]);
    expect(cmd).toMatchObject({ case: "replaceOrder", value: { orderId: 2n } });
    plans.sent(1, cmd);
    expect(plans.orders(before).queue[1].kind).toBe(MissionKind.MAINLAND);
    expect(plans.orders(after)).toMatchObject({
      orderIds: [2n, 3n], lastOrderId: 3n, queue: [{ kind: MissionKind.MAINLAND }, before.queue[2]], wait,
    });
  });

  it("never applies a deleted order's edit to a successor or appends it into an empty queue", () => {
    const { plans } = makeStore();
    const before = corps(front, front);
    plans.sent(1, click(before, destroy(8), before.orderIds[0]));
    for (const next of [corps(), corps(front), corps(front, occupy(3))]) {
      const after = { ...next, orderIds: next.orderIds.map((id) => id + 1n), lastOrderId: 3n };
      expect(plans.orders(after)).toEqual(after);
    }
  });

  it("keeps predicted IDs exact through consecutive strokes, rejected inserts and cancellation", () => {
    const { plans } = makeStore();
    const start = 2n ** 63n + 1n;
    const army = { ...corps(), lastOrderId: start };
    plans.sent(1, click(army, front));
    const area = click(plans.orders(army), occupy(2));
    plans.sent(2, area);
    const id = area.value.orderId;
    expect(id).toBe(start + 2n);
    plans.sent(3, click(plans.orders(army), occupy(2, 3), id));
    plans.sent(4, click(plans.orders(army), occupy(3), id));
    expect(plans.orders(army)).toMatchObject({
      orderIds: [start + 1n, id], lastOrderId: id, queue: [{ kind: MissionKind.FRONT }, { targets: [3] }],
    });
    plans.rejected(1);
    expect(plans.orders(army)).toEqual(army); // insertion 2 and edits 3, 4 cannot slide into its place
    plans.sent(5, click(plans.orders(army), front));
    expect(plans.orders(army).orderIds).toEqual([start + 1n]);
    plans.sent(6, { case: "cancelOrders", value: { armyId } });
    expect(plans.orders(army)).toMatchObject({ queue: [], orderIds: [], lastOrderId: start + 1n });
    plans.sent(7, click(plans.orders(army), front));
    expect(plans.orders(army).orderIds).toEqual([id]);
    expect(plans.orders(army).queue[0].kind).toBe(MissionKind.FRONT);
  });
});

const troop = (id: number, army: number, province = 1): Division => ({
  id, faction: 1, type: 0, name: `D${id}`, province, strength: 1, org: 1, retreating: false, own: true,
  path: [], waypoints: [], progress: 0, lack: 0, received: 0, raided: false, army, post: -1, landing: false, uncalled: false, unguarded: false, halt: 0, enteredFrom: -1,
  walk: { path: [], progress: 0, halt: 0 },
});
const assign = (armyId: number, ...divisionIds: number[]) =>
  ({ case: "assignDivisions", value: { divisionIds, armyId, newCorps: false } }) as const;
const found = (...divisionIds: number[]) =>
  ({ case: "assignDivisions", value: { divisionIds, armyId: 0, newCorps: true } }) as const;

describe("divisions on their way to another corps", () => {
  it("shows the last corps ordered at once, and the old one again when that is rejected", () => {
    const store = makeStore();
    store.armies = [corps(), { ...corps(), id: 2, place: 2 }];
    const { plans } = store;
    const [a, b] = [troop(1, 1), troop(2, 1)];
    plans.sent(1, assign(2, 1));
    plans.sent(2, assign(0, 1, 2));
    expect([a, b].map((d) => plans.corpsOf(d))).toEqual([0, 0]);
    plans.rejected(2);
    expect([a, b].map((d) => plans.corpsOf(d))).toEqual([2, 1]);
    plans.accepted(1, 5);
    plans.reached(5);
    expect(plans.corpsOf(a)).toBe(1); // from here on the view tells
    plans.restore([create(CommandSchema, { cmd: assign(2, 1) })], 10);
    expect(plans.corpsOf(a)).toBe(2);
  });

  it("numbers a new corps after the known ones, and sends later divisions once the server has founded it", () => {
    const store = makeStore();
    // A field army stands between the corps of the map and the new one.
    store.armies = [corps(), { ...corps(), id: 3, place: 0, field: true }];
    const { plans } = store;
    plans.sent(1, found(1));
    plans.sent(2, found(2));
    expect(plans.lineup()).toEqual([{ id: 1, place: 1 }, { id: -2, place: 2 }, { id: -3, place: 3 }]);
    plans.joinLater(3, [4]);
    expect([1, 2, 4, 5].map((id) => plans.corpsOf(troop(id, 1)))).toEqual([-2, -3, -3, 1]);
    expect(plans.founded()).toEqual([]);
    store.armies.push({ ...corps(), id: 5, place: 2, founded: 4 }, { ...corps(), id: 9, place: 3, founded: 4 });
    plans.accepted(1, 4);
    plans.accepted(2, 4);
    plans.reached(4);
    expect(store.corps().map((a) => a.id)).toEqual([1, 5, 9]);
    expect([1, 3, 9].map((id) => store.corpsNumber(id))).toEqual([1, 0, 3]);
    expect(plans.founded()).toEqual([{ armyId: 9, divisionIds: [4] }]);
    expect(plans.founded()).toEqual([]);
  });

  it("forgets who should join a corps that was refused", () => {
    const { plans } = makeStore();
    plans.sent(1, found(1));
    plans.joinLater(1, [2]);
    plans.rejected(1);
    expect(plans.corpsOf(troop(2, 0))).toBe(0);
    expect([plans.takeStranded(), plans.takeStranded()]).toEqual([1, 0]);
  });

  describe("that is still to be founded", () => {
    const dissolve = (armyId: number) => ({ case: "dissolveCorps", value: { armyId } }) as const;
    /** Corps 1 and 2 are there, and the third is to be founded in tick 5 by order 1. Division 4 waits for it. */
    const waiting = () => {
      const store = makeStore();
      store.armies = [1, 2].map((id) => ({ ...corps(), id, place: id }));
      const { plans } = store;
      plans.sent(1, found(1));
      plans.joinLater(3, [4]);
      return { store, plans };
    };
    /** Tick 5 is over, and the server has made these of the orders. */
    const applied = (store: Store, ...made: { id: number; place: number; founded: number }[]) => {
      store.armies.push(...made.map((a) => ({ ...corps(), ...a })));
      store.plans.reached(5);
    };
    const third = { id: 7, place: 3, founded: 5 };

    it.each([["to dissolve another corps", dissolve(1)], ["to found one more", found(2)]] as const)("join it once, though an order after it %s is refused", (_, later) => {
      for (const when of ["at once", "in its tick"]) {
        const { store, plans } = waiting();
        plans.accepted(1, 5);
        plans.sent(2, later);
        if (when !== "at once") plans.accepted(2, 5);
        plans.rejected(2);
        expect(plans.corpsOf(troop(4, 0)), when).toBe(-3);
        expect(plans.founded(), when).toEqual([]);
        applied(store, third);
        expect(plans.founded(), when).toEqual([{ armyId: 7, divisionIds: [4] }]);
        expect(plans.founded(), when).toEqual([]);
        expect(plans.takeStranded(), when).toBe(0);
      }
    });

    it("do not join the next new one that gets the place, if theirs is refused", () => {
      const { store, plans } = waiting();
      plans.sent(2, found(2));
      plans.rejected(1);
      expect(plans.takeStranded()).toBe(1);
      plans.accepted(2, 5);
      applied(store, third);
      expect(plans.founded()).toEqual([]);
      expect(plans.corpsOf(troop(4, 2))).toBe(2);
    });

    it("do not join where the player was not told, if a corps before it is not dissolved", () => {
      const store = makeStore();
      store.armies = [1, 2].map((id) => ({ ...corps(), id, place: id }));
      const { plans } = store;
      plans.sent(1, dissolve(1));
      plans.sent(2, found(1)); // the new first
      plans.sent(3, found(2)); // the third
      plans.joinLater(1, [4]);
      plans.joinLater(3, [5, 6]);
      for (const seq of [1, 2, 3]) plans.accepted(seq, 5);
      plans.rejected(1); // the first stays: the new ones are the third and the fourth
      expect(plans.takeStranded()).toBe(3);
      applied(store, third, { id: 8, place: 4, founded: 5 });
      expect(plans.founded()).toEqual([]);
    });

    it("do not join a corps that has the place, but was not founded by the order", () => {
      const { store, plans } = waiting();
      plans.accepted(1, 5);
      applied(store, { ...third, founded: 3 });
      expect(plans.founded()).toEqual([]);
      expect(plans.takeStranded()).toBe(1);
    });
  });
});

describe("corps told to dissolve", () => {
  const dissolve = (armyId: number) => ({ case: "dissolveCorps", value: { armyId } }) as const;
  const three = () => {
    const store = makeStore();
    const field = { ...corps(), id: 9, place: 0, field: true, pins: [{ province: 1, corps: 2 }], sectors: [{ province: 1, corps: 2 }, { province: 2, corps: 3 }] };
    store.armies = [...[1, 2, 3].map((id) => ({ ...corps(), id, place: id, parent: 9 })), field];
    return { store, plans: store.plans, shown: (id: number) => plans(store, id) };
  };
  const plans = (store: Store, id: number) => store.plans.orders(store.army(id)!);

  it("are gone at once with their part of the front, until the server says no", () => {
    const { store, plans, shown } = three();
    plans.sent(1, dissolve(2));
    expect(shown(2).dissolved).toBe(true);
    expect(shown(9)).toMatchObject({ pins: [], sectors: [{ province: 2, corps: 3 }] });
    expect(store.corps().map((a) => a.id)).toEqual([1, 3]);
    expect([1, 2, 3].map((id) => store.corpsNumber(id))).toEqual([1, 0, 3]); // the others keep theirs
    expect([troop(1, 2), troop(2, 3)].map((d) => plans.corpsOf(d))).toEqual([0, 3]);
    // The staff has it, but the view does not yet.
    plans.accepted(1, 5);
    expect(store.corps().map((a) => a.id)).toEqual([1, 3]);
    plans.rejected(1);
    expect(store.corps().map((a) => a.id)).toEqual([1, 2, 3]);
    plans.restore([create(CommandSchema, { cmd: dissolve(2) })], 10);
    expect(store.corps().map((a) => a.id)).toEqual([1, 3]);
  });

  it("leave their place to the next new one", () => {
    const { store, plans } = three();
    expect(plans.next()).toBe(4);
    plans.sent(1, dissolve(2));
    expect(plans.next()).toBe(2);
    plans.sent(2, found(1));
    plans.sent(3, assign(0, 5));
    plans.sent(4, found(2));
    expect(plans.lineup().map((c) => c.id)).toEqual([1, -2, 3, -4]);
    expect(store.corpsNumber(3)).toBe(3);
    expect([troop(1, 2), troop(2, 2), troop(3, 2)].map((d) => plans.corpsOf(d))).toEqual([-2, -4, 0]);
    plans.joinLater(2, [4]);
    expect(plans.founded()).toEqual([]); // not to the one that goes
    for (const seq of [1, 2, 3, 4]) plans.accepted(seq, 5);
    store.armies = store.armies.map((a) => (a.id === 2 ? { ...a, founded: 5 } : a));
    plans.reached(5);
    expect(plans.founded()).toEqual([{ armyId: 2, divisionIds: [4] }]);
  });

  it("do not take in who waited for the new one, if they stay after all", () => {
    const { plans } = three();
    plans.sent(1, dissolve(2));
    plans.sent(2, found(1));
    plans.joinLater(2, [4]);
    plans.rejected(1);
    expect(plans.takeStranded()).toBe(1);
    expect(plans.founded()).toEqual([]);
    expect(plans.corpsOf(troop(4, 1))).toBe(1);
  });

  it("make room when there are nine", () => {
    const { store, plans } = three();
    store.armies = [1, 2, 3, 4, 5, 6, 7, 8, 9].map((id) => ({ ...corps(), id, place: id }));
    expect(plans.next()).toBe(0);
    plans.sent(1, dissolve(9));
    expect(plans.next()).toBe(9);
  });
});

describe("what waits to be sent, when the page joins again", () => {
  /** Joins again: the welcome with what the server still has to apply, and the snapshot. `between` is what the player does before the page has it. */
  const joinAgain = (store: Store, between = () => {}, ...cmds: (ReturnType<typeof found> | ReturnType<typeof assign>)[]) => {
    store.welcome(create(WelcomeSchema, { factionId: store.factionId, static: map, pendingCommands: cmds.map((cmd) => create(CommandSchema, { cmd })) }));
    between();
    const armies = store.armies.filter((a) => !a.field).map(({ id, name, commander, founded, place }) => ({ id, name, commander, founded: BigInt(founded), place }));
    store.snapshot(create(SnapshotSchema, { tick: 10n, armies: armies.map((a) => create(ArmyViewSchema, a)) }));
  };

  /** What the server says it founded, in the next delta. */
  const founds = (store: Store, id: number) => store.delta(create(DeltaSchema, { tick: BigInt(store.tick + 1), armies: [create(ArmyViewSchema, { id, place: id, founded: BigInt(store.tick + 1) })] }));

  it("lets go of divisions for a corps still to be founded, and says how many", () => {
    const store = makeStore();
    store.armies = [corps()];
    const { plans } = store;
    plans.sent(1, found(1));
    plans.joinLater(2, [2, 3]);
    plans.joinLater(2, [4]);
    joinAgain(store, () => expect(plans.corpsOf(troop(2, 1)), "until the snapshot the old view is drawn").toBe(-2), found(1));
    // The order to found it is still to be applied, as the welcome said.
    expect([1, 2, 3, 4].map((id) => plans.corpsOf(troop(id, 1)))).toEqual([-2, 1, 1, 1]);
    expect(plans.founded()).toEqual([]);
    founds(store, 2);
    expect(store.corps().map((a) => a.id)).toEqual([1, 2]);
    expect(plans.founded(), "neither to that corps nor to another in its place").toEqual([]);
    expect(plans.takeLapsed()).toEqual({ divisions: 3, corps: 0 });
    expect(plans.takeLapsed(), "told once").toEqual({ divisions: 0, corps: 0 });
  });

  it("lets go of what came to wait between the welcome and the snapshot as well", () => {
    const store = makeStore();
    store.armies = [1, 2, 3].map((id) => ({ ...corps(), id, place: id }));
    const { plans } = store;
    plans.sent(1, found(1));
    joinAgain(store, () => {
      plans.joinLater(4, [2]);
      plans.groupLater(1, [2, 3]);
    });
    founds(store, 4);
    expect(plans.founded()).toEqual([]);
    expect(plans.corpsOf(troop(2, 1))).toBe(1);
    expect(plans.takeLapsed()).toEqual({ divisions: 1, corps: 2 });
  });

  it("lets go of corps for a field army still to be made, and says how many", () => {
    const store = makeStore();
    store.armies = [1, 2, 3].map((id) => ({ ...corps(), id, place: id }));
    const { plans } = store;
    plans.sent(1, { case: "createField", value: { armyId: 1 } });
    plans.groupLater(1, [2, 3]);
    expect(plans.creating(2)).toBe(true);
    joinAgain(store);
    expect([1, 2, 3].map((id) => plans.creating(id))).toEqual([false, false, false]);
    store.armies = store.armies.map((a) => (a.id === 1 ? { ...a, parent: 9 } : a));
    expect(plans.grouped()).toEqual([]);
    expect(plans.takeLapsed()).toEqual({ divisions: 0, corps: 2 });
  });

  it("has nothing to say when nothing waited, and lets go of nothing while the connection holds", () => {
    const store = makeStore();
    store.armies = [corps()];
    const { plans } = store;
    joinAgain(store);
    expect(plans.takeLapsed()).toEqual({ divisions: 0, corps: 0 });
    plans.sent(1, found(1));
    plans.joinLater(2, [2]);
    plans.accepted(1, 11);
    founds(store, 2);
    expect(plans.founded()).toEqual([{ armyId: 2, divisionIds: [2] }]);
    expect(plans.takeLapsed()).toEqual({ divisions: 0, corps: 0 });
  });
});

describe("divisions that change their mind, and field armies of several corps", () => {
  it("keeps only the last corps a division was sent to", () => {
    const store = makeStore();
    store.armies = [corps()];
    const { plans } = store;
    plans.sent(1, found(1));
    plans.joinLater(2, [2, 3]);
    plans.sent(2, assign(1, 2));
    expect([2, 3].map((id) => plans.corpsOf(troop(id, 0)))).toEqual([1, -2]);
    for (const seq of [1, 2]) plans.accepted(seq, 5);
    store.armies.push({ ...corps(), id: 2, place: 2, founded: 5 });
    plans.reached(5);
    expect(plans.founded()).toEqual([{ armyId: 2, divisionIds: [3] }]);
  });

  it("attaches the corps of each field army once it is made, however many are on their way", () => {
    const store = makeStore();
    store.armies = [1, 2, 3, 4].map((id) => ({ ...corps(), id, parent: id === 3 ? 9 : 0 }));
    const { plans } = store;
    const field = (seq: number, first: number, ...rest: number[]) => {
      plans.sent(seq, { case: "createField", value: { armyId: first } });
      plans.groupLater(first, rest);
    };
    field(1, 1, 2);
    field(2, 3, 4);
    expect([1, 2, 3, 4, 5].map((id) => plans.creating(id))).toEqual([true, true, true, true, false]);
    expect(plans.grouped()).toEqual([]);
    store.armies[0].parent = 11;
    store.armies[2].parent = 12;
    expect(plans.grouped()).toEqual([{ armyId: 2, field: 11 }, { armyId: 4, field: 12 }]);
    expect(plans.grouped()).toEqual([]);
    field(3, 2, 4);
    plans.rejected(3);
    expect(plans.creating(4)).toBe(false);
  });
});

describe("queued moves", () => {
  it("adds the next goal of an army behind the others, and starts over without Shift", () => {
    const { plans } = makeStore();
    const army = corps(front);
    const move = (destination: number, append: boolean) => ({ case: "moveArmy", value: { armyId, destination, append } }) as const;
    plans.sent(1, move(2, true)); // nothing to follow: it stops the operations
    expect(plans.orders(army)).toMatchObject({ queue: army.queue, running: false, destination: 2, waypoints: [] });
    plans.sent(2, move(3, true));
    plans.sent(3, move(3, true));
    plans.sent(4, move(7, true));
    expect(plans.orders(army)).toMatchObject({ destination: 2, waypoints: [3, 7] });
    plans.sent(5, move(8, false));
    expect(plans.orders(army)).toMatchObject({ destination: 8, waypoints: [] });
    expect(army.waypoints).toEqual([]);
  });

  it("lists the stops of a division with the moves not applied yet", () => {
    const store = makeStore();
    const move = (dest: number, append: boolean, division = 1) => ({ division, dest, append });
    const walking = { ...troop(1, 1), path: [0, 6], waypoints: [7] };
    expect(stopsOf(store, walking)).toEqual([6, 7]);
    expect(stopsOf(store, walking, [move(7, true), move(8, true), move(1, true, 2)])).toEqual([6, 7, 8]);
    expect(stopsOf(store, walking, [move(8, true), move(0, false), move(6, true)])).toEqual([0, 6]);
    expect(stopsOf(store, walking, [move(1, false)]), "stay where it is").toEqual([]);
    // Its orders were taken back at sea: what comes next starts from where it is.
    const landing = { ...walking, landing: true };
    expect(stopsOf(store, landing)).toEqual([]);
    expect(stopsOf(store, landing, [move(8, true)])).toEqual([8]);
    // Its corps sent this one: its path is not a direct order, and the first move replaces it.
    const posted = { ...walking, waypoints: [], post: 6 };
    expect(stopsOf(store, posted)).toEqual([]);
    expect(stopsOf(store, posted, [move(8, true), move(7, true)])).toEqual([8, 7]);
    // In battle inside an enemy province: that comes first.
    const fighting = { ...troop(1, 1, 8), waypoints: [2] };
    expect(stopsOf(store, fighting)).toEqual([8, 2]);
  });
});

describe("pending organization commands", () => {
  it("distinguishes partial direct movement from blocked mission paths", () => {
    expect(waitLabel(Wait.PARTIAL)).toContain("회복 중");
    expect(waitLabel(Wait.RECOVERING)).toContain("회복 중");
    expect(waitLabel(Wait.PARTIAL, MissionKind.FRONT)).toContain("나머지 경로 차단");
  });

  it("distinguishes retreats from a sweep with nothing to do", () => {
    expect(waitLabel(Wait.NO_TARGETS, MissionKind.SWEEP)).toContain("포위 지역 없음");
    for (const kind of [MissionKind.POCKET, MissionKind.MAINLAND]) {
      expect(waitLabel(Wait.NO_TARGETS, kind)).toContain("후퇴 중");
      expect(waitLabel(Wait.PAUSED, kind)).toContain("중지");
    }
  });

  it("takes the clicked nation only, by public control", () => {
    const store = makeStore();
    const army = corps();
    const { plans } = store;
    plans.sent(1, click(army, destroy(8)));
    plans.sent(2, click(plans.orders(army), front));
    const out = plans.orders(army);
    // Nation 2 has one piece of land, so it is its mainland. Neither the unclaimed land beside it nor
    // nation 3 beyond is taken.
    expect(out.queue[0]).toMatchObject({ kind: MissionKind.MAINLAND, targets: [2, 8], nations: [2] });
    expect(out.queue[1].borders).toEqual([{ friendly: 1, hostile: 2 }, { friendly: 7, hostile: 8 }]);
    expect(out.wait).toBe(Wait.START);
    expect(out.running).toBe(false);
    expect(out.orderIds).toEqual([1n, 2n]);
    expect(army.queue).toEqual([]);
    expect(army.orderIds).toEqual([]);
    expect(store.provinces.map((p) => p.controller)).toEqual(control);
  });

  it("forgets the notice of an operation that ended on its own once another is given", () => {
    const { plans } = makeStore();
    const army = { ...corps(front), endedOrder: 7n, ending: Ending.FRONT };
    plans.sent(1, click(army, occupy(2)));
    expect(plans.orders(army)).toMatchObject({ endedOrder: 0n, ending: Ending.UNSPECIFIED });
  });

  it("keeps editing, starting, stopping and erasing distinct", () => {
    const { plans } = makeStore();
    const army = corps();
    plans.sent(1, click(army, occupy(1, 2)));
    plans.sent(2, { case: "startOperations", value: { armyId } });
    plans.sent(3, click(plans.orders(army), occupy(1, 3), 1n));
    expect(plans.orders(army)).toMatchObject({ running: true, queue: [{ targets: [1, 3] }] });
    plans.sent(4, { case: "stopOperations", value: { armyId } });
    plans.sent(5, click(plans.orders(army), occupy(1), 1n));
    expect(plans.orders(army)).toMatchObject({ running: false, wait: Wait.PAUSED, queue: [{ targets: [1] }] });
    plans.sent(6, click(plans.orders(army), occupy(), 1n));
    expect(independent(plans.orders(army))).toBe(false);
    expect(plans.orders(army)).toMatchObject({ orderIds: [], lastOrderId: 1n });
    expect(click(plans.orders(army), front).value.orderId).toBe(2n);
  });

  it("retires an order once the staff has it in the plan, and a commander in the tick it is applied", () => {
    const { plans } = makeStore();
    const army = corps();
    plans.sent(1, click(army, front));
    plans.sent(3, { case: "startOperations", value: { armyId } });
    plans.sent(4, { case: "setCommander", value: { armyId, commander: 3 } });
    expect(plans.orders(army)).toMatchObject({ running: true, commander: 3 });
    expect(plans.rejected(3)).toBe(true);
    expect(plans.orders(army)).toMatchObject({ running: false, commander: 3, wait: Wait.START });
    plans.accepted(1, 0);
    expect(plans.orders(army)).toMatchObject({ commander: 3, queue: [] });
    plans.accepted(4, 13);
    plans.reached(12);
    expect(plans.orders(army)).toEqual({ ...army, commander: 3 });
    plans.reached(13);
    expect(plans.orders(army)).toBe(army);
  });

  it("lets a corps of a field army stay where it gathers", () => {
    const { plans } = makeStore();
    const army = { ...corps(), parent: 9 };
    const can = () => [startable, stoppable].map((f) => f(plans.orders(army)));
    expect(can()).toEqual([false, false]);
    plans.sent(1, { case: "moveArmy", value: { armyId, destination: 0 } });
    expect(plans.orders(army)).toMatchObject({ destination: 0, resumes: true });
    expect(can()).toEqual([false, true]);
    plans.sent(2, { case: "stopOperations", value: { armyId } });
    expect(plans.orders(army)).toMatchObject({ destination: 0, resumes: false });
    expect(can()).toEqual([false, false]);
    // One that stays somewhere can go back, and stays at the next place too.
    const next = makeStore().plans;
    const staying = { ...army, wait: Wait.PAUSED };
    expect(startable(staying)).toBe(true);
    next.sent(1, { case: "moveArmy", value: { armyId, destination: 1 } });
    expect(next.orders(staying)).toMatchObject({ destination: 1, resumes: false });
  });

  it("rejects a conflicting replacement and allows erasure of the queued area only", () => {
    const { plans } = makeStore();
    const army = { ...corps(front, occupy(3)), running: true };
    plans.sent(1, click(army, occupy(2), 1n));
    expect(plans.orders(army)).toEqual(army);
    plans.sent(2, click(army, occupy(), 2n));
    expect(plans.orders(army)).toMatchObject({ running: true, queue: [army.queue[0]], orderIds: [1n], lastOrderId: 2n });
    plans.sent(3, { case: "moveArmy", value: { armyId, destination: 0 } });
    // The front waits until they are there, or the player goes back to it.
    expect(plans.orders(army)).toMatchObject({ destination: 0, running: false, resumes: true, queue: [army.queue[0]], orderIds: [1n], lastOrderId: 2n });
    expect(independent(plans.orders(army))).toBe(true);
    expect([startable, stoppable].map((f) => f(plans.orders(army)))).toEqual([true, true]);
    plans.sent(4, { case: "startOperations", value: { armyId } });
    expect(plans.orders(army)).toMatchObject({ destination: undefined, running: true, orderIds: [1n] });
    plans.rejected(4);
    plans.sent(5, { case: "stopOperations", value: { armyId } });
    // Stopped on the way it gets there all the same, and stays.
    expect(plans.orders(army)).toMatchObject({ destination: 0, running: false, resumes: false, orderIds: [1n] });
    expect([startable, stoppable].map((f) => f(plans.orders(army)))).toEqual([true, false]);
    plans.sent(6, { case: "moveArmy", value: { armyId, destination: 1 } });
    expect(plans.orders(army)).toMatchObject({ destination: 1, resumes: false });
    plans.sent(7, click(plans.orders(army), occupy(2)));
    expect(plans.orders(army)).toMatchObject({ destination: 1, orderIds: [1n, 3n] });
    expect(army.queue).toHaveLength(2);
  });

  it.each([Wait.FAILED, Wait.PAUSED])("keeps blocked corps unavailable even with an empty queue (%i)", (wait) => {
    const { plans } = makeStore();
    const army = { ...corps(), wait };
    expect(blocked(army) && independent(army)).toBe(true);
    plans.sent(1, { case: "startOperations", value: { armyId } });
    expect(independent(plans.orders(army))).toBe(false);
  });

  it("tracks formation changes without guessing the ID of the next field army", () => {
    const store = makeStore();
    const { plans } = store;
    const army = corps();
    const field = { ...corps(front), id: 3, field: true };
    plans.sent(1, { case: "createField", value: { armyId } });
    expect(plans.creating(1)).toBe(true);
    expect(plans.orders(army).parent).toBe(0);
    plans.rejected(1);
    plans.sent(2, { case: "attachCorps", value: { armyId, field: 3 } });
    plans.sent(3, { case: "assignSector", value: { armyId: 3, province: 7, corps: 1 } });
    expect(plans.orders(army).parent).toBe(3);
    expect(plans.orders(field).pins).toEqual([{ province: 7, corps: 1 }]);
    expect(unmanned(store, field)).toEqual(new Set([1, 7]));
    plans.sent(4, { case: "attachCorps", value: { armyId, field: 0 } });
    expect(plans.orders(field).pins).toEqual([]);
    plans.rejected(4);
    plans.sent(5, { case: "disbandField", value: { armyId: 3 } });
    expect(plans.orders(army).parent).toBe(0);
    expect(plans.orders(field).dissolved).toBe(true);
    expect(field.dissolved).toBe(false);
  });
});

describe("orders for the same land", () => {
  const mission = (kind: MissionKind, more: object = {}) => ({ kind, targets: [], territory: [], borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false, ...more });
  const border = (friendly: number, hostile: number) => ({ friendly, hostile });

  it("says when another order would add nothing", () => {
    const poland = mission(MissionKind.FRONT, { nations: [2], borders: [border(1, 5), border(1, 6), border(2, 6)] });
    // The one in the list may have followed land that the click does not reach any more.
    expect(covers(poland, { ...poland, borders: poland.borders.slice(1) })).toBe(true);
    expect(covers({ ...poland, borders: poland.borders.slice(1) }, poland)).toBe(false);
    expect(covers(poland, { ...poland, nations: [3] })).toBe(false);
    expect(covers(poland, { ...poland, nations: [], everyone: true })).toBe(false);
    const destroy = mission(MissionKind.MAINLAND, { nations: [2], targets: [5, 6] });
    expect(covers(destroy, { ...destroy })).toBe(true);
    expect(covers(destroy, { ...destroy, kind: MissionKind.POCKET })).toBe(false);
  });

  it("counts the own provinces two fronts hold together", () => {
    const front = (...borders: [number, number][]) => mission(MissionKind.FRONT, { borders: borders.map(([a, b]) => border(a, b)) });
    expect(shared(front([1, 5], [1, 6], [2, 6], [3, 7]), front([1, 9], [3, 7]))).toEqual([1, 3]);
    expect(shared(front([1, 5]), front([2, 5]))).toEqual([]);
    expect(shared(front([1, 5]), mission(MissionKind.OCCUPY, { targets: [1] }))).toEqual([]);
  });

  it("counts the ports two fronts hold together, and the rest of the coast only for one without a border", () => {
    const land = mission(MissionKind.FRONT, { everyone: true, borders: [border(1, 5)], ports: [3], coast: [4, 6] });
    const shore = mission(MissionKind.FRONT, { shore: true, ports: [3], coast: [4, 6] });
    expect(shared(land, land)).toEqual([1, 3]);
    expect(shared(land, shore)).toEqual([3]);
    expect(shared(shore, shore)).toEqual([3, 4, 6]);
    expect(covers(land, { ...land, coast: [4] })).toBe(true);
    expect(covers({ ...land, coast: [4] }, land)).toBe(false);
    expect(covers(land, shore)).toBe(false);
  });

  it("tells of a province on a border and on the coast once", () => {
    const front = mission(MissionKind.FRONT, { everyone: true, borders: [border(1, 5), border(1, 6)], ports: [1, 3], coast: [4, 6] });
    expect(frontSize(front)).toEqual([1, 1, 2]);
  });

  it("lets a corps be told to hold the coast where one stands, and its order be taken back anywhere", () => {
    const front = mission(MissionKind.FRONT, { everyone: true, borders: [border(1, 5)], ports: [3], coast: [4, 6] });
    const field = { ...corps(), field: true, queue: [front], sectors: [{ province: 3, corps: 2 }], pins: [{ province: 6, corps: 2 }] } as unknown as Army;
    expect([1, 3, 4, 5, 6].map((p) => assignable(field, p))).toEqual([true, true, false, false, true]);
  });

  it("says whether others hold the border, the coast or both", () => {
    const land = mission(MissionKind.FRONT, { everyone: true, borders: [border(1, 5)], ports: [3], coast: [4, 6] });
    const shore = mission(MissionKind.FRONT, { shore: true, ports: [3], coast: [4, 6] });
    const holding = (id: number, front: Mission): Army => ({ ...corps(), id, queue: [front], running: true });
    const on = (front: Mission, other: Mission) => sharers(holding(1, front), front, [holding(2, other)]).on;
    expect(on(land, shore)).toBe("coast");
    expect(on(land, land)).toBe("both");
    expect(on({ ...land, ports: [] }, land)).toBe("border");
  });

  it("names who else stands on the border of a front, and whether a field army is among them", () => {
    const front = mission(MissionKind.FRONT, { borders: [border(1, 5), border(2, 6)] });
    const holding = (id: number, more: Partial<Army> = {}): Army => ({ ...corps(), id, queue: [front], running: true, ...more });
    const names = (army: Army, armies: Army[]) => {
      const { others, cells, fields } = sharers(army, front, armies);
      return { others: others.map((a) => a.id), cells, fields };
    };
    const none = { others: [], cells: 0, fields: false };
    const [one, two] = [holding(1), holding(2)];
    expect(names(one, [one, two])).toEqual({ others: [2], cells: 2, fields: false });
    expect(names(one, [one, { ...two, running: false, wait: Wait.PAUSED }])).toEqual(none);
    expect(names(one, [one, { ...two, running: false, wait: Wait.START }]).others).toEqual([2]);

    // A field army with a corps that follows it, and one with a front of its own.
    const field = holding(3, { field: true });
    const follower = { ...corps(), id: 4, parent: 3 };
    const own = holding(5, { parent: 3 });
    const all = [one, field, follower, own];
    expect(names(field, all)).toEqual({ others: [1, 5], cells: 2, fields: true });
    expect(names(own, all)).toEqual({ others: [1, 3], cells: 2, fields: true });
    expect(names(one, all)).toEqual({ others: [3, 5], cells: 2, fields: true });
    // Nobody is left to stand there for the field army.
    expect(names(own, [field, own]).others).toEqual([]);
    expect(names(field, [field, own]).others).toEqual([]);
    expect(names({ ...follower, queue: [front] }, [field, follower]).others).toEqual([]);
  });
});

describe("while nobody here can tell what an order takes on", () => {
  const blind = () => {
    const store = makeStore();
    (store.designator as unknown as { staff: null }).staff = null;
    expect(store.designate(front)).toBeUndefined();
    return store.plans;
  };

  it("has painted land in the plan at once, so that the next stroke goes on with it", () => {
    const plans = blind();
    const army = corps();
    plans.sent(1, click(army, occupy(8, 3)));
    const after = plans.orders(army);
    expect(after).toMatchObject({ orderIds: [1n], lastOrderId: 1n, queue: [{ kind: MissionKind.OCCUPY, targets: [3, 8] }] });
    expect(after.queue).toEqual(corps(occupy(8, 3)).queue); // what the staff says of it
    plans.sent(2, click(after, occupy(3, 8, 10), 1n));
    expect(plans.orders(army).queue[0].targets).toEqual([3, 8, 10]);
    // All of it erased.
    plans.sent(3, click(plans.orders(army), occupy(), 1n));
    expect(plans.orders(army)).toMatchObject({ orderIds: [], queue: [] });
  });

  it("leaves out the others and counts on with their IDs", () => {
    const plans = blind();
    const army = corps(front);
    plans.sent(1, click(army, destroy(8)));
    const after = plans.orders(army);
    expect(after).toMatchObject({ orderIds: [1n], lastOrderId: 2n, queue: army.queue });
    plans.sent(2, click(after, occupy(3)));
    expect(plans.orders(army)).toMatchObject({ orderIds: [1n, 3n], lastOrderId: 3n });
    // A replacement stays what it was until the plan comes.
    plans.sent(3, click(army, destroy(8), 1n));
    expect(plans.orders(army).queue[0]).toEqual(army.queue[0]);
  });
});

it("tells the number of divisions a commander leads in full as the server has it", () => {
  const rules = readFileSync(join(import.meta.dirname, "../../data/rules.yaml"), "utf8");
  expect(Number(/^ {2}army_size: (\d+)/m.exec(rules)?.[1])).toBe(LED_IN_FULL);
});
