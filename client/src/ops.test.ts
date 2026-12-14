import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { designate } from "./area";
import { MissionKind, StaticDataSchema, TaskKind, Wait } from "./gen/sandtable/v1/sandtable_pb";
import { blocked, independent, orderMarkers, Stroke, unmanned } from "./ops";
import { type Army, Store, StaticInfo, type Task } from "./store";
import { waitLabel } from "./strings";

// Columns 0–1 are ours. Province 3 is unclaimed land, 9 is water.
//   0  1 | 2  3  4  5
//   6  7 | 8  ~ 10 11
const control = [1, 1, 2, 0, 3, 3, 1, 1, 2, 0, 3, 3];
const edges: { a: number; b: number }[] = [];
for (let a = 0; a < control.length; a++) {
  if (a % 6 < 5) edges.push({ a, b: a + 1 });
  if (a < 6) edges.push({ a, b: a + 6 });
}
const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }, { passable: false }],
  provinces: control.map((_, i) => ({ terrain: i === 9 ? 1 : 0 })),
  edges,
  maxQueued: 3,
}));
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });
const front: Task = { kind: TaskKind.FRONT, provinces: [1] };
const armyId = 1;

function draw(stroke: Stroke, ...path: number[]) {
  for (const p of path) stroke.add(p);
  return stroke.task();
}

function makeStore() {
  const store = new Store();
  store.static = st;
  store.factionId = 1;
  store.provinces = control.map((controller) => ({ controller, visible: true, inBattle: false }));
  return store;
}

function corps(): Army {
  return {
    id: armyId, name: "A", commander: 1, readyTick: 0, queue: [], running: false, wait: Wait.UNSPECIFIED,
    field: false, dissolved: false, parent: 0, pins: [], sectors: [], sweepLost: false,
  };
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
});

describe("overlapping mission markers", () => {
  it("separates a pocket from a later sweep of the same target and preserves queue positions", () => {
    const queue = [8, 0].map((p) => designate(st, control, 1, { kind: TaskKind.DESTROY, provinces: [p] })!);
    const province = queue[0].targets[queue[0].targets.length >> 1];
    queue.splice(1, 0, { kind: MissionKind.BREACHED, borders: [], territory: [], targets: [] });
    expect(orderMarkers(queue)).toEqual([
      { province, index: 0, offset: -12 },
      { province, index: 2, offset: 12 },
    ]);
    expect(orderMarkers(queue, 0)).toEqual([{ province, index: 2, offset: 0 }]);
  });
});

describe("pending organization commands", () => {
  it("distinguishes retreats from a sweep with nothing to do", () => {
    expect(waitLabel(Wait.NO_TARGETS, MissionKind.SWEEP)).toContain("포위 지역 없음");
    for (const kind of [MissionKind.POCKET, MissionKind.MAINLAND]) {
      expect(waitLabel(Wait.NO_TARGETS, kind)).toContain("후퇴 중");
      expect(waitLabel(Wait.PAUSED, kind)).toContain("중지");
    }
  });

  it("uses actual public control across countries and unclaimed land without assuming a capital", () => {
    const store = makeStore();
    const army = corps();
    const { plans } = store;
    plans.sent(1, { case: "queueOrder", value: { armyId, task: { kind: TaskKind.DESTROY, provinces: [8] } } });
    plans.sent(2, { case: "queueOrder", value: { armyId, task: front } });
    const out = plans.orders(army);
    expect(out.queue[0]).toMatchObject({ kind: MissionKind.POCKET, targets: [2, 3, 4, 5, 8, 10, 11] });
    expect(out.queue[1].borders).toEqual([{ friendly: 1, hostile: 2 }, { friendly: 7, hostile: 8 }]);
    expect(out.wait).toBe(Wait.START);
    expect(out.running).toBe(false);
    expect(army.queue).toEqual([]);
    expect(store.provinces.map((p) => p.controller)).toEqual(control);
  });

  it("keeps editing, starting, stopping and erasing distinct", () => {
    const { plans } = makeStore();
    const army = corps();
    plans.sent(1, { case: "queueOrder", value: { armyId, task: occupy(1, 2) } });
    plans.sent(2, { case: "startOperations", value: { armyId } });
    plans.sent(3, { case: "replaceOrder", value: { armyId, index: 0, task: occupy(1, 3) } });
    expect(plans.orders(army)).toMatchObject({ running: true, queue: [{ targets: [1, 3] }] });
    plans.sent(4, { case: "stopOperations", value: { armyId } });
    plans.sent(5, { case: "replaceOrder", value: { armyId, index: 0, task: occupy(1) } });
    expect(plans.orders(army)).toMatchObject({ running: false, wait: Wait.PAUSED, queue: [{ targets: [1] }] });
    plans.sent(6, { case: "replaceOrder", value: { armyId, index: 0, task: occupy() } });
    expect(independent(plans.orders(army))).toBe(false);
  });

  it("retains later commands when one is rejected and retires each at its own apply tick", () => {
    const { plans } = makeStore();
    const army = corps();
    plans.sent(1, { case: "queueOrder", value: { armyId, task: front } });
    plans.sent(2, { case: "startOperations", value: { armyId } });
    plans.sent(3, { case: "setCommander", value: { armyId, commander: 3 } });
    plans.accepted(1, 12);
    plans.accepted(3, 13);
    expect(plans.rejected(2)).toBe(true);
    expect(plans.orders(army)).toMatchObject({ running: false, commander: 3, wait: Wait.START });
    plans.reached(12);
    expect(plans.orders(army)).toMatchObject({ commander: 3, queue: [] });
    plans.reached(13);
    expect(plans.orders(army)).toBe(army);
  });

  it("rejects a conflicting replacement and allows erasure of the queued area only", () => {
    const { plans } = makeStore();
    const army = { ...corps(), running: true, queue: [front, occupy(3)].map((t) => designate(st, control, 1, t)!) };
    plans.sent(1, { case: "replaceOrder", value: { armyId, index: 0, task: occupy(2) } });
    expect(plans.orders(army)).toEqual(army);
    plans.sent(2, { case: "replaceOrder", value: { armyId, index: 1, task: occupy() } });
    expect(plans.orders(army)).toMatchObject({ running: true, queue: [army.queue[0]] });
    plans.sent(3, { case: "moveArmy", value: { armyId, destination: 0 } });
    expect(plans.orders(army)).toMatchObject({ destination: 0, running: false, queue: [] });
    expect(independent(plans.orders(army))).toBe(true);
    expect(army.queue).toHaveLength(2);
  });

  it.each([Wait.FAILED, Wait.PAUSED])("keeps blocked corps unavailable even with an empty queue (%i)", (wait) => {
    const { plans } = makeStore();
    const army = { ...corps(), wait };
    expect(blocked(army) && independent(army)).toBe(true);
    plans.sent(1, { case: "startOperations", value: { armyId } });
    expect(independent(plans.orders(army))).toBe(false);
  });

  it("tracks formation changes without guessing the server's next field ID", () => {
    const store = makeStore();
    const { plans } = store;
    const army = corps();
    const field = { ...corps(), id: 3, field: true, queue: [designate(st, control, 1, front)!] };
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
