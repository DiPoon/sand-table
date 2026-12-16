// Commands sent but not yet visible in the server's view. A preview only
// changes the issuing organization's orders, never a province's control.

import { areaHash, checkTask, designate, sorted } from "./area";
import { type Command, type MissionKind, TaskKind, Wait } from "./gen/sandtable/v1/sandtable_pb";
import type { Army, Division, Mission, StaticInfo, Store, Task } from "./store";
import type { WorksCommand } from "./works";

/** Corps of a faction, as many as there are number keys. The server has the same limit. */
export const MAX_CORPS = 9;
/** Goals of a direct order behind the current one. The server has the same limit. */
export const MAX_WAYPOINTS = 8;

export type Tool = "front" | "occupy" | "destroy" | "sector";

interface OrderInput {
  armyId: number;
  orderId: bigint;
  task: Task & { expectedKind?: MissionKind; areaHash?: bigint };
}

type OrderCommand =
  | { case: "queueOrder"; value: OrderInput }
  | { case: "replaceOrder"; value: OrderInput };

/** Freeze the order ID and the destruction area at the time of the click. */
export function orderCommand(army: Army, task: Task, mission: Mission | null, editing?: bigint): OrderCommand {
  const value: OrderInput = { armyId: army.id, orderId: editing ?? army.lastOrderId + 1n, task };
  if (task.kind === TaskKind.DESTROY) {
    if (!mission) throw new Error("Missing destruction target");
    value.task = { ...task, expectedKind: mission.kind, areaHash: areaHash(mission) };
  }
  return { case: editing === undefined ? "queueOrder" : "replaceOrder", value };
}

export type ArmyCommand =
  | OrderCommand
  | { case: "startOperations"; value: { armyId: number } }
  | { case: "stopOperations"; value: { armyId: number } }
  | { case: "cancelOrders"; value: { armyId: number } }
  | { case: "moveArmy"; value: { armyId: number; destination: number; append?: boolean } }
  | { case: "assignDivisions"; value: { divisionIds: number[]; armyId: number; newCorps: boolean } }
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

/** The orders that works.ts keeps. */
const WORKS: ReadonlySet<string> = new Set(
  ["build", "buildRail", "raise", "pauseWorks", "cancelWorks", "prioritize", "resetPriority"] satisfies WorksCommand["case"][]);

/** Where a corps the server has not numbered yet will stand: the fourth is -4. */
const unnumbered = (number: number) => -number;

export class Plans {
  private pending = new Map<number, Pending>();
  /** Divisions for corps that are still being founded, by the number of the corps. */
  private joining: { number: number; divisionIds: number[] }[] = [];
  /** Corps for field armies that are still being made, by the corps each is made for. */
  private groups: { first: number; parent: number; rest: number[] }[] = [];

  readonly #store: Store;

  constructor(store: Store) {
    this.#store = store;
  }

  /** The welcome lists accepted orders in receipt order, without sequence numbers. */
  restore(commands: readonly Command[], snapshotTick: number) {
    this.pending.clear();
    let key = -1; // New orders sent by the page use positive keys.
    for (const { cmd } of commands) {
      if (!cmd.case || cmd.case === "moveDivision" || WORKS.has(cmd.case)) continue;
      if (cmd.case === "queueOrder" || cmd.case === "replaceOrder") {
        const { armyId, orderId, task } = cmd.value;
        if (!task) continue;
        this.sent(key--, { case: cmd.case, value: { armyId, orderId, task } }, snapshotTick + 1);
      } else this.sent(key--, cmd as ArmyCommand, snapshotTick + 1);
    }
  }

  sent(seq: number, cmd: ArmyCommand, applyTick = -1) {
    const { static: st, provinces, factionId } = this.#store;
    let mission: Mission | null = null;
    if (st && (cmd.case === "queueOrder" || cmd.case === "replaceOrder")) {
      const { task } = cmd.value;
      mission = designate(st, provinces.map((p) => p.controller), factionId, task);
      // A reconnect must never preview a different destruction task from the
      // one sent, even if the clicked province is still a legal seed.
      if (task.kind === TaskKind.DESTROY && (!mission || mission.kind !== task.expectedKind ||
          areaHash(mission) !== task.areaHash)) return;
    }
    // Not one that a reconnect lists again: a later wish may be waiting on top of it.
    if (cmd.case === "assignDivisions" && applyTick < 0) this.leave(cmd.value.divisionIds);
    this.pending.set(seq, { cmd, mission, applyTick });
  }

  accepted(seq: number, applyTick: number) {
    const p = this.pending.get(seq);
    if (p) p.applyTick = applyTick;
  }

  /** An order the server has not applied yet. */
  command(seq: number): ArmyCommand | undefined {
    return this.pending.get(seq)?.cmd;
  }

  rejected(seq: number): boolean {
    const cmd = this.pending.get(seq)?.cmd;
    if (cmd?.case === "assignDivisions" && cmd.value.newCorps) this.joining = [];
    if (cmd?.case === "createField") this.groups = this.groups.filter((g) => g.first !== cmd.value.armyId);
    return this.pending.delete(seq);
  }

  /** How many corps are ordered but not founded yet. */
  founding(): number {
    let n = 0;
    for (const { cmd } of this.pending.values()) if (cmd.case === "assignDivisions" && cmd.value.newCorps) n++;
    return n;
  }

  /** Send divisions to a corps once the server has founded it. */
  joinLater(number: number, divisionIds: number[]) {
    this.leave(divisionIds);
    this.joining.push({ number, divisionIds });
  }

  /** The last order for a division counts: it no longer waits for a corps it was sent to before. */
  private leave(divisionIds: readonly number[]) {
    for (const j of this.joining) j.divisionIds = j.divisionIds.filter((id) => !divisionIds.includes(id));
    this.joining = this.joining.filter((j) => j.divisionIds.length);
  }

  /**
   * Takes the divisions whose corps the server has founded by now. Those
   * whose corps will not come, as after a connection lost, are forgotten.
   */
  founded(): { armyId: number; divisionIds: number[] }[] {
    const corps = this.#store.corps();
    const due = this.joining.filter(({ number }) => number <= corps.length);
    const coming = corps.length + this.founding();
    this.joining = this.joining.filter((j) => !due.includes(j) && j.number <= coming);
    return due.map(({ number, divisionIds }) => ({ armyId: corps[number - 1].id, divisionIds }));
  }

  /** Attach corps to the field army ordered for another one, once the server has made it. */
  groupLater(first: number, rest: number[]) {
    this.groups.push({ first, parent: this.#store.army(first)?.parent ?? 0, rest });
  }

  /** Takes the corps whose field army the server has made by now. */
  grouped(): { armyId: number; field: number }[] {
    const field = (first: number) => this.#store.army(first)?.parent ?? 0;
    const due = this.groups.filter((g) => field(g.first) && field(g.first) !== g.parent);
    this.groups = this.groups.filter((g) => !due.includes(g) && this.ordered(g.first));
    return due.flatMap((g) => g.rest.map((armyId) => ({ armyId, field: field(g.first) })));
  }

  /**
   * The corps a division will be in once the orders sent are applied, 0 for
   * none. A corps the server has not founded yet is minus its number to be.
   */
  corpsOf(d: Division): number {
    let corps = d.army;
    let number = this.#store.corps().length;
    for (const { cmd } of this.pending.values()) {
      if (cmd.case !== "assignDivisions") continue;
      if (cmd.value.newCorps) number++;
      if (cmd.value.divisionIds.includes(d.id)) corps = cmd.value.newCorps ? unnumbered(number) : cmd.value.armyId;
    }
    for (const j of this.joining) if (j.divisionIds.includes(d.id)) corps = unnumbered(j.number);
    return corps;
  }

  reached(tick: number) {
    for (const [seq, p] of this.pending) if (p.applyTick >= 0 && tick >= p.applyTick) this.pending.delete(seq);
  }

  /** Whether a field army with this corps in it is ordered but not made yet. */
  creating(id: number): boolean {
    return this.ordered(id) || this.groups.some((g) => g.rest.includes(id));
  }

  private ordered(id: number): boolean {
    for (const { cmd } of this.pending.values()) if (cmd.case === "createField" && cmd.value.armyId === id) return true;
    return false;
  }

  /** Replay in receipt order so a rejected command cannot roll back subsequent changes. */
  orders(army: Army): Army {
    let out = army;
    for (const { cmd, mission } of this.pending.values()) {
      if (cmd.case === "assignDivisions") continue;
      const detached = cmd.case === "disbandField" && cmd.value.armyId === out.parent;
      const reassigned = cmd.case === "setCommander" && cmd.value.commander && cmd.value.commander === out.commander;
      const leaving = cmd.case === "attachCorps" && out.field && cmd.value.field !== army.id &&
        (out.pins.some((s) => s.corps === cmd.value.armyId) || out.sectors.some((s) => s.corps === cmd.value.armyId));
      if (!detached && !reassigned && !leaving && cmd.value.armyId !== army.id) continue;
      if (out === army) out = { ...army, queue: [...army.queue], orderIds: [...army.orderIds] };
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
          const { task, orderId } = cmd.value;
          const index = cmd.case === "replaceOrder" ? out.orderIds.indexOf(orderId) : -1;
          // A rejected insertion leaves a gap in the predicted IDs. Never
          // renumber later commands, or turn a missing replacement into an append.
          if (cmd.case === "queueOrder" ? orderId !== out.lastOrderId + 1n : index < 0) break;
          if (checkTask(this.#store.static!, out.queue, task, mission, index) !== null) break;
          if (!mission) {
            if (index === 0) clearOrders(out);
            else {
              out.queue.splice(index, 1);
              out.orderIds.splice(index, 1);
            }
          } else if (index < 0) {
            if (!out.queue.length) {
              out.destination = undefined;
              out.waypoints = [];
              if (!blocked(out)) out.wait = Wait.START;
            }
            out.queue.push(mission);
            out.orderIds.push(orderId);
            out.lastOrderId = orderId;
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
          if (cmd.value.append && out.destination !== undefined) {
            out.waypoints = withStop([out.destination, ...out.waypoints], cmd.value.destination).slice(1);
            break;
          }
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
  army.orderIds = [];
  army.running = false;
  army.wait = Wait.UNSPECIFIED;
  army.readyTick = 0;
  army.destination = undefined;
  army.waypoints = [];
  army.pins = [];
  army.sectors = [];
  army.sweepLost = false;
}

/** The stops with one more at the end, unless it is the last one already. */
function withStop(stops: number[], to: number): number[] {
  return stops.at(-1) === to ? stops : [...stops, to];
}

/** A move of a division sent but not applied yet. */
export interface Move {
  division: number;
  dest: number;
  append: boolean;
}

/**
 * Where its direct orders take a division, in turn: the end of its path, what
 * is queued after it, and the moves sent but not applied yet. Empty without a
 * direct order. A division its corps sends somewhere has a post instead.
 */
export function stopsOf(store: Store, d: Division, moves: Iterable<Move> = []): number[] {
  let stops: number[] = [];
  if (!d.retreating && d.post < 0) {
    const fighting = !d.path.length && store.attacks(d);
    stops = [...(fighting ? [d.province] : d.path.slice(-1)), ...d.waypoints];
  }
  for (const m of moves) {
    if (m.division !== d.id) continue;
    stops = m.append && stops.length ? withStop(stops, m.dest) : m.dest === d.province && !store.attacks(d) ? [] : [m.dest];
  }
  return stops;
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
