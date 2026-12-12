// Drawing tools make ordinary tasks. Nothing about a stroke, brush size or
// fill seed is needed once a task has been sent.

import { flood, isFront, newFront, type Picture, sorted } from "./area";
import { type Command, TaskKind, Wait } from "./gen/sandtable/v1/sandtable_pb";
import type { Army, StaticInfo, Task } from "./store";

export type Tool = "pencil" | "brush" | "fill";
export type Pencil = TaskKind.TRACKING | TaskKind.FIXED;

export type ArmyCommand =
  | { case: "queueOrder"; value: { armyId: number; task: Task } }
  | { case: "startOperations"; value: { armyId: number } }
  | { case: "cancelOrders"; value: { armyId: number } }
  | { case: "setCommander"; value: { armyId: number; commander: number } };

interface Pending {
  cmd: ArmyCommand;
  applyTick: number; // -1 until accepted
}

/**
 * While paused, many commands can be sent before the next view. Replay only
 * the outstanding changes on the latest view so rejection of one command
 * never restores a stale snapshot of the queue.
 */
export class Plans {
  private pending = new Map<number, Pending>();

  /** Welcome lists accepted commands in receipt order, without their old session's sequence numbers. */
  restore(commands: readonly Command[], snapshotTick: number) {
    this.clear();
    const applyTick = snapshotTick + 1;
    let key = -1; // New commands always have positive client sequences.
    for (const { cmd } of commands) {
      if (!cmd.case || cmd.case === "moveDivision") continue;
      if (cmd.case === "queueOrder") {
        const { armyId, task } = cmd.value;
        if (!task) continue;
        const order: ArmyCommand = {
          case: "queueOrder",
          value: { armyId, task: { kind: task.kind, provinces: [...task.provinces] } },
        };
        this.pending.set(key--, { cmd: order, applyTick });
      } else {
        this.pending.set(key--, { cmd, applyTick });
      }
    }
  }

  sent(seq: number, cmd: ArmyCommand) {
    this.pending.set(seq, { cmd, applyTick: -1 });
  }

  accepted(seq: number, applyTick: number) {
    const p = this.pending.get(seq);
    if (p) p.applyTick = applyTick;
  }

  rejected(seq: number): boolean {
    return this.pending.delete(seq);
  }

  reached(tick: number) {
    for (const [seq, p] of this.pending) if (p.applyTick >= 0 && tick >= p.applyTick) this.pending.delete(seq);
  }

  clear() {
    this.pending.clear();
  }

  orders(army: Army): Army {
    let out = army;
    for (const { cmd } of this.pending.values()) {
      if (cmd.value.armyId !== army.id) continue;
      if (out === army) out = { ...army, queue: [...army.queue] };
      switch (cmd.case) {
        case "queueOrder": {
          const { task } = cmd.value;
          if (!out.queue.length) out.wait = task.kind === TaskKind.OCCUPY ? Wait.START : Wait.UNSPECIFIED;
          if (isFront(task.kind) && !out.queue.length) out.front = newFront(task);
          else out.queue.push(task);
          break;
        }
        case "startOperations":
          out.running = true;
          if (out.wait === Wait.START) out.wait = Wait.UNSPECIFIED;
          break;
        case "cancelOrders":
          out.front = null;
          out.queue = [];
          out.running = false;
          out.readyTick = 0;
          out.wait = Wait.UNSPECIFIED;
          break;
        case "setCommander":
          out.commander = cmd.value.commander;
          break;
      }
    }
    return out;
  }
}

/**
 * A pencil records the ordered walk, including mistakes. A brush collects a
 * set of foreign provinces within size - 1 edges of each touched cell. A fill
 * locks the preview at pointer down, even if the surroundings change.
 */
export class Stroke {
  private readonly touched = new Set<number>();
  private readonly cells: number[] = [];

  constructor(
    private readonly st: StaticInfo,
    private readonly picture: Picture,
    readonly tool: Tool,
    private readonly pencil: Pencil,
    private readonly size: number,
  ) {}

  add(province: number) {
    if (this.tool === "pencil") {
      if (this.cells.at(-1) !== province) this.cells.push(province);
      return;
    }
    if (this.tool === "fill") {
      if (this.touched.size) return;
      this.touched.add(province);
      for (const p of flood(this.st, this.picture, province)) this.cells.push(p);
      return;
    }
    if (this.touched.has(province) || !this.st.passable(province)) return;
    this.touched.add(province);
    let layer = [province];
    const footprint = new Set(layer);
    for (let i = 1; i < this.size; i++) {
      const next: number[] = [];
      for (const p of layer) {
        for (const q of this.st.neighbours[p]) {
          if (!this.st.passable(q) || footprint.has(q)) continue;
          footprint.add(q);
          next.push(q);
        }
      }
      layer = next;
    }
    for (const p of footprint) if (this.picture.control[p] !== this.picture.faction) this.cells.push(p);
  }

  task(): Task {
    return this.tool === "pencil"
      ? { kind: this.pencil, provinces: [...this.cells] }
      : { kind: TaskKind.OCCUPY, provinces: sorted(new Set(this.cells)) };
  }
}
