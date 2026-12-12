/// <reference types="node" />
import { create, fromBinary } from "@bufbuild/protobuf";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { checkTask, flood, projection } from "./area";
import { RejectReason, StaticDataSchema, TaskKind } from "./gen/sandtable/v1/sandtable_pb";
import { type Front, StaticInfo, type Task } from "./store";

// crates/proto/tests/area_reference.rs writes the map and Rust's expected results.
// On this 10 × 6 grid, faction 1 holds columns 0–4. Province IDs are y * 10 + x.
const dir = join(import.meta.dirname, "../../testdata/reference/area");
const st = new StaticInfo(fromBinary(StaticDataSchema, readFileSync(join(dir, "projection.static.bin"))));
const kinds = { tracking: TaskKind.TRACKING, fixed: TaskKind.FIXED, occupy: TaskKind.OCCUPY, rally: TaskKind.RALLY };
const board: {
  control: number[];
  faction: number;
  front: { kind: "tracking" | "fixed"; original: number[]; current: number[] };
  queue: { kind: keyof typeof kinds; provinces: number[] }[];
  expectedControl: number[];
  expectedFront: number[];
  seed: number;
  fill: number[];
} = JSON.parse(readFileSync(join(dir, "projection.json"), "utf8"));
const front: Front = { ...board.front, kind: kinds[board.front.kind] };
const fixed: Front = { ...front, kind: TaskKind.FIXED };
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });
const rally = (p: number): Task => ({ kind: TaskKind.RALLY, provinces: [p] });

function preview(queue: Task[] = [], current: Front | null = front) {
  return projection(st, board.control, board.faction, { front: current, queue });
}

describe("operation preview", () => {
  it("matches the Rust control, tracking front and fill after two queued breakthroughs", () => {
    const queue = board.queue.map(({ kind, provinces }) => ({ kind: kinds[kind], provinces }));
    const before = structuredClone({ control: board.control, front, queue });
    const picture = preview(queue);
    expect(picture.control).toEqual(board.expectedControl);
    expect(picture.front).toEqual({ ...front, current: board.expectedFront });
    expect(flood(st, picture, board.seed)).toEqual(board.fill);
    expect(checkTask(st, picture, queue.length, occupy(...board.fill))).toBeNull();
    expect({ control: board.control, front, queue }).toEqual(before);
  });

  it("uses only the selected army's gains to validate a later front, rally and occupation", () => {
    const here = preview();
    const after = preview([occupy(5)]);
    const line = { kind: TaskKind.FIXED, provinces: [5, 4] };
    for (const task of [line, rally(5)]) {
      expect(checkTask(st, after, 1, task)).toBeNull();
      expect(checkTask(st, here, 0, task)).toBe(RejectReason.NOT_FRIENDLY);
    }
    expect(checkTask(st, after, 1, occupy(6))).toBeNull();
    expect(checkTask(st, here, 0, occupy(6))).toBe(RejectReason.OUT_OF_REACH);
    expect(checkTask(st, after, 1, occupy(5))).toBe(RejectReason.INVALID_TARGET);
    const replaced = preview([occupy(5), line, rally(5)]);
    expect(replaced.front).toEqual({ kind: TaskKind.FIXED, original: [4, 5], current: [4, 5] });
    expect(replaced.control).toEqual(after.control);
  });

  it("holds the last contact when no foreign ground remains", () => {
    const targets = flood(st, preview(), 5);
    const after = preview([occupy(...targets)]);
    expect(after.control.every((id) => id === board.faction)).toBe(true);
    expect(after.front).toEqual(front);
    expect(flood(st, after, 5)).toEqual([]);
  });

  it("retains the last position of an isolated tracking section without attacking it", () => {
    const control = [...board.control];
    for (const p of [4, 13, 14, 24]) control[p] = 2;
    const queue = [{ kind: TaskKind.TRACKING, provinces: [14] }, occupy(35)];
    const after = projection(st, control, 1, { front, queue });
    expect(after.front?.current).toContain(14);
    expect(after.control[14]).toBe(2);
  });

  it("falls back to friendly neighbours when a queued tracking line has lost a cell", () => {
    const control = [...board.control];
    control[14] = 2;
    const queue = [rally(0), { kind: TaskKind.TRACKING, provinces: [14] }, occupy(15)];
    const after = projection(st, control, 1, { front, queue });
    expect(after.front).toEqual({ kind: TaskKind.TRACKING, original: [14], current: [4, 13, 15, 24] });
  });
});

describe("new orders", () => {
  it("accepts a continuous friendly walk, including inland cells, and rejects gaps and retracing", () => {
    const picture = preview();
    for (const kind of [TaskKind.TRACKING, TaskKind.FIXED]) {
      const check = (...provinces: number[]) => checkTask(st, picture, 0, { kind, provinces });
      expect(check(0)).toBeNull();
      expect(check(14, 13, 3, 2)).toBeNull();
      expect(check()).toBe(RejectReason.INVALID_LINE);
      expect(check(0, 11)).toBe(RejectReason.INVALID_LINE);
      expect(check(2, 3, 2)).toBe(RejectReason.INVALID_LINE);
      expect(check(4, 5, 15, 14)).toBe(RejectReason.NOT_FRIENDLY);
      expect(check(0, 5)).toBe(RejectReason.INVALID_LINE);
      expect(check(0, -1)).toBe(RejectReason.UNKNOWN_PROVINCE);
    }
  });

  it("applies the 256-cell limit only to a front, even when there are no reservation slots", () => {
    const row = Array.from({ length: 258 }, (_, p) => p);
    const map = new StaticInfo(create(StaticDataSchema, {
      terrains: [{ passable: true }],
      provinces: row.map((x) => ({ x })),
      edges: row.slice(1).map((b) => ({ a: b - 1, b })),
      maxQueued: 0,
    }));
    const friendly = projection(map, row.map(() => 1), 1, { front: null, queue: [] });
    const line = (n: number) => ({ kind: TaskKind.TRACKING, provinces: row.slice(0, n) });
    expect(checkTask(map, friendly, 0, line(256))).toBeNull();
    expect(checkTask(map, friendly, 0, line(257))).toBe(RejectReason.INVALID_LINE);
    expect(checkTask(map, friendly, 1, rally(0))).toBe(RejectReason.PLAN_FULL);
    const border = projection(map, row.map((p) => p === 0 ? 1 : 2), 1, { front: null, queue: [line(1)] });
    expect(checkTask(map, border, 0, occupy(...row.slice(1)))).toBeNull();
  });

  it("requires one friendly rally point and a front for any occupation", () => {
    const empty = preview([], null);
    expect(checkTask(st, empty, 0, rally(0))).toBeNull();
    expect(checkTask(st, empty, 0, rally(5))).toBe(RejectReason.NOT_FRIENDLY);
    expect(checkTask(st, empty, 0, { kind: TaskKind.RALLY, provinces: [0, 1] })).toBe(RejectReason.NOT_FRIENDLY);
    expect(checkTask(st, empty, 0, occupy(5))).toBe(RejectReason.NO_OBJECTIVE);
    expect(checkTask(st, preview(), 0, occupy())).toBe(RejectReason.INVALID_TARGET);
    expect(checkTask(st, preview(), 0, occupy(4, 5))).toBe(RejectReason.INVALID_TARGET);
  });

  it("requires every component to connect through selected cells to an assigned friendly front cell", () => {
    for (const mission of [front, fixed]) {
      const picture = preview([], mission);
      expect(checkTask(st, picture, 0, occupy(5, 6, 35, 36))).toBeNull();
      expect(checkTask(st, picture, 0, occupy(5, 6, 35, 37))).toBe(RejectReason.OUT_OF_REACH);
      picture.control[34] = 2;
      expect(checkTask(st, picture, 0, occupy(5, 6, 35, 36))).toBe(RejectReason.OUT_OF_REACH);
    }
    const short = preview([], { kind: TaskKind.TRACKING, original: [4], current: [4] });
    expect(checkTask(st, short, 0, occupy(15))).toBe(RejectReason.OUT_OF_REACH);
  });

  it("uses the projected front for the single fixed-front occupation limit, even across rallies", () => {
    const first = occupy(5);
    const next = occupy(15);
    expect(checkTask(st, preview([rally(0)], fixed), 1, first)).toBeNull();
    const held = preview([first, rally(0)], fixed);
    expect(held.front).toEqual(fixed);
    expect(checkTask(st, held, 2, next)).toBe(RejectReason.PLAN_FULL);
    expect(checkTask(st, held, 2, rally(1))).toBeNull();
    const tracking = preview([first, { kind: TaskKind.TRACKING, provinces: [14] }], fixed);
    expect(checkTask(st, tracking, 2, next)).toBeNull();
    const switched = preview([first, { kind: TaskKind.FIXED, provinces: [14] }]);
    expect(checkTask(st, switched, 2, next)).toBe(RejectReason.PLAN_FULL);
  });

  it("allows the current order and the configured number of reservations", () => {
    const picture = preview();
    expect(st.maxQueued).toBe(3);
    expect(checkTask(st, picture, 3, rally(0))).toBeNull();
    expect(checkTask(st, picture, 4, rally(0))).toBe(RejectReason.PLAN_FULL);
  });
});
