/// <reference types="node" />
import { fromBinary } from "@bufbuild/protobuf";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { areaHash, checkTask, designate, persistent } from "./area";
import { MissionKind, RejectReason, StaticDataSchema, TaskKind } from "./gen/sandtable/v1/sandtable_pb";
import { type Mission, StaticInfo, type Task } from "./store";

// The Rust test in crates/proto/tests/area_reference.rs exports both the map
// and designation results. The same click must give the same preview here.
const dir = join(import.meta.dirname, "../../testdata/reference/area");
const st = new StaticInfo(fromBinary(StaticDataSchema, readFileSync(join(dir, "designation.static.bin"))));
const board: {
  control: number[];
  faction: number;
  cases: { task: Task; expected: Mission | null; areaHash?: string }[];
} = JSON.parse(readFileSync(join(dir, "designation.json"), "utf8"));
const front = (seed: number): Task => ({ kind: TaskKind.FRONT, provinces: [seed] });
const destroy = (seed: number): Task => ({ kind: TaskKind.DESTROY, provinces: [seed] });
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });
const preview = (task: Task) => designate(st, board.control, board.faction, task);
const check = (queue: Mission[], task: Task, index = -1) => checkTask(st, queue, task, preview(task), index);

describe("designation on actual territory", () => {
  it.each(board.cases)("matches the server for $task", ({ task, expected, areaHash: hash }) => {
    const before = structuredClone({ control: board.control, task });
    const mission = preview(task);
    expect(mission).toEqual(expected);
    if (task.kind === TaskKind.DESTROY && mission) expect(String(areaHash(mission))).toBe(hash);
    else expect(hash).toBeUndefined();
    expect({ control: board.control, task }).toEqual(before);
  });

  it("includes all four bytes of every province ID in the same order as the server", () => {
    const mission = { ...preview(destroy(0))!, territory: [0, 256, 65536], targets: [65537, 0xffffffff] };
    expect(areaHash(mission)).toBe(0x449f0c6182338d7en);
  });

  it("includes every hostile side of a friendly corridor and excludes separate fronts", () => {
    const m = preview(front(36))!;
    expect(m.borders).toHaveLength(10);
    expect(m.borders.filter((b) => b.friendly === 36).map((b) => b.hostile)).toEqual([26, 46]);
    expect(m.borders.some((b) => b.friendly === 4)).toBe(false);
  });

  it("does not give a later order any predicted conquests", () => {
    const mainland = preview(destroy(5))!;
    expect(mainland.kind).toBe(MissionKind.MAINLAND);
    expect(check([mainland], front(5))).toBe(RejectReason.INVALID_LINE);
    expect(check([mainland], front(4))).toBeNull();
    expect(preview(destroy(59))!.kind).toBe(MissionKind.POCKET);
    expect(preview(destroy(0))!.targets).toEqual(preview(destroy(59))!.targets);
  });

  it("requires a single click on land and accepts an explicit mixed occupation", () => {
    for (const kind of [TaskKind.FRONT, TaskKind.DESTROY]) {
      for (const provinces of [[], [4, 5], [-1], [60]]) expect(preview({ kind, provinces })).toBeNull();
    }
    expect(preview(occupy(59, 0, 0, 4))?.targets).toEqual([0, 4, 59]);
    expect(check([], occupy())).toBe(RejectReason.INVALID_TARGET);
    expect(check([], occupy(2, 60))).toBe(RejectReason.INVALID_TARGET);
  });
});

describe("queued missions", () => {
  const line = preview(front(4))!;
  it.each([occupy(0), destroy(1)])("keeps persistent $kind at the end even after editing", (task) => {
    const tail = preview(task)!;
    expect(persistent(tail)).toBe(true);
    expect(check([line], task)).toBeNull();
    expect(check([line, tail], front(4))).toBe(RejectReason.PERSISTENT);
    expect(check([line, line], task, 0)).toBe(RejectReason.PERSISTENT);
    expect(check([line, line], task, 1)).toBeNull();
    expect(check([line, tail], destroy(5), 1)).toBeNull();
  });

  it("counts the current mission separately and permits edits at the limit", () => {
    const full = Array<Mission>(st.maxQueued + 1).fill(line);
    expect(check(full.slice(1), front(4))).toBeNull();
    expect(check(full, front(4))).toBe(RejectReason.PLAN_FULL);
    expect(check(full, front(35), 0)).toBeNull();
    expect(check(full, front(35), full.length)).toBe(RejectReason.NO_OBJECTIVE);
  });

  it("only allows empty input when erasing an occupation and locks confirmed failures", () => {
    expect(check([line], occupy(), 0)).toBe(RejectReason.INVALID_TARGET);
    expect(check([line, preview(occupy(4))!], occupy(), 1)).toBeNull();
    const failed = { ...line, kind: MissionKind.BREACHED, borders: [] };
    expect(check([line, failed], destroy(5), 1)).toBe(RejectReason.NO_OBJECTIVE);
  });
});
