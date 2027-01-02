// store.ts lists the fields it takes from a message by hand. These tests go by
// the fields of the generated schema instead: they fill a message, change one
// field after the other, and fail with the name of the field if the store does
// not see the change.

import { create, type DescField, type DescMessage, ScalarType } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  type Delta,
  DeltaSchema,
  type Snapshot,
  SnapshotSchema,
  type Welcome,
  WelcomeSchema,
} from "./gen/sandtable/v1/sandtable_pb";
import { type StaffPlan, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { Store } from "./store";

type Fields = Record<string, unknown>;

/**
 * A message of this type with every field set, down to the messages in it.
 * Lists have two elements, or one per variant for a list of commands. Numbers
 * count up from 1, and enums have the first value after "unspecified".
 */
function filled(desc: DescMessage): Fields {
  let n = 0;
  const scalar = (type: ScalarType, name: string): unknown => {
    n++;
    switch (type) {
      case ScalarType.BOOL:
        return true;
      case ScalarType.STRING:
        return `s${n}`;
      case ScalarType.BYTES:
        return new Uint8Array([n]);
      case ScalarType.INT32:
      case ScalarType.SINT32:
      case ScalarType.UINT32:
        return n;
      case ScalarType.INT64:
      case ScalarType.UINT64:
      case ScalarType.FIXED64:
        return BigInt(n);
    }
    throw new Error(`${name}: this test cannot fill a ${ScalarType[type]}`);
  };
  const value = (f: DescField): unknown => {
    switch (f.oneof ? "oneof" : f.fieldKind) {
      case "scalar":
      case "enum":
      case "message":
        return one(f);
      case "list": {
        const desc = f.message;
        if (desc?.oneofs.length === 1) return desc.oneofs[0].fields.map((member) => message(desc, member));
        return [one(f), one(f)];
      }
    }
    throw new Error(`${f}: this test cannot fill a ${f.oneof ? "oneof" : f.fieldKind}`);
  };
  // The value of a field, or an element of it if it is a list.
  const one = (f: DescField): unknown => {
    if (f.message) return message(f.message);
    if (f.enum) return f.enum.values[1].number;
    return scalar(f.scalar!, f.toString());
  };
  const message = (d: DescMessage, member?: DescField): Fields => {
    const m = create(d) as Fields;
    for (const f of d.fields) {
      if (f === member && f.oneof) m[f.oneof.localName] = { case: f.localName, value: one(f) };
      else if (!f.oneof || !member) m[f.localName] = value(f);
    }
    return m;
  };
  return message(desc);
}

function changed(v: unknown): unknown {
  switch (typeof v) {
    case "boolean":
      return !v;
    case "string":
      return `${v}+`;
    case "number":
      return v + 1;
    case "bigint":
      return v + 1n;
  }
  return (v as Uint8Array).map((b) => b + 1);
}

/** Changes every value in m, one at a time, and calls visit with its path before changing it back. */
function changeEach(desc: DescMessage, m: Fields, path: string, visit: (path: string) => void) {
  const change = (f: DescField, holder: Fields, key: string, name: string) => {
    if (f.message) {
      changeEach(f.message, holder[key] as Fields, name, visit);
      return;
    }
    const old = holder[key];
    holder[key] = changed(old);
    visit(name);
    holder[key] = old;
  };
  for (const f of desc.fields) {
    const name = `${path}.${f.localName}`;
    if (f.oneof) {
      const group = m[f.oneof.localName] as Fields;
      if (group.case === f.localName) change(f, group, "value", name);
    } else if (f.fieldKind === "list") {
      const list = m[f.localName] as Fields; // an array, by its indices
      for (const i of Object.keys(list)) change(f, list, i, `${name}[${i}]`);
    } else {
      change(f, m, f.localName, name);
    }
  }
}

/** The paths of the fields of a message that make no difference to what take makes of it. */
function unnoticed<T>(desc: DescMessage, take: (m: T) => unknown, from?: T): string[] {
  const m = (from ?? filled(desc)) as Fields;
  const result = () => JSON.stringify(take(m as T), (_, v) => typeof v === "bigint" ? String(v) : v);
  const was = result();
  const missing: string[] = [];
  let tried = 0;
  changeEach(desc, m, desc.name, (path) => {
    tried++;
    if (result() === was) missing.push(path);
  });
  expect(tried).toBeGreaterThan(0);
  return missing;
}

/** Who ordered a work and who holds it is for the staff. The screen knows whether it is held (store.test.ts), and the rest from the plan. */
const forStaff = (path: string) => /\.works\[\d\]\.(byList\..*|touched|hold|holdMark)$/.test(path);

describe("the store takes every field of", () => {
  it("a welcome, with the static data and the status", () => {
    const take = (m: Welcome) => {
      const store = new Store();
      store.welcome(m);
      return store;
    };
    // The staff takes these straight from the bytes (staff.ts), the screen has no use for them.
    const staffs = [
      ...["visionRange"].map((f) => `Welcome.static.operations.${f}`),
      ...["repairCost", "orgCost", "unsuppliedRecovery", "demolishTicks", "maxSends", "maxSend"].map((f) => `Welcome.static.economy.${f}`),
      ...["serial", "plans"].map((f) => `Welcome.keptPlans.${f}`), // the number the line reads too
    ];
    const left = unnoticed(WelcomeSchema, take).filter((path) => !staffs.includes(path));
    expect(left).toEqual([]);
  });

  it("a snapshot, with its provinces and divisions", () => {
    const take = (m: Snapshot) => {
      const store = new Store();
      store.snapshot(m);
      return store;
    };
    expect(unnoticed(SnapshotSchema, take).filter((path) => !forStaff(path))).toEqual([]);
  });

  it("a delta, with its provinces, divisions and removals", () => {
    const { tick: first, finishedSends, dissolvedArmies, walked, stocked } = filled(DeltaSchema) as unknown as Delta;
    // What ends has to be on the way before, and what walks or fills has to be the player's.
    const sends = finishedSends.flatMap((id) => [{ id }, { id: id + 1 }]);
    const armies = dissolvedArmies.flatMap((id) => [{ id }, { id: id + 1 }]);
    const divisions = walked.flatMap((id) => [{ id, own: true }, { id: id + 1, own: true }]);
    const provinces = stocked.flatMap((id) => [{ id, own: {} }, { id: id + 1, own: {} }]);
    const take = (m: Delta) => {
      const store = new Store();
      store.snapshot(create(SnapshotSchema, { tick: first - 1n, sends, armies, divisions, provinces }));
      store.delta(m);
      return store;
    };
    expect(unnoticed(DeltaSchema, take).filter((path) => !forStaff(path))).toEqual([]);
  });

  it("the plan of the staff, with its armies, divisions and production", () => {
    const plan = filled(StaffPlanSchema) as unknown as StaffPlan;
    const ids = (list: { id: number }[]) => list.map(({ id }) => ({ id, own: true }));
    const view = create(SnapshotSchema, { tick: 1n, armies: ids(plan.armies.map((a) => ({ id: a.id }))), divisions: ids([...plan.divisions, ...plan.supply!.divisions]), faction: { works: plan.supply!.works.map(({ id }) => ({ id })) } });
    const take = (m: StaffPlan) => {
      const store = new Store();
      store.snapshot(view, m);
      const { list, standings, works, held, receivers } = store.production;
      return [store.supply, store.fleets, store.othersFleets, store.partings, store.chases, store.escorts, store.brokenEscorts, store.landedEscorts, store.works, store.armies, store.divisions, list, standings, [...works], [...held], receivers];
    };
    expect(unnoticed(StaffPlanSchema, take, plan)).toEqual([]);
  });
});

describe("the check of the fields", () => {
  it("names what is left out of a list", () => {
    const missing = unnoticed(SnapshotSchema, (m: Snapshot) => [
      Number(m.tick),
      m.provinces.map((p) => [p.id, p.controller, p.visible]),
      m.divisions.map(({ progress, path, ...rest }) => [Number(progress), rest]),
      m.armies,
      m.provinces.map((p) => [p.factory, p.hub, Object.values(p.own!).map(String)]),
      m.rails.map((r) => [r.a, r.b, r.level, Number(r.work)]),
      m.faction,
    ]);
    expect(missing).toEqual([
      "Snapshot.provinces[0].inBattle",
      "Snapshot.provinces[1].inBattle",
      "Snapshot.divisions[0].path[0]",
      "Snapshot.divisions[0].path[1]",
      "Snapshot.divisions[1].path[0]",
      "Snapshot.divisions[1].path[1]",
      "Snapshot.scores[0]",
      "Snapshot.scores[1]",
      ...[0, 1].flatMap((i) => ["id", "path[0]", "path[1]", "left", "moved", "lost"].map((f) => `Snapshot.sends[${i}].${f}`)),
      "Snapshot.whole",
    ]);
  });

  it("names what is left out of a message in a message, and enums", () => {
    const missing = unnoticed(WelcomeSchema, (m: Welcome) => [m.status!.paused, m.status!.players, m.pendingCommands]);
    expect(missing.filter((path) => !path.startsWith("Welcome.static."))).toEqual([
      "Welcome.factionId",
      "Welcome.sessionToken",
      "Welcome.status.phase",
      "Welcome.status.speed",
      "Welcome.status.tick",
      "Welcome.status.hostFaction",
      ...[0, 1].flatMap((i) => ["factionId", "cause", "heir", "left"].map((f) => `Welcome.status.defeats[${i}].${f}`)),
      "Welcome.status.result.winner",
      ...[0, 1].flatMap((i) => ["factionId", "output", "lost"].map((f) => `Welcome.status.result.factions[${i}].${f}`)),
      "Welcome.status.result.stopped",
      "Welcome.status.fillWithOpponents",
      "Welcome.status.opponents[0]",
      "Welcome.status.opponents[1]",
      "Welcome.status.timeLimit",
      "Welcome.status.pauseCause",
      "Welcome.status.turnedBy.factionId",
      "Welcome.status.turnedBy.name",
      "Welcome.status.turnedBy.seat",
      "Welcome.status.speedBy.factionId",
      "Welcome.status.speedBy.name",
      "Welcome.status.speedBy.seat",
      "Welcome.status.newcomer",
      "Welcome.status.scenario",
      "Welcome.status.searchLeftMs",
      "Welcome.status.hostSeat",
      "Welcome.matchKey",
      "Welcome.keptPlans.serial",
      "Welcome.keptPlans.plans",
      "Welcome.seat",
    ]);
  });
});
