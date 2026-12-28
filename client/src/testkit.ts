/// <reference types="node" />
// For tests only: the staff that says what an order would take on (area.ts), on a small map.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { Designator } from "./area";
import { type StaticData, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Staff } from "./staff";

const wasm = readFileSync(join(import.meta.dirname, "staff.wasm"));

/** A map that the staff takes, with the rules it asks for filled in. */
export function mapOf(init: MessageInitShape<typeof StaticDataSchema>): StaticData {
  const rules: MessageInitShape<typeof StaticDataSchema> = {
    dataHash: new Uint8Array(32),
    naval: { transportSpeed: 8n, laneCapacity: 1n },
    economy: { factoryPace: 1n, hubPace: 1n, railPace: 1n },
    operations: { thresholds: [{ minOrg: 0n }, { minOrg: 0n }, { minOrg: 0n }] },
  };
  return create(StaticDataSchema, Object.assign(rules, init));
}

/** A field of `width` by `height` provinces 40 km apart, each joined to those beside, above and below it. */
export function gridEdges(width: number, height: number): { a: number; b: number; distance: bigint }[] {
  const edges = [];
  for (let a = 0; a < width * height; a++) {
    if (a % width < width - 1) edges.push({ a, b: a + 1, distance: 40n });
    if (a < width * (height - 1)) edges.push({ a, b: a + width, distance: 40n });
  }
  return edges;
}

/** One that answers about this map. */
export async function designatorOf(map: StaticData): Promise<Designator> {
  const out = new Designator();
  out.setMap(map);
  out.use(await Staff.load(wasm));
  return out;
}
