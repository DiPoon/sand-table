/// <reference types="node" />
import { fromBinary } from "@bufbuild/protobuf";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { checkTask, covers, designate, nationNames, persistent, shared } from "./area";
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
    const b = among(destroy(5))!;
    expect(b.kind).toBe(MissionKind.MAINLAND);
    expect(b.targets.every((p) => nations.board.control[p] === 2)).toBe(true);
    // c's land beside b is not taken, and c's mainland is the small piece with the factories.
    expect(among(destroy(10))!.kind).toBe(MissionKind.POCKET);
    expect(among(destroy(48))!.kind).toBe(MissionKind.MAINLAND);
    expect(among(destroy(0))!.targets).toEqual([25, 26]);
    expect(among(destroy(7))!.targets).toEqual([]);
  });

  it("takes every hostile border of the own land clicked, at whatever province", () => {
    const m = preview(front(36))!;
    expect(m.everyone).toBe(true);
    expect(m.nations).toEqual([]);
    expect(m.borders).toHaveLength(15);
    // Both sides of the corridor, and the border it does not touch.
    expect(m.borders.filter((b) => b.friendly === 36).map((b) => b.hostile)).toEqual([26, 46]);
    expect(m.borders.some((b) => b.friendly === 4)).toBe(true);
    expect(preview(front(0))).toEqual(m);
  });

  it("takes only the borders with the enemy land clicked, at whatever province", () => {
    const { control } = nations.board;
    const b = among(front(5))!;
    expect(b.everyone).toBe(false);
    expect(b.nations).toEqual([2]);
    expect(b.borders.every((e) => control[e.friendly] === 1 && control[e.hostile] === 2)).toBe(true);
    // Another piece of the same nation is another front, and so is unclaimed land.
    expect(among(front(25))!.borders.every((e) => e.hostile === 25)).toBe(true);
    expect(b.borders.some((e) => e.hostile === 25)).toBe(false);
    expect(among(front(61))!.borders.every((e) => control[e.hostile] === 0)).toBe(true);
    // The front of our own land there has them all.
    const whole = among(front(0))!.borders;
    for (const seed of [5, 25]) {
      const part = among(front(seed))!.borders.filter((e) => whole.some((w) => w.friendly === e.friendly));
      expect(part.length).toBeGreaterThan(0);
      for (const e of part) expect(whole).toContainEqual(e);
    }
  });

  it("does not give a later order any predicted conquests", () => {
    const mainland = preview(destroy(5))!;
    expect(mainland.kind).toBe(MissionKind.MAINLAND);
    // The front after it is along the border as it is now.
    expect(check([mainland], front(5))).toBeNull();
    expect(preview(front(5))!.borders.every((b) => board.control[b.hostile] !== board.faction)).toBe(true);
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
    const named = (task: Task) => missionName(among(task)!, nationNames(nations.st, among(task)!));
    const [b, c] = [2, 3].map((id) => nations.st.faction(id)!.name || nations.st.faction(id)!.key);
    expect(named(front(7))).toBe("전체 국경 전선");
    expect(named(front(5))).toBe(`${b} 전선`);
    expect(named(front(10))).toBe(`${c} 전선`);
    expect(named(front(61))).toBe("주인 없는 땅 전선");
    expect(named(destroy(5))).toBe(`${b} 본토 섬멸`);
    expect(named(destroy(61))).toBe("주인 없는 땅 포위 지역 섬멸");
    expect(named(destroy(0))).toBe("포위 지역 소탕");
    expect(named(occupy(0))).toBe("지역 점령");
  });
});

describe("notice of an old plan whose target is unknown", () => {
  it("speaks of the orders left only when there are some", () => {
    expect(S.armyNews.unknown("A", true)).toContain("남은 명령은 실행 버튼으로 재개");
    expect(S.armyNews.unknown("A", false)).not.toContain("남은 명령");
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

describe("orders for the same land", () => {
  const mission = (kind: MissionKind, more: object = {}) => ({ kind, targets: [], territory: [], borders: [], nations: [], everyone: false, ...more });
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
    expect(shared(front([1, 5], [1, 6], [2, 6], [3, 7]), front([1, 9], [3, 7]))).toBe(2);
    expect(shared(front([1, 5]), front([2, 5]))).toBe(0);
    expect(shared(front([1, 5]), mission(MissionKind.OCCUPY, { targets: [1] }))).toBe(0);
  });
});
