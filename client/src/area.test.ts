import { describe, expect, it, vi } from "vitest";
import { create } from "@bufbuild/protobuf";
import { checkTask, Designator, nationNames, persistent } from "./area";
import { missionName, S } from "./strings";
import { LaneSchema, RejectReason } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind, TaskKind } from "./gen/sandtable/v1/staff_pb";
import type { Staff } from "./staff";
import { type Mission, StaticInfo, type Task } from "./store";
import { designatorOf, gridEdges, mapOf } from "./testkit";

// What is designated where is the business of crates/staff, and tested there. Here it is whether the
// question and the answer come through, and what the page does with them.

/** Provinces held by 1, 2, 3 or nobody (0), and the levels of the factories. */
async function boardOf(width: number, height: number, nations: number, control: number[], factories: number[]) {
  const map = mapOf({
    terrains: [{ passable: true, moveCost: 1000n }],
    provinces: control.map(() => ({})),
    edges: gridEdges(width, height),
    factions: Array.from({ length: nations }, (_, i) => ({ key: `f${i + 1}`, name: `Faction ${i + 1}` })),
    maxQueued: 7,
  });
  const provinces = control.map((controller, i) => ({ controller, factory: factories[i], hub: 0 }));
  const designator = await designatorOf(map);
  return { st: new StaticInfo(map), control, provinces, designate: (task: Task) => designator.designate(provinces, 1, task) as Mission | null };
}

// Two nations, 10 × 6: columns 0–4 and the row of 35 are ours, which cuts the land of 2 into its
// mainland above, with the factories, and a pocket below.
const two = Array.from({ length: 60 }, (_, i) => (i % 10 < 5 || (i >= 35 && i < 40) ? 1 : 2));
const board = await boardOf(10, 6, 2, two, two.map((owner, i) => Number(owner === 2 && i < 35 && i % 10 === 9)));
// Three nations, 12 × 6: 7 touches b and c, 25 and 26 are b and c shut in by us, 48 and 49 are c
// shut in by us and its mainland, for they hold the most factories. Nobody holds 61, beside them.
const three = Array.from({ length: 72 }, (_, i) => 1 + Math.floor((i % 12) / 4));
Object.assign(three, { 7: 1, 25: 2, 26: 3, 48: 3, 49: 3, 61: 0 });
const nations = await boardOf(12, 6, 3, three, three.map((_, i) => (i === 48 || i === 49 ? 9 : i === 25 || i === 26 ? 0 : Number(i % 12 === 5 || i % 12 === 10))));
const { st } = board;
const front = (seed: number): Task => ({ kind: TaskKind.FRONT, provinces: [seed] });
const destroy = (seed: number): Task => ({ kind: TaskKind.DESTROY, provinces: [seed] });
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });
const preview = board.designate;
const among = nations.designate;
const check = (queue: Mission[], task: Task, index = -1) => checkTask(st, queue, task, preview(task), index);

describe("designation on actual territory", () => {
  it("takes only the clicked nation, and the mainland by its factories", () => {
    const b = among(destroy(5))!;
    expect(b.kind).toBe(MissionKind.MAINLAND);
    expect(b.targets.every((p) => nations.control[p] === 2)).toBe(true);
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
    const { control } = nations;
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
    expect(preview(front(5))!.borders.every((b) => board.control[b.hostile] !== 1)).toBe(true);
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

describe("the staff on the page", () => {
  const task = front(0);
  const map = mapOf({ terrains: [{ passable: true, moveCost: 1000n }], provinces: [{}, {}], edges: gridEdges(2, 1), factions: [{ key: "a" }, { key: "b" }] });
  const ground = (a: number, b: number) => [{ controller: a, factory: 0, hub: 0 }, { controller: b, factory: 0, hub: 0 }];

  it("answers about the ground it is asked with, never an earlier one", async () => {
    const designator = await designatorOf(map);
    expect(designator.designate(ground(1, 2), 1, task)!.borders).toEqual([{ friendly: 0, hostile: 1 }]);
    expect(designator.designate(ground(1, 1), 1, task)).toBeNull();
    expect(designator.designate(ground(2, 1), 1, task)!.borders).toEqual([{ friendly: 1, hostile: 0 }]);
    expect(designator.designate(ground(2, 1), 2, task)!.borders).toEqual([{ friendly: 0, hostile: 1 }]);
    // Until somebody has joined, and while the view is of another map.
    expect(designator.designate(ground(1, 2), 0, task)).toBeNull();
    expect(designator.designate([], 1, task)).toBeNull();
  });

  it("cannot tell until it is there, and asks again for one that did not come or that failed", async () => {
    vi.useFakeTimers({ toFake: ["performance"] });
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const good = await designatorOf(map);
      const staff = (good as unknown as { staff: Staff }).staff;
      let tries = 0;
      let told = 0;
      const designator = new Designator();
      const load = async () => {
        if (++tries === 1) throw new Error("no file");
        if (tries === 2) return { chart() {}, designate() { throw new Error("stopped"); } } as unknown as Staff;
        return staff;
      };
      const ask = () => designator.designate(ground(1, 2), 1, task);
      designator.setMap(map);
      expect(designator.failed).toBe(false);
      designator.start(load, () => told++);
      await vi.waitFor(() => expect(warn).toHaveBeenCalledTimes(1));
      expect([designator.failed, told]).toEqual([true, 1]); // so that it can be said
      expect(ask()).toBeUndefined();
      expect(tries).toBe(1); // not at every move of the pointer
      vi.advanceTimersByTime(2500);
      expect(ask()).toBeUndefined();
      await vi.waitFor(() => expect(told).toBe(2));
      expect(designator.failed).toBe(false);
      expect(ask()).toBeUndefined(); // it stops on the question
      expect(designator.failed).toBe(true);
      vi.advanceTimersByTime(2500);
      expect(ask()).toBeUndefined();
      await vi.waitFor(() => expect(told).toBe(3));
      expect(ask()!.borders).toHaveLength(1); // with the map, which the new one was given again
    } finally {
      vi.useRealTimers();
      warn.mockRestore();
    }
  });

  it("leaves the place in the plan to be looked at while it cannot tell", () => {
    const line = preview(front(4))!;
    expect(checkTask(st, [line], front(4), undefined)).toBeNull();
    expect(checkTask(st, [preview(occupy(4))!], front(4), undefined)).toBe(RejectReason.PERSISTENT);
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

describe("the coast a front guards", () => {
  // Land of ours, two seas, and theirs: 0 1 2 | 3 | 4 | 5, and 6 by a sea of its own.
  const map = mapOf({
    terrains: [{ passable: true, moveCost: 1000n }, { passable: false, sea: true, moveCost: 1000n }],
    provinces: [{}, {}, {}, { terrain: 1 }, { terrain: 1 }, {}, { terrain: 1 }],
    edges: [{ a: 0, b: 1, distance: 40n }, { a: 1, b: 2, distance: 40n }],
    lanes: [[1, 3], [2, 3], [3, 4], [4, 5], [5, 6]].map(([a, b]) => create(LaneSchema, { a, b, distance: 40n })),
    factions: [{ key: "a" }, { key: "b" }],
  });
  const ground = [1, 1, 1, 0, 0, 2, 0].map((controller, i) => ({ controller, factory: Number(i === 1), hub: Number(i === 1) }));
  const st = new StaticInfo(map);
  const named = (m: Mission) => missionName(m, nationNames(st, m));

  it("comes with a front of the own land and of the sea, and is told apart by name", async () => {
    const designator = await designatorOf(map);
    const land = designator.designate(ground, 1, front(0))!;
    expect(land).toMatchObject({ everyone: true, shore: false, ports: [1], coast: [2], borders: [] });
    const sea = designator.designate(ground, 1, front(3))!;
    expect(sea).toMatchObject({ everyone: false, shore: true, ports: [1], coast: [2], borders: [] });
    expect([named(land), named(sea)]).toEqual(["해안 전선", "해안 전선"]);
    expect(named({ ...land, borders: [{ friendly: 0, hostile: 9 }] })).toBe("국경과 해안 전선");
    // A sea without land of ours beside it.
    expect(designator.designate(ground, 1, front(6))).toBeNull();
    // Without its hub it is a province by the sea with a factory.
    const razed = ground.map((p) => ({ ...p, hub: 0 }));
    expect(designator.designate(razed, 1, front(0))).toMatchObject({ ports: [], coast: [1, 2] });
  });

  it("is told in provinces and ports", () => {
    expect(S.front(12, 0, 0)).toBe("국경 12칸");
    expect(S.front(37, 5, 0)).toBe("국경 37칸, 값진 항구 5곳");
    expect(S.front(0, 8, 40)).toBe("값진 항구 8곳, 나머지 해안 40칸");
    expect(S.front(0, 0, 3)).toBe("해안 3칸");
    expect(S.front(0, 0, 0)).toBe("남은 곳 없음");
    expect(S.coastCoverage(0, false, true, 5, 49)).toBe("항구에 모두 배치 · 그 밖의 해안 5/49칸에 배치");
    expect(S.coastCoverage(0, true, true, 0, 60)).toBe("국경과 맡은 항구에 모두 배치 · 그 밖의 해안 0/60칸에 배치");
    expect(S.coastCoverage(2, true, false, 0, 0)).toBe("사단 없는 곳 2칸");
    expect(S.emptyPorts(["카디프", "글래스고"])).toBe("비어 있는 항구: 카디프, 글래스고");
    expect(S.portNames(["런던", "카디프"])).toBe(" · 항구는 런던, 카디프");
    expect(S.portNames(["a", "b", "c", "d", "e"])).toBe("");
    expect(S.reaches(8, 3, 49)).toBe(" · 사단 8개로 항구 3곳과 해안 5칸쯤");
    expect(S.reaches(2, 3, 49)).toBe(" · 사단 2개로 항구 2곳쯤");
  });
});
