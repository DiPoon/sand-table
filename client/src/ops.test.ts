import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { checkTask, projection } from "./area";
import { RejectReason, StaticDataSchema, TaskKind, Wait } from "./gen/sandtable/v1/sandtable_pb";
import { Plans, Stroke, type ArmyCommand } from "./ops";
import { type Army, StaticInfo, type Task } from "./store";

// Columns 0–1 are ours. Province 3 is unclaimed land, 9 is water.
//   0  1 | 2  3  4  5
//   6  7 | 8  ~ 10 11
const control = [1, 1, 2, 0, 3, 3, 1, 1, 2, 0, 3, 3];
const edges: { a: number; b: number }[] = [];
for (let a = 0; a < control.length; a++) {
  if (a % 6 < 5) edges.push({ a, b: a + 1 });
  if (a < 6) edges.push({ a, b: a + 6 });
}
const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }, { passable: false }],
  provinces: control.map((_, i) => ({ terrain: i === 9 ? 1 : 0 })),
  edges,
  maxQueued: 3,
}));
const front = { kind: TaskKind.TRACKING, original: [1, 7], current: [1, 7] };
const picture = (queue: Task[] = []) => projection(st, control, 1, { front, queue });
const occupy = (...provinces: number[]): Task => ({ kind: TaskKind.OCCUPY, provinces });

function draw(stroke: Stroke, ...path: number[]) {
  for (const p of path) stroke.add(p);
  return stroke.task();
}

describe("drawing tools", () => {
  it("keeps the pencil path in drawing order and ignores repeated samples in the same cell", () => {
    for (const kind of [TaskKind.FIXED, TaskKind.TRACKING] as const) {
      const pencil = new Stroke(st, picture(), "pencil", kind, 3);
      const task = draw(pencil, 7, 7, 6, 0, 0, 1);
      expect(task).toEqual({ kind, provinces: [7, 6, 0, 1] });
      expect(checkTask(st, picture(), 0, task)).toBeNull();
      expect(checkTask(st, picture(), 0, draw(pencil, 0))).toBe(RejectReason.INVALID_LINE);
      expect(task.provinces).toEqual([7, 6, 0, 1]);
    }
  });

  it("preserves gaps, off-map samples, water and foreign cells so invalid pencil strokes are refused", () => {
    const pencil = (...path: number[]) => draw(new Stroke(st, picture(), "pencil", TaskKind.TRACKING, 1), ...path);
    expect(pencil(0, 7).provinces).toEqual([0, 7]);
    expect(pencil(0, -1, 1).provinces).toEqual([0, -1, 1]);
    expect(checkTask(st, picture(), 0, pencil(9))).toBe(RejectReason.INVALID_LINE);
    expect(checkTask(st, picture(), 0, pencil(1, 2, 8, 7))).toBe(RejectReason.NOT_FRIENDLY);
  });

  it("expands the brush by passable edges, skipping friendly land and merging overlapping strokes", () => {
    const brush = (size: number) => new Stroke(st, picture(), "brush", TaskKind.FIXED, size);
    expect(draw(brush(1), 7, 8, 9, -1, 10, 8)).toEqual(occupy(8, 10));
    expect(draw(brush(2), 8)).toEqual(occupy(2, 8));
    expect(draw(brush(3), 8)).toEqual(occupy(2, 3, 8)); // 10 is two steps away only via water.
    expect(draw(brush(2), 4, 2, 4)).toEqual(occupy(2, 3, 4, 5, 8, 10));
  });

  it("sends the same sorted target set for brush and fill across national borders and unclaimed land", () => {
    const brush = draw(new Stroke(st, picture(), "brush", TaskKind.TRACKING, 1), 11, 10, 4, 5, 4, 3, 2, 8);
    const fill = draw(new Stroke(st, picture(), "fill", TaskKind.FIXED, 1), 8);
    expect(fill).toEqual(occupy(2, 3, 4, 5, 8, 10, 11));
    expect(brush).toEqual(fill);
    expect(checkTask(st, picture(), 0, fill)).toBeNull();
  });

  it("locks the fill to the first seed and the projected control at pointer down", () => {
    const after = picture([occupy(2, 3)]);
    const fill = new Stroke(st, after, "fill", TaskKind.TRACKING, 1);
    expect(draw(fill, 4)).toEqual(occupy(4, 5, 10, 11));
    after.control[3] = 0;
    after.control[2] = 2;
    expect(draw(fill, 8)).toEqual(occupy(4, 5, 10, 11));
    for (const first of [1, 9, -1]) {
      expect(draw(new Stroke(st, picture(), "fill", TaskKind.TRACKING, 1), first, 8)).toEqual(occupy());
    }
  });
});

const army = (init: Partial<Army> = {}): Army => ({
  id: 1,
  name: "First",
  commander: 1,
  readyTick: 0,
  front: null,
  queue: [],
  running: false,
  wait: Wait.UNSPECIFIED,
  ...init,
});
const queue = (task: Task): ArmyCommand => ({ case: "queueOrder", value: { armyId: 1, task } });

describe("outstanding army commands", () => {
  it("registers the first front immediately and queues later orders in send order while paused", () => {
    const plans = new Plans();
    const view = army();
    plans.sent(1, queue({ kind: TaskKind.TRACKING, provinces: [7, 1] }));
    expect(plans.orders(view)).toEqual(army({ front }));
    const first = occupy(2);
    const line = { kind: TaskKind.FIXED, provinces: [2, 1] };
    plans.sent(2, queue(first));
    plans.sent(3, queue(line));
    const paused = plans.orders(view);
    expect(paused).toEqual(army({ front, queue: [first, line], wait: Wait.START }));
    const after = projection(st, control, 1, paused);
    expect(after.front?.current).toEqual([1, 2]);
    expect(checkTask(st, after, paused.queue.length, occupy(3))).toBe(RejectReason.PLAN_FULL);
    plans.sent(4, { case: "startOperations", value: { armyId: 1 } });
    expect(plans.orders(view)).toEqual(army({ front, queue: [first, line], running: true }));
    expect(view).toEqual(army());
    const other = army({ id: 2 });
    expect(plans.orders(other)).toBe(other);
  });

  it("replays surviving commands on the latest view after acceptance or rejection", () => {
    const plans = new Plans();
    const rally = { kind: TaskKind.RALLY, provinces: [0] };
    const first = occupy(2);
    const view = army({ front, queue: [first], wait: Wait.CUT_OFF, readyTick: 11, running: true });
    plans.sent(7, queue(rally));
    plans.sent(8, queue(occupy(3)));
    plans.sent(9, { case: "setCommander", value: { armyId: 1, commander: 2 } });
    plans.accepted(7, 12);
    plans.reached(11);
    expect(plans.orders(view)).toEqual({ ...view, queue: [first, rally, occupy(3)], commander: 2 });
    expect(view.queue).toEqual([first]);
    plans.reached(12);
    const updated = army({ front, queue: [rally], readyTick: 16 });
    expect(plans.orders(updated).queue).toEqual([rally, occupy(3)]);
    expect(plans.rejected(8)).toBe(true);
    expect(plans.rejected(8)).toBe(false);
    expect(plans.orders(updated)).toEqual({ ...updated, commander: 2 });
    plans.clear();
    expect(plans.orders(updated)).toBe(updated);
  });

  it("erases the whole plan while preserving the commander, then accepts a fresh front", () => {
    const plans = new Plans();
    const view = army({ front, queue: [occupy(2)], running: true, wait: Wait.PARTIAL, readyTick: 14 });
    plans.sent(1, queue(occupy(3)));
    plans.sent(2, { case: "cancelOrders", value: { armyId: 1 } });
    expect(plans.orders(view)).toEqual(army());
    plans.sent(3, queue({ kind: TaskKind.FIXED, provinces: [0] }));
    expect(plans.orders(view)).toEqual(army({ front: { kind: TaskKind.FIXED, original: [0], current: [0] } }));
    expect(view.queue).toEqual([occupy(2)]);
  });
});
