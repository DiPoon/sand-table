/// <reference types="node" />
import { fromBinary } from "@bufbuild/protobuf";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { checkTask, designate, nationNames, persistent } from "./area";
import { missionName, S } from "./strings";
import { RejectReason, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind, TaskKind } from "./gen/sandtable/v1/staff_pb";
import { type Mission, StaticInfo, type Task } from "./store";

// The Rust test in crates/proto/tests/area_reference.rs exports both the map
// and designation results. The same click must give the same preview here.
const dir = join(import.meta.dirname, "../../testdata/reference/area");
interface Board {
  control: number[];
  factories: number[];
  faction: number;
  cases: { task: Task; expected: Mission | null }[];
}
function load(name: string): { st: StaticInfo; board: Board } {
  const st = new StaticInfo(fromBinary(StaticDataSchema, readFileSync(join(dir, `${name}.static.bin`))));
  return { st, board: JSON.parse(readFileSync(join(dir, `${name}.json`), "utf8")) };
}
const { st, board } = load("designation");
// Three nations: 7 touches b and c, 25 and 26 are b and c shut in by us,
// 48 and 49 are c shut in by us and its mainland, for they hold the most factories.
const nations = load("nations");
const front = (seed: number): Task => ({ kind: TaskKind.FRONT, provinces: [seed] });
const destroy = (seed: number): Task => ({ kind: TaskKind.DESTROY, provinces: [seed] });
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });
const preview = (task: Task) => designate(st, board.control, board.factories, board.faction, task);
const check = (queue: Mission[], task: Task, index = -1) => checkTask(st, queue, task, preview(task), index);
const among = (task: Task) =>
  designate(nations.st, nations.board.control, nations.board.factories, nations.board.faction, task);

describe("designation on actual territory", () => {
  it.each(board.cases)("matches the staff for $task", ({ task, expected }) => {
    const before = structuredClone({ control: board.control, task });
    expect(preview(task)).toEqual(expected);
    expect({ control: board.control, task }).toEqual(before);
  });

  it.each(nations.board.cases)("matches the staff among three nations for $task", ({ task, expected }) => {
    expect(among(task)).toEqual(expected);
  });

  it("takes only the clicked nation, and the mainland by its factories", () => {
    expect(among(front(7))!.nations).toEqual([2, 3]);
    expect(among(front(3))!.nations).toEqual([2]);
    // Neither c nor the unclaimed land beside it is taken.
    expect(among(front(3))!.borders.every((b) => nations.board.control[b.hostile] === 2)).toBe(true);
    const b = among(destroy(5))!;
    expect(b.kind).toBe(MissionKind.MAINLAND);
    expect(b.targets.every((p) => nations.board.control[p] === 2)).toBe(true);
    // c's land beside b is not taken, and c's mainland is the small piece with the factories.
    expect(among(destroy(10))!.kind).toBe(MissionKind.POCKET);
    expect(among(destroy(48))!.kind).toBe(MissionKind.MAINLAND);
    expect(among(destroy(0))!.targets).toEqual([25, 26]);
    expect(among(destroy(7))!.targets).toEqual([]);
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

describe("names of the nations in the plan", () => {
  it("names the nations of a front or a destroy, and the unclaimed land", () => {
    const named = (task: Task) => missionName(among(task)!.kind, nationNames(nations.st, among(task)!));
    const [b, c] = [2, 3].map((id) => nations.st.faction(id)!.name || nations.st.faction(id)!.key);
    expect(named(front(7))).toBe(`${b}, ${c} 전선`);
    expect(named(destroy(5))).toBe(`${b} 본토 섬멸`);
    expect(named(destroy(61))).toBe("주인 없는 땅 포위 지역 섬멸");
    expect(named(destroy(0))).toBe("포위 지역 소탕");
    expect(named(occupy(0))).toBe("지역 점령");
  });
});

describe("notice of an old plan whose target is unknown", () => {
  it("speaks of the orders left only when there are some", () => {
    expect(S.targetUnknown("A", true)).toContain("남은 명령은 실행 버튼으로 재개");
    expect(S.targetUnknown("A", false)).not.toContain("남은 명령");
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
