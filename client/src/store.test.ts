import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it } from "vitest";
import {
  DeltaSchema,
  DivisionViewSchema,
  MissionKind,
  RemoveReason,
  SnapshotSchema,
  TaskKind,
  Wait,
  WelcomeSchema,
  type DivisionView,
} from "./gen/sandtable/v1/sandtable_pb";
import { edgeKey, Store } from "./store";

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
      { key: "azure", name: "Azure", capital: 1 }, // province 0, as ID + 1 on the wire
      { key: "crimson", name: "Crimson" }, // no capital
    ],
  },
  status: { phase: 2, speed: 1, tick: 10n, hostFaction: 1 },
});

function snapshot(store: Store) {
  store.snapshot(
    wire(SnapshotSchema, {
      tick: 10n,
      provinces: [
        { id: 0, controller: 1, visible: true },
        { id: 1, controller: 1, visible: true },
        { id: 2, controller: 2, visible: false },
      ],
      divisions: [
        div({ id: 1, faction: 1, name: "1st", province: 0, strength: 9000, org: 800, own: true, path: [1], progress: 12000n, supply: 1000 }),
        div({ id: 5, faction: 2, name: "11th", province: 1, strength: 8000, org: 700 }),
      ],
      faction: { reserve: 7200n },
    }),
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
    expect(st.edgeCost(0, 1)).toBe(40000);
    expect(st.distance(0, 2)).toBeUndefined();
    expect(store.factionId).toBe(1);
    expect(store.status?.tick).toBe(10);
    expect(store.isHost).toBe(true);
  });

  it("replaces the view with a snapshot", () => {
    expect(store.tick).toBe(10);
    expect(typeof store.tick).toBe("number");
    expect(store.provinces).toHaveLength(3);
    expect(store.provinces[2]).toEqual({ controller: 2, visible: false, inBattle: false });
    expect(store.divisions.map((d) => d.id)).toEqual([1, 5]);
    expect(store.division(1)?.progress).toBe(12000);
    expect(typeof store.division(1)?.progress).toBe("number");
  });

  it("keeps the reserve as a number", () => {
    expect(store.reserve).toBe(7200);
  });

  it("copies mission details, field assignments and a direct destination of zero", () => {
    const queue = [
      { kind: MissionKind.FRONT, borders: [{ friendly: 1, hostile: 2 }], targets: [], territory: [] },
      { kind: MissionKind.BREACHED, borders: [], targets: [], territory: [] },
      { kind: MissionKind.SWEEP, territory: [0, 1], targets: [2], borders: [] },
    ];
    const pins = [{ province: 1, corps: 1 }];
    const lastOrderId = 2n ** 64n - 1n;
    const orderIds = [1n, lastOrderId - 2n, lastOrderId];
    const field = { id: 3, name: "Third", field: true, pins, sectors: pins, queue, orderIds, lastOrderId, running: true };
    const view = wire(SnapshotSchema, {
      tick: 10n, armies: [{ ...field, readyTick: 14n }, { id: 1, parent: 3, destination: 0 }],
    });
    store.snapshot(view);
    expect(store.armies.map((a) => a.id)).toEqual([1, 3]);
    expect(store.army(1)).toMatchObject({ parent: 3, destination: 0 });
    expect(store.army(3)?.destination).toBeUndefined();
    view.armies[0].queue[0].borders[0].friendly = 0;
    view.armies[0].queue[2].territory.reverse();
    view.armies[0].orderIds.reverse();
    view.armies[0].pins[0].province = 0;
    expect(store.army(3)).toMatchObject({ ...field, readyTick: 14 });
    store.delta(wire(DeltaSchema, { tick: 11n, armies: [{ id: 1, commander: 2 }] }));
    expect(store.army(3)).toMatchObject({ ...field, readyTick: 14 });
    expect(store.army(1)?.destination).toBeUndefined();
    expect(store.army(1)?.parent).toBe(0);
    store.delta(wire(DeltaSchema, { tick: 12n, armies: [{ id: 3, field: true, dissolved: true, lastOrderId }] }));
    expect(store.army(3)).toMatchObject({
      dissolved: true, queue: [], orderIds: [], lastOrderId, pins: [], sectors: [], running: false, wait: Wait.UNSPECIFIED, readyTick: 0,
    });
    expect(store.army(1)?.commander).toBe(2);
  });

  it("restores accepted orders from the new snapshot and retires them on the next delta", () => {
    const armyId = 1;
    const front = { kind: TaskKind.FRONT, provinces: [1] };
    const occupy = { kind: TaskKind.OCCUPY, provinces: [2] };
    const queue = [
      { kind: MissionKind.FRONT, borders: [{ friendly: 1, hostile: 0 }], targets: [], territory: [] },
      { kind: MissionKind.OCCUPY, borders: [], targets: [2], territory: [] },
    ];
    store.plans.sent(1, { case: "cancelOrders", value: { armyId: 2 } });
    store.welcome(wire(WelcomeSchema, {
      factionId: welcome.factionId, static: welcome.static, status: { paused: true, tick: 20n },
      pendingArmyCommands: [
        { cmd: { case: "cancelOrders", value: { armyId } } },
        { cmd: { case: "setCommander", value: { armyId, commander: 3 } } },
        { cmd: { case: "queueOrder", value: { armyId, orderId: 9n, task: front } } },
        { cmd: { case: "queueOrder", value: { armyId, orderId: 10n, task: front } } },
        { cmd: { case: "replaceOrder", value: { armyId, orderId: 10n, task: occupy } } },
        { cmd: { case: "startOperations", value: { armyId } } },
      ],
    }));
    store.snapshot(wire(SnapshotSchema, {
      tick: 20n, armies: [{ id: armyId, destination: 0, commander: 1, lastOrderId: 8n }, { id: 2, commander: 2 }],
      provinces: [{ id: 0, controller: 2 }, { id: 1, controller: 1 }, { id: 2, controller: 1 }],
    }));
    const actual = store.army(armyId)!;
    const orders = { queue, orderIds: [9n, 10n], lastOrderId: 10n };
    const preview = { ...actual, commander: 3, destination: undefined, ...orders, running: true };
    expect(store.plans.orders(actual)).toEqual(preview);
    expect(store.plans.orders(store.army(2)!)).toBe(store.army(2));
    expect(actual).toMatchObject({ commander: 1, destination: 0, queue: [], running: false });

    // A new page can reuse sequence 1 without colliding with accepted inputs.
    store.plans.sent(1, { case: "stopOperations", value: { armyId } });
    expect(store.plans.orders(actual).wait).toBe(Wait.PAUSED);
    expect(store.plans.rejected(1)).toBe(true);
    expect(store.plans.orders(actual)).toEqual(preview);
    expect(store.delta(wire(DeltaSchema, { tick: 22n }))).toBe(false);
    expect(store.plans.orders(actual)).toEqual(preview);

    const applied = { id: armyId, commander: 3, ...orders, running: true, readyTick: 25n };
    expect(store.delta(wire(DeltaSchema, { tick: 21n, armies: [applied] }))).toBe(true);
    const current = store.army(armyId)!;
    expect(current).toEqual({ ...preview, readyTick: 25 });
    expect(store.plans.orders(current)).toBe(current);
  });

  it("changes the reserve only when a delta carries it", () => {
    store.delta(wire(DeltaSchema, { tick: 11n }));
    expect(store.reserve).toBe(7200);
    // A division was refilled: the reserve went down. An emptied reserve still arrives, as zero.
    store.delta(wire(DeltaSchema, { tick: 12n, faction: { reserve: 6200n } }));
    expect(store.reserve).toBe(6200);
    store.delta(wire(DeltaSchema, { tick: 13n, faction: { reserve: 0n } }));
    expect(store.reserve).toBe(0);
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
        divisions: [div({ id: 1, faction: 1, name: "1st", province: 1, strength: 8900, org: 790, own: true, supply: 1000 })],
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
    expect(store.provinces[0]).toEqual({ controller: 1, visible: true, inBattle: false });
    expect(store.provinces[1]).toEqual({ controller: 2, visible: true, inBattle: true });
    expect(store.provinces[2]).toEqual({ controller: 0, visible: true, inBattle: false });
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

  it("tells an attack from reinforcing a province we hold", () => {
    // The 1st (own, in A) is on its way to B, which azure holds.
    store.delta(wire(DeltaSchema, { tick: 11n, provinces: [{ id: 1, controller: 1, visible: true, inBattle: true }] }));
    const d = store.division(1)!;
    expect(d.path).toEqual([1]);
    expect(store.attackTarget(d)).toBeUndefined(); // crimson attacks B; the 1st reinforces it

    store.delta(wire(DeltaSchema, { tick: 12n, provinces: [{ id: 1, controller: 2, visible: true, inBattle: true }] }));
    expect(store.attackTarget(store.division(1)!)).toBe(1); // crimson took B; the 1st attacks it

    const now = store.division(1)!;
    expect(store.attackTarget({ ...now, retreating: true })).toBeUndefined();
    expect(store.attackTarget({ ...now, own: false })).toBeUndefined();
    expect(store.attackTarget({ ...now, recovering: true })).toBeUndefined(); // others attack, it only stands there
    expect(store.attackTarget({ ...now, path: [] })).toBeUndefined();
    store.delta(wire(DeltaSchema, { tick: 13n, provinces: [{ id: 1, controller: 2, visible: true }] }));
    expect(store.attackTarget(store.division(1)!)).toBeUndefined(); // the battle is over
  });

  it("finds capitals by province", () => {
    const st = store.static!;
    expect(st.capitalOf(0)?.key).toBe("azure");
    expect(st.capitalOf(1)).toBeUndefined();
  });

  it("keeps the static object across a reconnect with the same data", () => {
    const before = store.static;
    store.welcome(welcome);
    expect(store.static).toBe(before);
  });
});

describe("Store.inFog", () => {
  it("is true for land out of sight, never for water", () => {
    const store = new Store();
    store.welcome(
      wire(WelcomeSchema, {
        factionId: 1,
        static: {
          terrains: [
            { key: "plains", moveCost: 1000n, passable: true },
            { key: "sea", passable: false },
          ],
          provinces: [
            { key: "seen", terrain: 0 },
            { key: "hidden", terrain: 0 },
            { key: "water", terrain: 1 }, // never visible: no edge reaches it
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
        ],
      }),
    );
    expect([0, 1, 2].map((i) => store.inFog(i))).toEqual([false, true, false]);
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
