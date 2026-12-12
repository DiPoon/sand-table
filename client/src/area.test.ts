/// <reference types="node" />
import { fromBinary } from "@bufbuild/protobuf";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { type ArmyStages, checkLine, checkStages, closingPath, inside, lineArea, pocket, pointAt, projection, refusedLine, stageAreas } from "./area";
import { Execution, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { type Stage, StaticInfo } from "./store";

// The server writes these boards (crates/proto/tests/area_reference.rs, `make
// reference`): the client must take the same ground as the server.
const DIR = join(import.meta.dirname, "../../testdata/reference/area");

interface Board {
  control: number[];
  lines: { faction: number; provinces: number[]; check: "ok" | "end" | "closing"; closing: number[] | null; area: number[] }[];
  pockets: { faction: number; province: number; kind: "ours" | "trapped" | "mainland" | "outOfReach"; area: number[] }[];
  armies?: { id: number; faction: number; executing: number; stages: Stage[]; area: number[] | null }[];
  projections?: { army: number; k: number; control: number[] }[];
}

const boards = readdirSync(DIR)
  .filter((f) => f.endsWith(".json"))
  .map((f) => f.slice(0, -".json".length))
  .sort();

describe("the preview takes the ground the server takes", () => {
  it("has the boards", () => {
    expect(boards).toEqual(["around", "generated", "halves", "hang", "islands", "lake", "projection", "road", "tail", "wedge", "wedge-bridge"]);
  });

  for (const name of boards) {
    it(name, () => {
      const st = new StaticInfo(fromBinary(StaticDataSchema, readFileSync(join(DIR, `${name}.static.bin`))));
      const board = JSON.parse(readFileSync(join(DIR, `${name}.json`), "utf8")) as Board;
      for (const line of board.lines) {
        const at = `${name} ${JSON.stringify(line.provinces)}`;
        expect(checkLine(st, board.control, line.faction, line.provinces) ?? "ok", at).toBe(line.check);
        expect(closingPath(st, board.control, line.faction, line.provinces), at).toEqual(line.closing);
        expect(lineArea(st, board.control, line.faction, line.provinces), at).toEqual(line.area);
      }
      for (const p of board.pockets) {
        const found = pocket(st, board.control, p.faction, p.province);
        const at = `${name} pocket ${p.province}`;
        expect(found.kind, at).toBe(p.kind);
        expect("area" in found ? found.area : [], at).toEqual(p.area);
      }
      // The projected picture P(A, k) over several armies (one running with its area set).
      const armies: ArmyStages[] = (board.armies ?? []).map((a) => ({ id: a.id, executing: a.executing as Execution, stages: a.stages, area: a.area }));
      for (const p of board.projections ?? []) {
        const army = armies.find((a) => a.id === p.army)!;
        expect(projection(st, board.control, 1, armies, p.army, army.stages, p.k), `${name} P(${p.army}, ${p.k})`).toEqual(p.control);
      }
    });
  }
});

describe("inside", () => {
  it("counts a point on an edge out, as the server does", () => {
    const square: [number, number][] = [
      [0, 0],
      [10, 0],
      [10, 10],
      [0, 10],
    ];
    expect(inside(square, [5, 5])).toBe(true);
    expect(inside(square, [15, 5])).toBe(false);
    expect(inside([[0, 0], [10, 0], [20, 0], [10, 0]], [10, 5])).toBe(false);
  });
});

/** A board's static data and starting control. */
function load(name: string): { st: StaticInfo; control: number[] } {
  const st = new StaticInfo(fromBinary(StaticDataSchema, readFileSync(join(DIR, `${name}.static.bin`))));
  const board = JSON.parse(readFileSync(join(DIR, `${name}.json`), "utf8")) as Board;
  return { st, control: board.control };
}

/** The 10×6 board "halves": columns 0–4 are ours. Province ID is y × 10 + x. */
const at = (x: number, y: number) => y * 10 + x;
const column = (x: number) => [0, 1, 2, 3, 4, 5].map((y) => at(x, y));
const line = (provinces: number[]): Stage => ({ kind: "line", provinces });
const road = (y: number) => line([4, 5, 6, 7, 8, 9, 8, 7, 6, 5, 4].map((x) => at(x, y)));
const army = (id: number, stages: Stage[] = [], area: number[] | null = null): ArmyStages => ({
  id,
  executing: area ? Execution.OFFENSIVE : Execution.HOLD,
  stages,
  area,
});
const sorted = (xs: number[]) => [...xs].sort((a, b) => a - b);

describe("stages set one after another", () => {
  it("a later stage is drawn as if the ones before it were done", () => {
    const { st, control } = load("halves");
    const stages = [line(column(7)), line(column(8))];
    const areas = stageAreas(st, control, 1, [army(1)], army(1), stages);
    expect(areas[0]).toEqual({ area: sorted([5, 6, 7].flatMap(column)), computed: true });
    expect(areas[1]).toEqual({ area: sorted(column(8)), computed: true });
  });

  it("the running first stage is drawn with the area the server set", () => {
    const { st, control } = load("halves");
    const first = line(column(7));
    const running = army(1, [first], [at(4, 0), at(5, 0)]);
    const areas = stageAreas(st, control, 1, [running], running, [first]);
    // Only what is not ours yet is filled: (4, 0) is ours.
    expect(areas[0]).toEqual({ area: [at(5, 0)], computed: false });
  });

  it("a pocket another army will cut off counts only once that army has the line (the view's stages, not what was sent)", () => {
    const { st, control } = load("halves");
    const pocket: Stage = { kind: "pocket", provinces: [at(7, 0)] };
    // Army 2 has the road in the view: the top is cut off once it is done.
    expect(checkStages(st, control, 1, [army(1), army(2, [road(2)])], 1, [], [pocket])).toBeNull();
    // Army 2's road only sent, not yet applied: it is not in the armies the picture is made of.
    expect(checkStages(st, control, 1, [army(1), army(2)], 1, [], [pocket])).toEqual({ index: 0, fault: { kind: "notTrapped" } });
  });

  it("the mainland can be pointed at: the whole lump, without anything to cut it off", () => {
    const { st, control } = load("halves");
    const mainland: Stage = { kind: "mainland", provinces: [at(7, 0)] };
    expect(checkStages(st, control, 1, [army(1)], 1, [], [mainland])).toBeNull();
    const whole = sorted([5, 6, 7, 8, 9].flatMap(column));
    expect(stageAreas(st, control, 1, [army(1)], army(1), [mainland])).toEqual([{ area: whole, computed: true }]);
    // Behind a road: the lump on its side only.
    const [, after] = stageAreas(st, control, 1, [army(1)], army(1), [road(2), { kind: "mainland", provinces: [at(7, 4)] }]);
    expect(after.area).toEqual(sorted([3, 4, 5].flatMap((y) => [5, 6, 7, 8, 9].map((x) => at(x, y)))));
  });

  it("ground a road just sent for another army will cut off can not be pointed at until it is applied", () => {
    const { st, control } = load("halves");
    const view = [army(1), army(2)];
    const sent = [army(1), army(2, [road(2)])];
    const point = (armies: ArmyStages[], later: ArmyStages[], p: number) => pointAt(st, control, 1, armies, later, 1, [], p);
    expect(point(view, sent, at(7, 0))).toEqual({ kind: "unsettled" }); // it will be cut off
    expect(point(view, sent, at(7, 2))).toEqual({ kind: "unsettled" }); // it will be ours
    expect(point(view, sent, at(7, 4)).kind).toBe("mainland"); // either way
    expect(point(sent, sent, at(7, 0)).kind).toBe("trapped");
    // An army already attacking along another line, just given the road instead: the old line's ground does not count.
    const other = [line(column(6)), column(5).concat(column(6))] as const;
    const busy = [army(1), army(2, [other[0]], sorted(other[1]))];
    const turned = [army(1), army(2, [road(2)], sorted(other[1]))];
    expect(point(busy, turned, at(7, 0))).toEqual({ kind: "unsettled" });
    // The same for the army pointing: its own first line changed, its old ground gone.
    const own = (p: number) => pointAt(st, control, 1, busy, turned, 2, [road(2)], p);
    expect(own(at(7, 0)).kind).toBe("trapped");
    // Taking the road back, sent but not applied: it would no longer be cut off.
    expect(point(sent, view, at(7, 0))).toEqual({ kind: "unsettled" });
  });

  it("a stage the army already holds is not checked again", () => {
    const { st, control } = load("halves");
    const open = line([at(4, 2), at(5, 2), at(6, 2)]);
    expect(checkStages(st, control, 1, [army(1)], 1, [], [open])).toEqual({ index: 0, fault: { kind: "open", why: "end" } });
    expect(checkStages(st, control, 1, [army(1, [open])], 1, [open], [open, line(column(7))])).toBeNull();
  });

  it("names why the server refused a line: the end first, then the closing path", () => {
    const halves = load("halves");
    const open = line([at(4, 2), at(5, 2), at(6, 2)]);
    expect(refusedLine(halves.st, halves.control, 1, [army(1)], 1, [], [open, line(column(7))])).toBe("end");
    // The same line after one that takes the ground beside it is fine: nothing is found.
    expect(refusedLine(halves.st, halves.control, 1, [army(1)], 1, [], [line(column(7)), open])).toBeNull();
    expect(refusedLine(halves.st, halves.control, 1, [army(1)], 1, [], [line(column(7))])).toBeNull();
    const islands = load("islands");
    const across = line([0, 1, 2, 3, 4, 5, 6, 7].map((y) => y * 10 + 5));
    expect(refusedLine(islands.st, islands.control, 1, [army(1)], 1, [], [across])).toBe("closing");
  });
});
