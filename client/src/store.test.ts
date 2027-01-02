import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it } from "vitest";
import {
  DeltaSchema,
  DivisionViewSchema,
  Halt,
  RemoveReason,
  SnapshotSchema,
  WelcomeSchema,
  WorkHold,
  WorkKind,
  type DivisionView,
} from "./gen/sandtable/v1/sandtable_pb";
import { Lack, MissionKind, StaffPlanSchema, Wait } from "./gen/sandtable/v1/staff_pb";
import { railLook } from "./ground";
import { railShown } from "./rails";
import { type Division, edgeKey, type ProvinceState, Store } from "./store";

// Round-trips through the wire format so that zero values really are absent,
// as they are when the server sends them.
function wire<T extends Parameters<typeof toBinary>[0]>(schema: T, init: Parameters<typeof create<T>>[1]) {
  return fromBinary(schema, toBinary(schema, create(schema, init)));
}

function div(init: Partial<Omit<DivisionView, "$typeName">>) {
  return create(DivisionViewSchema, init);
}

const welcome = wire(WelcomeSchema, {
  factionId: 1,
  sessionToken: "tok",
  static: {
    dataHash: new Uint8Array([0xab, 0xcd]),
    maxQueued: 2,
    terrains: [{ key: "plains", name: "Plains", moveCost: 1000n, passable: true }],
    unitTypes: [{ key: "infantry", name: "Infantry", maxStrength: 10000, maxOrg: 1000, speed: 4n }],
    provinces: [
      { key: "p0", name: "A", x: 0, y: 0 },
      { key: "p1", name: "B", x: 100, y: 0 },
      { key: "p2", name: "C", x: 200, y: 0 },
    ],
    edges: [
      { a: 0, b: 1, distance: 40n },
      { a: 1, b: 2, distance: 40n },
    ],
    factions: [
      { key: "azure", name: "Azure" },
      { key: "crimson", name: "Crimson" },
    ],
    economy: {
      factoryOutput: [3000n, 6000n],
      hubStorage: [3_000_000n, 6_000_000n],
      cellStorage: 500_000n,
      railCapacity: [60_000n, 120_000n],
      roadCapacity: 20_000n,
    },
  },
  status: { phase: 2, speed: 1, tick: 10n, hostFaction: 1 },
});

const plan = wire(StaffPlanSchema, { supply: { divisions: [{ id: 1, why: Lack.NARROW }], rally: [1] } });

function snapshot(store: Store) {
  store.snapshot(
    wire(SnapshotSchema, {
      tick: 10n,
      provinces: [
        { id: 0, controller: 1, visible: true, hub: 2, factory: 1, own: { stock: 1_500_500n } },
        { id: 1, controller: 1, visible: true, own: { hubWork: 250n } },
        { id: 2, controller: 2, visible: false, hub: 1 },
      ],
      divisions: [
        div({ id: 1, faction: 1, name: "1st", province: 0, strength: 9000, org: 800, own: true, path: [1], progress: 12000n }),
        div({ id: 5, faction: 2, name: "11th", province: 1, strength: 8000, org: 700 }),
      ],
      rails: [
        { a: 0, b: 1, level: 1 },
        { a: 1, b: 2, level: 2 },
      ],
      sends: [
        { id: 3, path: [2, 1, 0], left: 5000n, moved: 35_000n },
        { id: 4, path: [0, 1], left: 1000n, moved: 25_000n },
        { id: 6, path: [0, 1], left: 1000n },
      ],
      faction: { potential: 9000n, made: 7250n, repaired: 5000n, wasted: 1000n },
    }),
    plan,
  );
}

describe("Store", () => {
  let store: Store;
  beforeEach(() => {
    store = new Store();
    store.welcome(welcome);
    snapshot(store);
  });

  it("keeps static data with numbers, not bigints", () => {
    const st = store.static!;
    expect(st.dataHash).toBe("abcd");
    expect(st.maxQueued).toBe(2);
    expect(st.terrains[0].moveCost).toBe(1000);
    expect(st.factions.map((f) => f.id)).toEqual([1, 2]);
    expect(st.distance(1, 0)).toBe(40);
    expect(st.stepCost(0, 1)).toBe(40000);
    expect(st.distance(0, 2)).toBeUndefined();
    expect(store.factionId).toBe(1);
    expect(store.status?.tick).toBe(10);
    expect(store.isHost).toBe(true);
  });

  it("replaces the view with a snapshot", () => {
    expect(store.tick).toBe(10);
    expect(typeof store.tick).toBe("number");
    expect(store.provinces).toHaveLength(3);
    expect(store.provinces[2]).toEqual({ controller: 2, visible: false, inBattle: false, factory: 0, hub: 1, own: undefined });
    expect(store.divisions.map((d) => d.id)).toEqual([1, 5]);
    expect(store.division(1)?.progress).toBe(12000);
    expect(typeof store.division(1)?.progress).toBe("number");
  });

  it("counts products in whole units, and takes from the plan why something goes without", () => {
    expect(store.books).toEqual({ potential: 9, made: 7.25, repaired: 5, built: 0, mustered: 0, wasted: 1 });
    expect(store.provinces[0].own).toEqual({ stock: 1500.5, factoryWork: 0, hubWork: 0 });
    expect(store.provinces.map((p) => store.storage(p))).toEqual([6000, 500, 3000]);
    expect(store.stockpile()).toEqual({ stock: 1500.5, storage: 6000 });
    expect(store.static!.economy.railCapacity).toEqual([60, 120]);
    expect(store.division(1)?.lack).toBe(Lack.NARROW);
    expect(store.supply.rally).toEqual([1]);
  });

  it("tells what went along each way, with a railway or without", () => {
    expect(store.segments).toEqual([
      { a: 1, b: 2, flow: -35, capacity: 120, railway: true, sea: false },
      { a: 0, b: 1, flow: -60, capacity: 60, railway: true, sea: false },
    ]);
    store.rails = store.rails.slice(1);
    store.delta(wire(DeltaSchema, { tick: 11n, sends: [{ id: 3, left: 4000n, moved: 1000n }, { id: 4, left: 900n, moved: 9000n }] }));
    expect(store.segments[1]).toEqual({ a: 0, b: 1, flow: 10, capacity: 20, railway: false, sea: false });
    // What does not move takes no room.
    store.delta(wire(DeltaSchema, { tick: 12n, sends: [{ id: 3, left: 4000n }, { id: 4, left: 900n }] }));
    expect(store.segments).toEqual([]);
  });

  it("adds up what comes to a province and leaves it, by where it comes from and goes", () => {
    expect(store.traffic(0)).toEqual({ coming: [{ other: 2, moved: 35, left: 5, lost: 0 }], going: [{ other: 1, moved: 25, left: 2, lost: 0 }] });
    expect(store.traffic(1)).toEqual({ coming: [{ other: 0, moved: 25, left: 2, lost: 0 }], going: [] }); // what passes through is not its own
  });

  it("tells at both ports what gathers to leave in one load, while nothing is on the way", () => {
    const gathers = (other: number) => ({ other, moved: 0, left: 0, lost: 0, gathers: true });
    store.planned(create(StaffPlanSchema, { supply: { gathering: [{ from: 0, to: 1 }, { from: 0, to: 3 }] } }));
    expect(store.traffic(0).going).toEqual([{ other: 1, moved: 25, left: 2, lost: 0 }, gathers(3)]); // one ship is under way
    expect(store.traffic(3).coming).toEqual([gathers(0)]);
    expect([store.traffic(1).going, store.traffic(3).going]).toEqual([[], []]);
    store.planned(create(StaffPlanSchema, {}));
    expect(store.traffic(3).coming).toEqual([]);
  });

  it("finds the factories that stand still for want of room", () => {
    expect(store.stopped()).toEqual([]);
    store.provinces[0].own!.stock = 6000;
    expect(store.stopped()).toEqual([0]);
    store.provinces[0].inBattle = true; // another reason
    expect(store.stopped()).toEqual([]);
    Object.assign(store.provinces[0], { inBattle: false, factory: 0 });
    expect(store.stopped()).toEqual([]);
    // Nothing is known of the room of others.
    expect(store.isFull(store.provinces[2])).toBe(false);
  });

  it("says which railways are full, open or cut", () => {
    const [own, crossing] = store.rails;
    // Both ways together, pointing where more went.
    expect(own.flow).toBe(-60);
    expect(crossing.flow).toBeUndefined();
    expect(store.railState(own)).toBe("full");
    expect(store.railState({ ...own, flow: 59 })).toBe("open");
    expect(store.railState({ ...own, flow: 0 })).toBe("open");
    expect(store.railState(crossing)).toBe("cut"); // the other end is the enemy's
    // Into a province in a battle products still go, but none leave it.
    store.provinces[1].inBattle = true;
    expect(store.railState(own)).toBe("full");
    expect(store.railState({ ...own, flow: 0 })).toBe("inward");
    const day = { state: "open", way: 1 } as const;
    expect(railShown(store, { ...own, flow: 0, day })).toEqual(day); // on the map as it is used
    store.provinces[0].inBattle = true; // out of neither end
    expect(store.railState({ ...own, flow: 0 })).toBe("cut");
    store.provinces[0].inBattle = false;
    store.provinces[1].controller = 2;
    expect(store.railState(crossing)).toBeUndefined(); // none of the player's business
  });

  it("shows a railway by what it carried in the last day, not in the last tick", () => {
    // Tick by tick: what send 3 moves from 1 to 0, and what send 7 moves back.
    let tick = 10;
    store.delta(wire(DeltaSchema, { tick: 11n, sends: [{ id: 3, left: 9000n }, { id: 7, path: [0, 1], left: 9000n }], finishedSends: [4, 6] }));
    tick = 11;
    const looks = new Set<string>();
    const run = (n: number, moved: (k: number) => [number, number]) => {
      looks.clear();
      for (let k = 0; k < n; k++) {
        const [back, forth] = moved(k);
        store.delta(wire(DeltaSchema, { tick: BigInt(++tick), sends: [{ id: 3, left: 9000n, moved: BigInt(back * 1000) }, { id: 7, left: 9000n, moved: BigInt(forth * 1000) }] }));
        const { state, way } = railShown(store, store.rails[0])!;
        looks.add(`${state} ${way} ${railLook(store, store.rails[0], true)}`);
      }
      return store.rails[0].day;
    };
    expect(store.rails[0].day).toEqual({ state: "open", way: -1 }); // what it carried in the snapshot
    // Full, resting, carrying and turning in turn: nothing of it is painted.
    expect(run(60, (k) => [[60, 0], [0, 0], [10, 0], [0, 25]][k % 4] as [number, number])).toEqual({ state: "open", way: -1 });
    expect(looks.size).toBe(1);
    // Full for a day, and still after a tick or two that were not.
    expect(run(21, () => [60, 0])?.state).toBe("open");
    expect(run(3, () => [60, 0])).toEqual({ state: "full", way: -1 });
    run(60, (k) => [k % 8 ? 60 : 0, 0]);
    expect(looks.size).toBe(1);
    // The other way, and at rest, once a day of it has gone by.
    expect(run(24, () => [0, 30])).toEqual({ state: "open", way: 1 });
    expect(run(23, () => [0, 0])?.state).toBe("open");
    expect(run(1, () => [0, 0])).toEqual({ state: "idle", way: 0 });
    // The last tick is still told as it was.
    run(1, () => [60, 0]);
    expect([store.rails[0].flow, store.railState(store.rails[0])]).toEqual([-60, "full"]);
  });

  it("forgets that a battle kept products out once it is over", () => {
    const fighting = wire(StaffPlanSchema, { supply: { divisions: [{ id: 1, why: Lack.FIGHTING }] } });
    const at = store.division(1)!.province;
    store.provinces[at].inBattle = true;
    store.planned(fighting);
    expect(store.division(1)?.lack).toBe(Lack.FIGHTING);
    store.provinces[at].inBattle = false;
    store.planned(fighting);
    expect(store.division(1)?.lack).toBe(Lack.UNSPECIFIED);
  });

  it("forgets that a division was cut off once a hub stands on its land", () => {
    const [here, next] = [store.provinces[0], store.provinces[1]];
    const told = () => {
      store.planned(wire(StaffPlanSchema, { supply: { divisions: [{ id: 1, why: Lack.CUT }] } }));
      return store.division(1)?.lack;
    };
    [here.hub, here.factory] = [0, 0];
    expect(told()).toBe(Lack.CUT);
    here.hub = 1; // the staff looks again only some ticks later
    expect(told()).toBe(Lack.UNSPECIFIED);
    [here.hub, here.factory] = [0, 1]; // products come from it as well
    expect(told()).toBe(Lack.UNSPECIFIED);
    [here.factory, next.hub] = [0, 1];
    expect(told()).toBe(Lack.UNSPECIFIED);
    next.inBattle = true;
    expect(told()).toBe(Lack.CUT);
  });

  it("follows what is on the way from delta to delta", () => {
    const flow = () => store.rails[0].flow;
    store.delta(wire(DeltaSchema, { tick: 11n, sends: [{ id: 3, left: 1000n, moved: 4000n }, { id: 7, path: [1, 0], left: 9000n, moved: 1000n }], finishedSends: [4, 6] }));
    expect(store.sends).toEqual([{ id: 3, path: [2, 1, 0], left: 1, moved: 4, lost: 0 }, { id: 7, path: [1, 0], left: 9, moved: 1, lost: 0 }]);
    expect(flow()).toBe(-5);
    store.delta(wire(DeltaSchema, { tick: 12n, sends: [{ id: 3, left: 1000n }], finishedSends: [7] }));
    expect(flow()).toBe(0);
  });

  it("puts changed and new railways of a delta in their place", () => {
    const rails = [{ a: 0, b: 1, level: 2 }, { a: 0, b: 2, level: 1 }];
    store.delta(wire(DeltaSchema, { tick: 11n, rails }));
    expect(store.rails.map((r) => [r.a, r.b, r.level, r.flow])).toEqual([[0, 1, 2, -60], [0, 2, 1, undefined], [1, 2, 2, undefined]]);
  });

  it("drops a railway that was only begun once nothing of it shows any more", () => {
    const begun = { a: 0, b: 2, level: 0, work: 4_500n };
    store.delta(wire(DeltaSchema, { tick: 11n, rails: [begun] }));
    expect(store.rail(0, 2)).toEqual({ a: 0, b: 2, level: 0, flow: undefined, work: 4.5 });
    expect(store.railState(store.rail(0, 2)!)).toBeUndefined();
    store.delta(wire(DeltaSchema, { tick: 12n, rails: [{ a: 0, b: 2, level: 0 }] }));
    expect(store.rails.map((r) => [r.a, r.b])).toEqual([[0, 1], [1, 2]]);
  });

  it("puts the corps of the view and the plan of the staff together", () => {
    const queue = [
      { kind: MissionKind.FRONT, borders: [{ friendly: 1, hostile: 2 }], targets: [], territory: [], nations: [2], everyone: false, ports: [], coast: [], shore: false },
      { kind: MissionKind.BREACHED, borders: [], targets: [], territory: [], nations: [], everyone: false, ports: [], coast: [], shore: false },
      { kind: MissionKind.SWEEP, territory: [0, 1], targets: [2], borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false },
    ];
    const pins = [{ province: 1, corps: 1 }];
    const lastOrderId = 2n ** 64n - 1n;
    const orderIds = [1n, lastOrderId - 2n, lastOrderId];
    const id = 2 ** 30;
    const field = { id, name: "Field", field: true, pins, sectors: pins, queue, orderIds, lastOrderId, running: true };
    const plan = () => wire(StaffPlanSchema, { armies: [{ id: 1, parent: id, destination: 0 }, field] });
    const given = plan();
    store.snapshot(wire(SnapshotSchema, { tick: 10n, armies: [{ id: 1, commander: 2 }, { id: 4, name: "Fourth" }] }), given);
    expect(store.armies.map((a) => a.id)).toEqual([1, 4, id]);
    expect(store.corps().map((a) => a.id)).toEqual([1, 4]);
    expect(store.army(1)).toMatchObject({ parent: id, destination: 0, commander: 2 });
    expect(store.army(4)).toMatchObject({ name: "Fourth", commander: 0, queue: [] }); // the staff has not seen it yet
    expect(store.army(id)?.destination).toBeUndefined();
    given.armies[1].queue[0].borders[0].friendly = 0;
    given.armies[1].queue[2].territory.reverse();
    given.armies[1].orderIds.reverse();
    given.armies[1].pins[0].province = 0;
    expect(store.army(id)).toMatchObject(field);
    store.delta(wire(DeltaSchema, { tick: 11n, armies: [{ id: 1, commander: 3 }] }), plan());
    expect(store.army(1)).toMatchObject({ commander: 3, parent: id });
    const changes: string[] = [];
    store.subscribe((c) => changes.push(c));
    store.planned(wire(StaffPlanSchema, { armies: [{ id: 1, lastOrderId }] }));
    expect(changes).toEqual(["plan"]);
    expect(store.armies.map((a) => a.id)).toEqual([1, 4]);
    expect(store.army(1)).toMatchObject({ commander: 3, parent: 0, lastOrderId, queue: [], running: false, wait: Wait.UNSPECIFIED });
    expect(store.army(1)?.destination).toBeUndefined();
  });

  it("walks a division by the plan, and by the report of the server as far as they agree", () => {
    const see = (tick: bigint, view: Parameters<typeof div>[0], plan?: object) => {
      const own = div({ id: 1, faction: 1, own: true, ...view });
      store.delta(wire(DeltaSchema, { tick, divisions: [own] }), plan && wire(StaffPlanSchema, { divisions: [{ id: 1, ...plan }] }));
      return store.division(1)!;
    };
    const walking = { path: [1], progress: 12000n, halt: Halt.OPPOSED };
    expect(see(11n, walking, { path: [1, 2], waypoints: [0], post: 0 })).toMatchObject({
      path: [1, 2], waypoints: [0], post: 0, progress: 12000, halt: Halt.OPPOSED,
    });
    // Another way, which the server does not know yet.
    expect(see(12n, walking, { path: [0] })).toMatchObject({ path: [0], waypoints: [], post: -1, progress: 0, halt: Halt.UNSPECIFIED });
    store.planned(wire(StaffPlanSchema, { divisions: [{ id: 1, path: [1] }] })); // and back
    expect(store.division(1)).toMatchObject({ path: [1], progress: 12000, halt: Halt.OPPOSED });
    expect(see(13n, { path: [] }, { path: [2], resting: true })).toMatchObject({ path: [2], halt: Halt.ORGANIZATION });
    expect(see(14n, { ...walking, retreating: true }, {})).toMatchObject({ path: [1], progress: 12000 });
    expect(see(15n, walking)).toMatchObject({ path: [1], waypoints: [], post: -1, progress: 12000 }); // without a staff
  });

  it("knows of a surrender that the server has taken and not applied, until the next match", () => {
    const joins = (surrenders: boolean) => {
      store.welcome(wire(WelcomeSchema, {
        factionId: welcome.factionId, static: welcome.static, status: { paused: true, tick: 20n },
        pendingCommands: [
          { cmd: { case: "setCommander", value: { armyId: 1, commander: 3 } } },
          ...(surrenders ? [{ cmd: { case: "surrender" as const, value: {} } }] : []),
        ],
      }));
      store.snapshot(wire(SnapshotSchema, { tick: 20n }));
      return store.surrendering;
    };
    expect([joins(true), joins(false)]).toEqual([true, false]);
  });

  it("restores accepted commands from the new snapshot and retires them on the next delta", () => {
    const armyId = 1;
    store.plans.sent(1, { case: "cancelOrders", value: { armyId: 2 } });
    store.welcome(wire(WelcomeSchema, {
      factionId: welcome.factionId, static: welcome.static, status: { paused: true, tick: 20n },
      pendingCommands: [
        { cmd: { case: "setCommander", value: { armyId, commander: 3 } } },
        { cmd: { case: "assignDivisions", value: { divisionIds: [1], armyId: 2 } } },
        { cmd: { case: "assignDivisions", value: { divisionIds: [5], newCorps: true } } },
      ],
    }));
    const plan = wire(StaffPlanSchema, { armies: [{ id: armyId }, { id: 2 }] });
    store.snapshot(wire(SnapshotSchema, {
      tick: 20n, armies: [{ id: armyId, commander: 1, place: 1 }, { id: 2, commander: 2, place: 2 }], divisions: [div({ id: 1, own: true }), div({ id: 5, own: true })],
    }), plan);
    const actual = store.army(armyId)!;
    const preview = { ...actual, commander: 3 };
    const corps = () => [1, 5].map((id) => store.plans.corpsOf(store.division(id)!));
    expect(store.plans.orders(actual)).toEqual(preview);
    expect(store.plans.orders(store.army(2)!)).toBe(store.army(2));
    expect(corps()).toEqual([2, -3]);

    // A new page can reuse sequence 1 without colliding with accepted inputs.
    store.plans.sent(1, { case: "stopOperations", value: { armyId } });
    expect(store.plans.orders(actual).wait).toBe(Wait.PAUSED);
    expect(store.plans.rejected(1)).toBe(true);
    expect(store.plans.orders(actual)).toEqual(preview);
    expect(store.delta(wire(DeltaSchema, { tick: 22n }))).toBe(false);
    expect(store.plans.orders(actual)).toEqual(preview);

    expect(store.delta(wire(DeltaSchema, { tick: 21n, armies: [{ id: armyId, commander: 3, place: 1 }] }), plan)).toBe(true);
    const current = store.army(armyId)!;
    expect(current).toEqual(preview);
    expect(store.plans.orders(current)).toBe(current);
    expect(corps()).toEqual([0, 0]); // from here on the view tells
  });

  it("names a corps the same whether its plan is there or not", () => {
    store.snapshot(
      wire(SnapshotSchema, { tick: 20n, armies: [{ id: 1, name: "1st Corps", place: 1 }, { id: 2, name: "2nd Corps", place: 2 }, { id: 3, name: "Reserve", place: 3 }] }),
      wire(StaffPlanSchema, { armies: [{ id: 1, name: "1st Corps" }] }),
    );
    expect(store.corps().map((a) => a.name)).toEqual(["제1군단", "제2군단", "Reserve"]);
  });

  it("changes the books only when a delta carries them", () => {
    store.delta(wire(DeltaSchema, { tick: 11n }));
    expect(store.books.made).toBe(7.25);
    // Books of nothing but zeros still arrive, as an empty message.
    store.delta(wire(DeltaSchema, { tick: 12n, faction: {} }));
    expect(store.books).toEqual({ potential: 0, made: 0, repaired: 0, built: 0, mustered: 0, wasted: 0 });
    expect(store.works).toEqual([]);
  });

  it("adds a newly sighted division in ID order", () => {
    const ok = store.delta(
      wire(DeltaSchema, {
        tick: 11n,
        divisions: [div({ id: 3, faction: 2, name: "13th", province: 1, strength: 5000, org: 100 })],
      }),
    );
    expect(ok).toBe(true);
    expect(store.tick).toBe(11);
    expect(store.divisions.map((d) => d.id)).toEqual([1, 3, 5]);
    expect(store.division(3)?.own).toBe(false);
    expect(store.division(3)?.path).toEqual([]);
  });

  it("replaces a changed record whole, so zeroed fields do not keep old values", () => {
    // Division 1 arrived: path empty, progress 0. Neither is on the wire.
    store.delta(
      wire(DeltaSchema, {
        tick: 11n,
        divisions: [div({ id: 1, faction: 1, name: "1st", province: 1, strength: 8900, org: 790, own: true })],
      }),
    );
    const d = store.division(1)!;
    expect(d.province).toBe(1);
    expect(d.path).toEqual([]);
    expect(d.progress).toBe(0);
    expect(d.strength).toBe(8900);
  });

  it("updates province records", () => {
    store.delta(
      wire(DeltaSchema, {
        tick: 11n,
        provinces: [
          { id: 1, controller: 2, visible: true, inBattle: true },
          { id: 2, controller: 0, visible: true },
        ],
      }),
    );
    expect(store.provinces[0].own?.stock).toBe(1500.5); // not in the delta: unchanged
    expect(store.provinces[1]).toEqual({ controller: 2, visible: true, inBattle: true, factory: 0, hub: 0, own: undefined });
    expect(store.provinces[2]).toEqual({ controller: 0, visible: true, inBattle: false, factory: 0, hub: 0, own: undefined });
  });

  it("takes the progress of a walker and the stock of a province alone, and leaves the rest of them", () => {
    const [walker, province] = structuredClone([store.division(1)!, store.provinces[0]]) as [Division, ProvinceState];
    store.delta(wire(DeltaSchema, { tick: 11n, walked: [1], progress: [16_000], stocked: [0], stock: [1_250] }), plan);
    expect(store.division(1)).toEqual({ ...walker, progress: 16_000, walk: { ...walker.walk, progress: 16_000 } });
    expect(store.provinces[0]).toEqual({ ...province, own: { ...province.own, stock: 1.25 } });
  });

  it("passes over a walker or a stock of nobody it knows", () => {
    const were = structuredClone([store.divisions, store.provinces]);
    // Division 5 and province 2 are others', 4 and 99 nobody's.
    store.delta(wire(DeltaSchema, { tick: 11n, walked: [4], progress: [7], stocked: [2, 99], stock: [8, 9] }), plan);
    expect([store.divisions, store.provinces]).toEqual(were);
  });

  it("removes destroyed divisions", () => {
    store.delta(wire(DeltaSchema, { tick: 11n, removed: [{ id: 5, reason: RemoveReason.DESTROYED }] }));
    expect(store.divisions.map((d) => d.id)).toEqual([1]);
    expect(store.lastRemoved).toEqual([{ id: 5, destroyed: true }]);
  });

  it("removes divisions that left sight", () => {
    store.delta(wire(DeltaSchema, { tick: 11n, removed: [{ id: 5, reason: RemoveReason.OUT_OF_SIGHT }] }));
    expect(store.divisions.map((d) => d.id)).toEqual([1]);
    expect(store.lastRemoved).toEqual([{ id: 5, destroyed: false }]);
  });

  it("removes before it inserts, like view.Apply", () => {
    store.delta(
      wire(DeltaSchema, {
        tick: 11n,
        divisions: [div({ id: 7, faction: 2, name: "x", province: 2, strength: 1 })],
        removed: [{ id: 1, reason: RemoveReason.DESTROYED }],
      }),
    );
    expect(store.divisions.map((d) => d.id)).toEqual([5, 7]);
  });

  it("accepts an empty delta that only advances the tick", () => {
    expect(store.delta(wire(DeltaSchema, { tick: 11n }))).toBe(true);
    expect(store.delta(wire(DeltaSchema, { tick: 12n }))).toBe(true);
    expect(store.tick).toBe(12);
    expect(store.divisions).toHaveLength(2);
  });

  it("refuses a delta that skips a tick and leaves the view alone", () => {
    const before = structuredClone({ p: store.provinces, d: store.divisions });
    expect(store.delta(wire(DeltaSchema, { tick: 12n, removed: [{ id: 5, reason: RemoveReason.DESTROYED }] }))).toBe(false);
    expect(store.delta(wire(DeltaSchema, { tick: 10n }))).toBe(false);
    expect(store.tick).toBe(10);
    expect({ p: store.provinces, d: store.divisions }).toEqual(before);
  });

  it("refuses a delta before any snapshot", () => {
    const fresh = new Store();
    fresh.welcome(welcome);
    expect(fresh.delta(wire(DeltaSchema, { tick: 1n }))).toBe(false);
  });

  it("tells the attackers in a province from its defenders, whoever they belong to", () => {
    const hold = (tick: bigint, controller: number) =>
      store.delta(wire(DeltaSchema, { tick, provinces: [{ id: 1, controller, visible: true, inBattle: true }] }));
    hold(11n, 2);
    const d = store.division(1)!;
    expect(d.enteredFrom).toBe(-1);
    expect(store.attacks(d)).toBe(false); // at home, on its way to B
    // It walked in: province 0 is a real way in, not "none".
    const inside = { ...d, province: 1, path: [], enteredFrom: 0 };
    const defender = { ...inside, faction: 2, own: false, enteredFrom: -1 };
    expect(store.attacks(inside)).toBe(true);
    expect(store.attacks(defender)).toBe(false);
    expect(store.attacks({ ...inside, retreating: true })).toBe(false);
    hold(12n, 1); // the 1st won: the province is ours, and the other one attacks
    expect(store.attacks(inside)).toBe(false);
    expect(store.attacks(defender)).toBe(true);
  });

  it("keeps the static object across a reconnect with the same data", () => {
    const before = store.static;
    store.welcome(welcome);
    expect(store.static).toBe(before);
    expect([store.joined, store.divisions.length], "the old view stays drawn").toEqual([true, 2]);
  });

  it("forgets the view when the map is another one, until the snapshot of that comes", () => {
    const other = wire(WelcomeSchema, { ...welcome, static: { ...welcome.static!, dataHash: new Uint8Array([9]), provinces: welcome.static!.provinces.slice(0, 1) } });
    store.welcome(other);
    store.welcome(other); // the snapshot of the one before may have been dropped
    const { joined, tick, provinces, divisions, rails, sends, segments, armies } = store;
    expect({ joined, tick, all: [provinces, divisions, rails, sends, segments, armies].flat() }).toEqual({ joined: false, tick: -1, all: [] });
    snapshot(store);
    expect([store.joined, store.divisions.length]).toEqual([true, 2]);
  });
});

describe("Store.inFog", () => {
  it("is true for land and sea out of sight, never for a lake", () => {
    const store = new Store();
    store.welcome(
      wire(WelcomeSchema, {
        factionId: 1,
        static: {
          terrains: [
            { key: "plains", moveCost: 1000n, passable: true },
            { key: "lake", passable: false },
            { key: "sea", passable: false, sea: true },
          ],
          provinces: [
            { key: "seen", terrain: 0 },
            { key: "hidden", terrain: 0 },
            { key: "water", terrain: 1 }, // never visible: no edge reaches it
            { key: "strait", terrain: 2 },
          ],
          factions: [{ key: "azure" }],
        },
      }),
    );
    store.snapshot(
      wire(SnapshotSchema, {
        provinces: [
          { id: 0, controller: 1, visible: true },
          { id: 1, visible: false },
          { id: 2, visible: false },
          { id: 3, visible: false },
        ],
      }),
    );
    expect([0, 1, 2, 3].map((i) => store.inFog(i))).toEqual([false, true, false, true]);
    expect(store.inFog(99)).toBe(false);
  });
});

describe("edgeKey", () => {
  it("does not mix up edges of a map with more than 2^20 provinces", () => {
    const n = 1_048_579;
    expect(edgeKey(0, 1_048_578, n)).not.toBe(edgeKey(1, 2, n));
    expect(edgeKey(5, 3, n)).toBe(edgeKey(3, 5, n));
    // The largest map the loader takes still gives exact keys.
    const big = 1 << 24;
    expect(edgeKey(big - 2, big - 1, big)).toBe((big - 2) * big + big - 1);
    expect(Number.isSafeInteger(edgeKey(big - 2, big - 1, big))).toBe(true);
  });
});

describe("a work", () => {
  it("is held by the player or by the list, and goes on once either lets go", () => {
    const store = new Store();
    store.welcome(welcome);
    const holds = [WorkHold.UNSPECIFIED, WorkHold.BY_HAND, WorkHold.BY_LIST, WorkHold.LET_GO];
    const works = holds.map((hold, i) => ({ id: i + 1, kind: WorkKind.FACTORY, province: 0, level: 1, hold }));
    store.snapshot(wire(SnapshotSchema, { tick: 1n, faction: { works } }));
    expect(store.works.map((w) => w.paused)).toEqual([false, true, true, false]);
  });
});
