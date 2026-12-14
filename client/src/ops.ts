// Commands sent but not yet visible in the server's view. A preview only
// changes the issuing organization's orders, never a province's control.

import { checkTask, designate, sorted } from "./area";
import { type Command, TaskKind, Wait } from "./gen/sandtable/v1/sandtable_pb";
import type { Army, Mission, StaticInfo, Store, Task } from "./store";

export type Tool = "front" | "occupy" | "destroy" | "sector";

export type ArmyCommand =
  | { case: "queueOrder"; value: { armyId: number; task: Task } }
  | { case: "replaceOrder"; value: { armyId: number; index: number; task: Task } }
  | { case: "startOperations"; value: { armyId: number } }
  | { case: "stopOperations"; value: { armyId: number } }
  | { case: "cancelOrders"; value: { armyId: number } }
  | { case: "moveArmy"; value: { armyId: number; destination: number } }
  | { case: "setCommander"; value: { armyId: number; commander: number } }
  | { case: "createField"; value: { armyId: number } }
  | { case: "disbandField"; value: { armyId: number } }
  | { case: "attachCorps"; value: { armyId: number; field: number } }
  | { case: "assignSector"; value: { armyId: number; province: number; corps: number } };

interface Pending {
  cmd: ArmyCommand;
  mission: Mission | null;
  applyTick: number; // -1 until accepted
}

export class Plans {
  private pending = new Map<number, Pending>();

  readonly #store: Store;

  constructor(store: Store) {
    this.#store = store;
  }

  /** The welcome lists accepted orders in receipt order, without sequence numbers. */
  restore(commands: readonly Command[], snapshotTick: number) {
    this.pending.clear();
    let key = -1; // New orders sent by the page use positive keys.
    for (const { cmd } of commands) {
      if (!cmd.case || cmd.case === "moveDivision") continue;
      if (cmd.case === "queueOrder" || cmd.case === "replaceOrder") {
        const { armyId, task } = cmd.value;
        if (!task) continue;
        const input = { kind: task.kind, provinces: [...task.provinces] };
        this.sent(key--, cmd.case === "queueOrder"
          ? { case: cmd.case, value: { armyId, task: input } }
          : { case: cmd.case, value: { armyId, index: cmd.value.index, task: input } }, snapshotTick + 1);
      } else this.sent(key--, cmd, snapshotTick + 1);
    }
  }

  sent(seq: number, cmd: ArmyCommand, applyTick = -1) {
    const { static: st, provinces, factionId } = this.#store;
    const mission = st && (cmd.case === "queueOrder" || cmd.case === "replaceOrder")
      ? designate(st, provinces.map((p) => p.controller), factionId, cmd.value.task)
      : null;
    this.pending.set(seq, { cmd, mission, applyTick });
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

  creating(id: number): boolean {
    for (const { cmd } of this.pending.values()) if (cmd.case === "createField" && cmd.value.armyId === id) return true;
    return false;
  }

  /** Replay in receipt order so a rejected command cannot roll back subsequent changes. */
  orders(army: Army): Army {
    let out = army;
    for (const { cmd, mission } of this.pending.values()) {
      const detached = cmd.case === "disbandField" && cmd.value.armyId === out.parent;
      const reassigned = cmd.case === "setCommander" && cmd.value.commander && cmd.value.commander === out.commander;
      const leaving = cmd.case === "attachCorps" && out.field && cmd.value.field !== army.id &&
        (out.pins.some((s) => s.corps === cmd.value.armyId) || out.sectors.some((s) => s.corps === cmd.value.armyId));
      if (!detached && !reassigned && !leaving && cmd.value.armyId !== army.id) continue;
      if (out === army) out = { ...army, queue: [...army.queue] };
      if (detached) {
        out.parent = 0;
        continue;
      }
      if (leaving) {
        out.pins = out.pins.filter((s) => s.corps !== cmd.value.armyId);
        out.sectors = out.sectors.filter((s) => s.corps !== cmd.value.armyId);
        continue;
      }
      if (reassigned && cmd.value.armyId !== army.id) {
        out.commander = 0;
        continue;
      }
      switch (cmd.case) {
        case "queueOrder":
        case "replaceOrder": {
          const { task } = cmd.value;
          const index = cmd.case === "replaceOrder" ? cmd.value.index : -1;
          if (checkTask(this.#store.static!, out.queue, task, mission, index) !== null) break;
          if (!mission) {
            if (index === 0) clearOrders(out);
            else out.queue.splice(index, 1);
          } else if (index < 0) {
            if (!out.queue.length) {
              out.destination = undefined;
              if (!blocked(out)) out.wait = Wait.START;
            }
            out.queue.push(mission);
          } else {
            out.queue[index] = mission;
            if (index === 0) out.pins = out.sectors = [];
          }
          out.sweepLost = false;
          break;
        }
        case "startOperations":
          out.running = out.queue.length > 0;
          out.wait = Wait.UNSPECIFIED;
          out.sweepLost = false;
          break;
        case "stopOperations":
          out.running = false;
          out.wait = Wait.PAUSED;
          break;
        case "cancelOrders":
          clearOrders(out);
          break;
        case "moveArmy":
          clearOrders(out);
          out.destination = cmd.value.destination;
          break;
        case "setCommander":
          out.commander = cmd.value.commander;
          break;
        case "createField":
          // Wait for a snapshot/delta for the allocated ID.
          break;
        case "disbandField":
          clearOrders(out);
          out.dissolved = true;
          break;
        case "attachCorps":
          out.parent = cmd.value.field;
          break;
        case "assignSector": {
          const { province, corps } = cmd.value;
          out.pins = out.pins.filter((pin) => pin.province !== province);
          if (corps) {
            out.pins.push({ province, corps });
            out.pins.sort((a, b) => a.province - b.province);
          }
          break;
        }
      }
    }
    return out;
  }
}

function clearOrders(army: Army) {
  army.queue = [];
  army.running = false;
  army.wait = Wait.UNSPECIFIED;
  army.readyTick = 0;
  army.destination = undefined;
  army.pins = [];
  army.sectors = [];
  army.sweepLost = false;
}

/** One occupation brush or eraser pass, starting from the existing selection. */
export class Stroke {
  private readonly visited = new Set<number>();
  private readonly cells: Set<number>;

  constructor(
    private readonly st: StaticInfo,
    readonly erase: boolean,
    private readonly size: number,
    initial: number[] = [],
  ) {
    this.cells = new Set(initial);
  }

  add(province: number) {
    if (this.visited.has(province) || !this.st.passable(province)) return;
    this.visited.add(province);
    const footprint = new Set([province]);
    let layer = [province];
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
    for (const p of footprint) {
      if (this.erase) this.cells.delete(p);
      else this.cells.add(p);
    }
  }

  task(): Task {
    return { kind: TaskKind.OCCUPY, provinces: sorted(this.cells) };
  }
}

/** Keep every ordinal visible when several missions point at the same province. */
export function orderMarkers(queue: readonly Mission[], hidden = -1) {
  const groups = new Map<number, number[]>();
  queue.forEach(({ borders, targets, territory }, i) => {
    if (i === hidden) return;
    const area = targets.length ? targets : territory;
    const p = borders.length ? borders[borders.length >> 1].friendly : area[area.length >> 1];
    if (p === undefined) return;
    const group = groups.get(p);
    if (group) group.push(i);
    else groups.set(p, [i]);
  });
  return Array.from(groups, ([province, indices]) =>
    indices.map((index, i) => ({ province, index, offset: (i - (indices.length - 1) / 2) * 24 })),
  ).flat();
}

/** Responsibility covers the full front, even when a post has no division present. */
export function unmanned(store: Store, army: Army): Set<number> {
  const empty = new Set(army.queue[0]?.borders.map((edge) => edge.friendly));
  if (!empty.size) return empty;
  const sectors = new Map(army.sectors.map(({ province, corps }) => [province, corps]));
  for (const d of store.divisions) {
    if (d.own && !d.retreating && d.army === (army.field ? sectors.get(d.province) : army.id)) empty.delete(d.province);
  }
  return empty;
}

export function blocked(army: Army): boolean {
  return army.wait === Wait.FAILED || army.wait === Wait.PAUSED;
}

export function independent(army: Army): boolean {
  return !!army.queue.length || army.destination !== undefined || blocked(army);
}
