// store.ts lists the fields it takes from a message by hand. These tests go by
// the fields of the generated schema instead: they fill a message, change one
// field after the other, and fail with the name of the field if the store does
// not see the change.

import { create, type DescField, type DescMessage, ScalarType } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { type Snapshot, SnapshotSchema, type StaticData, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { StaticInfo, Store } from "./store";

type Fields = Record<string, unknown>;

/** A message of this type with every field set. Lists have two elements; numbers count up from 1. */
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
      case ScalarType.UINT32:
        return n;
      case ScalarType.INT64:
      case ScalarType.UINT64:
        return BigInt(n);
    }
    throw new Error(`${name}: this test cannot fill a ${ScalarType[type]}`);
  };
  const value = (f: DescField): unknown => {
    if (f.fieldKind === "scalar" && !f.oneof) return scalar(f.scalar, f.toString());
    if (f.fieldKind === "list" && f.listKind === "scalar") return [1, 2].map(() => scalar(f.scalar, f.toString()));
    if (f.fieldKind === "list" && f.listKind === "message") return [1, 2].map(() => message(f.message));
    throw new Error(`${f}: this test cannot fill such a field`);
  };
  const message = (d: DescMessage): Fields => {
    const m = create(d) as Fields;
    for (const f of d.fields) m[f.localName] = value(f);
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
  const change = (holder: Fields, key: string, name: string) => {
    const old = holder[key];
    holder[key] = changed(old);
    visit(name);
    holder[key] = old;
  };
  for (const f of desc.fields) {
    const name = `${path}.${f.localName}`;
    if (f.fieldKind !== "list") {
      change(m, f.localName, name);
      continue;
    }
    const list = m[f.localName] as unknown as Fields;
    for (const i of Object.keys(list)) {
      if (f.listKind === "message") changeEach(f.message, list[i] as Fields, `${name}[${i}]`, visit);
      else change(list, i, `${name}[${i}]`);
    }
  }
}

/** The paths of the fields of a message that make no difference to what take makes of it. */
function unnoticed(desc: DescMessage, take: (m: Fields) => unknown): string[] {
  const m = filled(desc);
  const was = JSON.stringify(take(m)); // and it throws at a bigint: the store has only numbers
  const missing: string[] = [];
  let tried = 0;
  changeEach(desc, m, desc.name, (path) => {
    tried++;
    if (JSON.stringify(take(m)) === was) missing.push(path);
  });
  expect(tried).toBeGreaterThan(0);
  return missing;
}

describe("the store takes every field of", () => {
  it("the static data", () => {
    expect(unnoticed(StaticDataSchema, (m) => new StaticInfo(m as unknown as StaticData))).toEqual([]);
  });

  it("a snapshot, its provinces and its divisions", () => {
    const take = (m: Fields) => {
      const store = new Store();
      store.snapshot(m as unknown as Snapshot);
      return [store.tick, store.provinces, store.divisions];
    };
    expect(unnoticed(SnapshotSchema, take)).toEqual([]);
  });
});

describe("the check of the fields", () => {
  it("names what is left out", () => {
    const snapshot = unnoticed(SnapshotSchema, (m) => {
      const { provinces, divisions } = m as unknown as Snapshot;
      return [
        Number((m as unknown as Snapshot).tick),
        provinces.map((p) => [p.id, p.controller, p.visible]),
        divisions.map(({ progress, path, $typeName, ...rest }) => [Number(progress), $typeName, rest]),
      ];
    });
    expect(snapshot).toEqual([
      "Snapshot.provinces[0].inBattle",
      "Snapshot.provinces[1].inBattle",
      "Snapshot.divisions[0].path[0]",
      "Snapshot.divisions[0].path[1]",
      "Snapshot.divisions[1].path[0]",
      "Snapshot.divisions[1].path[1]",
    ]);
  });
});
