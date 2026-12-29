// Orders given but not yet in the plan of the staff, and changes of corps and
// commanders not yet in the server's view. A preview only changes the issuing
// organization's orders, never a province's control.

import { checkTask, sorted } from "./area";
import type { Command } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, MissionKind, TaskKind, Wait } from "./gen/sandtable/v1/staff_pb";
import type { Army, Division, Mission, StaticInfo, Store, Task } from "./store";

/** Corps of a faction, as many as there are number keys. The server has the same limit. */
export const MAX_CORPS = 9;
/** Goals of a direct order behind the current one. The staff has the same limit. */
export const MAX_WAYPOINTS = 8;

export type Tool = "front" | "occupy" | "destroy" | "sector";

interface OrderInput {
  armyId: number;
  orderId: bigint;
  task: Task;
}

type OrderCommand =
  | { case: "queueOrder"; value: OrderInput }
  | { case: "replaceOrder"; value: OrderInput };

/** Freeze the order ID at the time of the click. */
export function orderCommand(army: Army, task: Task, editing?: bigint): OrderCommand {
  const value: OrderInput = { armyId: army.id, orderId: editing ?? army.lastOrderId + 1n, task };
  return { case: editing === undefined ? "queueOrder" : "replaceOrder", value };
}

/** The staff takes these. */
export type ArmyOrder =
  | OrderCommand
  | { case: "startOperations"; value: { armyId: number } }
  | { case: "stopOperations"; value: { armyId: number } }
  | { case: "cancelOrders"; value: { armyId: number } }
  | { case: "moveArmy"; value: { armyId: number; destination: number; append?: boolean } }
  | { case: "assignDivisions"; value: { divisionIds: number[]; armyId: number; newCorps: boolean } }
  | { case: "dissolveCorps"; value: { armyId: number } }
  | { case: "createField"; value: { armyId: number } }
  | { case: "disbandField"; value: { armyId: number } }
  | { case: "attachCorps"; value: { armyId: number; field: number } }
  | { case: "assignSector"; value: { armyId: number; province: number; corps: number } }
  | { case: "favorCorps"; value: { armyId: number; on: boolean } }
  | { case: "receiveDivisions"; value: { armyId: number; on: boolean } };

/** Up to so many divisions a commander gives his corps all of his numbers, and less to more (`operations.army_size` in data/rules.yaml: the server does not send it). */
export const LED_IN_FULL = 20;

export type ArmyCommand = ArmyOrder | { case: "setCommander"; value: { armyId: number; commander: number } };

interface Pending {
  cmd: ArmyCommand;
  mission: Mission | null | undefined;
  applyTick: number; // -1 until the server accepted it
}

/** Changes of corps: the staff passes them on to the server, which applies them in a tick. */
export const reshapes = (cmd: string | undefined) => cmd === "assignDivisions" || cmd === "dissolveCorps";

/** Those that show until the server has applied them. */
const applied = (cmd: string | undefined) => reshapes(cmd) || cmd === "setCommander";

/** A corps the server has not founded yet goes by its place: the one that takes the fourth is -4. */
const unfounded = (place: number) => -place;

/** A corps once the orders sent are applied. Its place is its number. */
export interface Stand {
  id: number; // -place if the server has not founded it yet
  place: number;
}

/** Divisions for a corps that is still being founded. */
interface Joining {
  /** The order that founds it. */
  seq: number;
  /** The tick it is founded in, -1 until the server accepted the order. */
  founded: number;
  /** The place the player was told that it takes. */
  place: number;
  divisionIds: number[];
}

export class Plans {
  private pending = new Map<number, Pending>();
  private joining: Joining[] = [];
  /** How many divisions were to join a corps that did not come, or not where the player was told. */
  private stranded = 0;
  /** Corps for field armies that are still being made, by the corps each is made for. */
  private groups: { first: number; parent: number; rest: number[] }[] = [];

  /** Of those two, how many the page let go of when it joined again. */
  private lapsed = { divisions: 0, corps: 0 };

  readonly #store: Store;

  constructor(store: Store) {
    this.#store = store;
  }

  /**
   * A snapshot replaces the view: the page joined, or joined again. What it kept to send later is let go: nobody here saw what
   * happened in between, and the corps it waited for may be another one by now.
   */
  joined() {
    this.lapsed.divisions += this.joining.reduce((n, j) => n + j.divisionIds.length, 0);
    this.lapsed.corps += this.groups.reduce((n, g) => n + g.rest.length, 0);
    this.joining = [];
    this.groups = [];
  }

  /** What was let go of since the last time it was asked, to tell the player once. */
  takeLapsed(): { divisions: number; corps: number } {
    const { lapsed } = this;
    this.lapsed = { divisions: 0, corps: 0 };
    return lapsed;
  }

  /** How many divisions do not join the corps they were to, since the last time it was asked, to tell the player once. */
  takeStranded(): number {
    const { stranded } = this;
    this.stranded = 0;
    return stranded;
  }

  /** The welcome lists what the server accepted for the next tick in receipt order, without sequence numbers. */
  restore(commands: readonly Command[], snapshotTick: number) {
    this.pending.clear();
    let key = -1; // New orders sent by the page use positive keys.
    for (const { cmd } of commands) {
      if (cmd.case === "assignDivisions" || cmd.case === "dissolveCorps" || cmd.case === "setCommander") this.sent(key--, cmd, snapshotTick + 1);
    }
  }

  sent(seq: number, cmd: ArmyCommand, applyTick = -1) {
    const orders = cmd.case === "queueOrder" || cmd.case === "replaceOrder";
    const mission = orders ? this.#store.designate(cmd.value.task) : null;
    // Not one that a reconnect lists again: a later wish may be waiting on top of it.
    if (cmd.case === "assignDivisions" && applyTick < 0) this.leave(cmd.value.divisionIds);
    this.pending.set(seq, { cmd, mission, applyTick });
  }

  /** The server will apply it in this tick; or the staff has put it in the plan, which comes with the answer. */
  accepted(seq: number, applyTick: number) {
    const p = this.pending.get(seq);
    if (p && applied(p.cmd.case)) p.applyTick = applyTick;
    else this.pending.delete(seq);
    for (const j of this.joining) if (j.seq === seq) j.founded = applyTick;
  }

  /** An order not in the plan or the view yet. */
  command(seq: number): ArmyCommand | undefined {
    return this.pending.get(seq)?.cmd;
  }

  rejected(seq: number): boolean {
    const cmd = this.pending.get(seq)?.cmd;
    if (cmd?.case === "createField") this.groups = this.groups.filter((g) => g.first !== cmd.value.armyId);
    const known = this.pending.delete(seq);
    if (this.joining.length) {
      // Without it a corps may not come at all, or take another place than the player was told.
      const { taken } = this.foresee();
      this.joining = this.joining.filter((j) => {
        const stays = j.seq !== seq && (!this.pending.has(j.seq) || taken.get(j.seq) === j.place);
        if (!stays) this.stranded += j.divisionIds.length;
        return stays;
      });
    }
    return known;
  }

  /** The corps by their places, as they will be once the orders sent are applied. */
  lineup(): Stand[] {
    return this.foresee().stands;
  }

  /** The place the next new corps takes, or 0 without a free one. */
  next(): number {
    return vacancy(this.lineup());
  }

  /** The corps told to dissolve is still in the view until the server has done it. */
  dissolving(id: number): boolean {
    for (const { cmd } of this.pending.values()) if (cmd.case === "dissolveCorps" && cmd.value.armyId === id) return true;
    return false;
  }

  /** Plays the orders not applied yet, in turn, as the server will. `taken` are the places of the new corps, by the orders. */
  private foresee(): { stands: Stand[]; taken: Map<number, number> } {
    let stands: Stand[] = this.#store.armies.filter((a) => !a.field && !a.dissolved).map(({ id, place }) => ({ id, place }));
    const taken = new Map<number, number>();
    for (const [seq, { cmd }] of this.pending) {
      if (cmd.case === "dissolveCorps") stands = stands.filter((c) => c.id !== cmd.value.armyId);
      if (cmd.case !== "assignDivisions" || !cmd.value.newCorps) continue;
      const place = vacancy(stands);
      if (!place) continue;
      taken.set(seq, place);
      stands.push({ id: unfounded(place), place });
    }
    return { stands: stands.sort((a, b) => a.place - b.place), taken };
  }

  /** Send divisions to the corps that is to take this place, once the server has founded it. */
  joinLater(place: number, divisionIds: number[]) {
    this.leave(divisionIds);
    const seq = [...this.foresee().taken].find(([, at]) => at === place)?.[0];
    if (seq === undefined) return;
    this.joining.push({ seq, founded: this.pending.get(seq)!.applyTick, place, divisionIds });
  }

  /** The last order for a division counts: it no longer waits for a corps it was sent to before. */
  private leave(divisionIds: readonly number[]) {
    for (const j of this.joining) j.divisionIds = j.divisionIds.filter((id) => !divisionIds.includes(id));
    this.joining = this.joining.filter((j) => j.divisionIds.length);
  }

  /**
   * Takes the divisions whose corps the server has founded by now. If it is not in its place once the order is done, or that
   * is another corps, they do not join any.
   */
  founded(): { armyId: number; divisionIds: number[] }[] {
    const corps = this.#store.corps();
    const out: { armyId: number; divisionIds: number[] }[] = [];
    this.joining = this.joining.filter(({ seq, founded, place, divisionIds }) => {
      if (this.pending.has(seq)) return true;
      const made = corps.find((a) => a.place === place && a.founded === founded);
      if (made) out.push({ armyId: made.id, divisionIds });
      else this.stranded += divisionIds.length;
      return false;
    });
    return out;
  }

  /** Attach corps to the field army ordered for another one, once the staff has made it. */
  groupLater(first: number, rest: number[]) {
    this.groups.push({ first, parent: this.#store.army(first)?.parent ?? 0, rest });
  }

  /** Takes the corps whose field army the staff has made by now. */
  grouped(): { armyId: number; field: number }[] {
    const field = (first: number) => this.#store.army(first)?.parent ?? 0;
    const due = this.groups.filter((g) => field(g.first) && field(g.first) !== g.parent);
    this.groups = this.groups.filter((g) => !due.includes(g) && this.ordered(g.first));
    return due.flatMap((g) => g.rest.map((armyId) => ({ armyId, field: field(g.first) })));
  }

  /**
   * The corps a division will be in once the orders sent are applied, 0 for
   * none. A corps the server has not founded yet is minus the place it takes.
   */
  corpsOf(d: Division): number {
    let corps = d.army;
    let taken: Map<number, number> | undefined;
    for (const [seq, { cmd }] of this.pending) {
      if (cmd.case === "dissolveCorps" && cmd.value.armyId === corps) corps = 0;
      if (cmd.case !== "assignDivisions" || !cmd.value.divisionIds.includes(d.id)) continue;
      corps = cmd.value.newCorps ? unfounded((taken ??= this.foresee().taken).get(seq) ?? 0) : cmd.value.armyId;
    }
    for (const j of this.joining) if (j.divisionIds.includes(d.id)) corps = unfounded(j.place);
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
      const leaving = (cmd.case === "dissolveCorps" || (cmd.case === "attachCorps" && cmd.value.field !== army.id)) && out.field &&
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
          if (mission === undefined) {
            // Nobody here can tell what it takes on: it shows with the plan. The next order counts on its ID.
            if (index < 0) out.lastOrderId = orderId;
            break;
          }
          if (!mission) {
            if (index === 0 && out.destination === undefined) clearOrders(out);
            else {
              out.queue.splice(index, 1);
              out.orderIds.splice(index, 1);
              if (!out.queue.length && !out.parent) out.resumes = false;
            }
          } else if (index < 0) {
            // On the way somewhere it only joins the list. The first one waits to be started.
            if (!out.queue.length) out.resumes = false;
            if (!out.queue.length && out.destination === undefined && !blocked(out)) out.wait = Wait.START;
            out.queue.push(mission);
            out.orderIds.push(orderId);
            out.lastOrderId = orderId;
          } else {
            out.queue[index] = mission;
            if (index === 0) out.pins = out.sectors = out.due = [];
          }
          forgetEnding(out);
          break;
        }
        case "startOperations":
          out.running = out.queue.length > 0;
          out.liesAt = undefined;
          out.wait = Wait.UNSPECIFIED;
          out.resumes = false;
          out.destination = undefined;
          out.waypoints = [];
          forgetEnding(out);
          break;
        case "stopOperations":
          out.running = false;
          out.resumes = false;
          // On the way somewhere it gets there first, and stays.
          if (out.destination === undefined) {
            out.wait = Wait.PAUSED;
            out.gathered = false;
          }
          break;
        case "cancelOrders":
          clearOrders(out);
          break;
        case "moveArmy":
          if (cmd.value.append && out.destination !== undefined) {
            out.waypoints = withStop([out.destination, ...out.waypoints], cmd.value.destination).slice(1);
            break;
          }
          // The operations stop as long, and go on after that if they were under way. A corps without
          // any goes back to its field army, unless it was stopped.
          if (out.destination === undefined) out.resumes = out.running || (!out.queue.length && !!out.parent && out.wait !== Wait.PAUSED);
          out.destination = cmd.value.destination;
          out.liesAt = undefined;
          out.waypoints = [];
          out.running = false;
          out.wait = Wait.UNSPECIFIED;
          out.sectors = [];
          out.due = [];
          forgetEnding(out);
          break;
        case "setCommander":
          out.commander = cmd.value.commander;
          break;
        case "createField":
          // Wait for the plan that has its ID.
          break;
        case "dissolveCorps":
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

/** The first place without a corps, or 0. */
function vacancy(stands: readonly Stand[]): number {
  for (let place = 1; place <= MAX_CORPS; place++) if (!stands.some((c) => c.place === place)) return place;
  return 0;
}

function clearOrders(army: Army) {
  army.liesAt = undefined;
  army.queue = [];
  army.orderIds = [];
  army.running = false;
  army.wait = Wait.UNSPECIFIED;
  army.destination = undefined;
  army.resumes = false;
  army.waypoints = [];
  army.pins = [];
  army.sectors = [];
  army.due = [];
  forgetEnding(army);
}

/** An order of the player clears what is left to tell of what happened on its own. */
function forgetEnding(army: Army) {
  army.sweepLost = false;
  army.gathered = false;
  army.endedOrder = 0n;
  army.ending = Ending.UNSPECIFIED;
}

/** The stops with one more at the end, unless it is the last one already. */
function withStop(stops: number[], to: number): number[] {
  return stops.at(-1) === to ? stops : [...stops, to];
}

/** A move of a division given but not in the plan yet. */
export interface Move {
  division: number;
  dest: number;
  append: boolean;
}

/**
 * Where its direct orders take a division, in turn: the end of its path, what
 * is queued after it, and the moves not in the plan yet. Empty without a
 * direct order. A division its corps sends somewhere has a post instead.
 */
export function stopsOf(store: Store, d: Division, moves: Iterable<Move> = []): number[] {
  let stops: number[] = [];
  // One that only goes ashore has no order to add to: the next one is new.
  if (!d.retreating && d.post < 0 && !d.landing) {
    const fighting = !d.path.length && store.attacks(d);
    stops = [...(fighting ? [d.province] : d.path.slice(-1)), ...d.waypoints];
  }
  for (const m of moves) {
    if (m.division !== d.id) continue;
    stops = m.append && stops.length ? withStop(stops, m.dest) : m.dest === d.province && !store.attacks(d) ? [] : [m.dest];
  }
  return stops;
}

/** One pass of the occupation brush, the eraser or both in turn, starting from the existing selection. */
export class Stroke {
  private readonly visited = new Set<number>();
  private readonly cells: Set<number>;
  private last = -1; // where the pointer is

  constructor(
    st: StaticInfo,
    private erase: boolean,
    private size: number,
    private readonly initial: readonly number[] = [],
    /** What it paints on: land, if not told otherwise. */
    private readonly field: { holds(p: number): boolean; next(p: number): readonly number[] }
      = { holds: (p) => st.passable(p), next: (p) => st.neighbours[p] },
  ) {
    this.cells = new Set(initial);
  }

  /**
   * Goes on with another tool. It works from the next province on: what is under the pointer
   * stays as it is, so that letting go of the key a moment before the button undoes nothing.
   */
  take(erase: boolean, size: number) {
    if (erase === this.erase && size === this.size) return;
    this.erase = erase;
    this.size = size;
    this.visited.clear();
  }

  add(province: number) {
    if (province === this.last) return;
    this.last = province;
    if (this.visited.has(province) || !this.field.holds(province)) return;
    this.visited.add(province);
    const footprint = new Set([province]);
    let layer = [province];
    for (let i = 1; i < this.size; i++) {
      const next: number[] = [];
      for (const p of layer) {
        for (const q of this.field.next(p)) {
          if (!this.field.holds(q) || footprint.has(q)) continue;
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

  /** All that is painted now. */
  get painted(): ReadonlySet<number> {
    return this.cells;
  }

  /** What it painted and what it took out, against what was there when it began. */
  changes(): { added: number[]; removed: number[] } {
    const before = new Set(this.initial);
    return { added: sorted([...this.cells].filter((p) => !before.has(p))), removed: sorted([...before].filter((p) => !this.cells.has(p))) };
  }

  task(): Task {
    return { kind: TaskKind.OCCUPY, provinces: sorted(this.cells) };
  }
}

/** Keep every ordinal visible when several missions point at the same province. */
export function orderMarkers(queue: readonly Mission[], hidden = -1) {
  const groups = new Map<number, number[]>();
  queue.forEach(({ borders, ports, coast, targets, territory }, i) => {
    if (i === hidden) return;
    const area = [targets, territory, ports.slice(0, 1), coast].find((cells) => cells.length) ?? [];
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

/** The own provinces that lie on the borders of a front. */
export function borderCells(front: Mission): Set<number> {
  return new Set(front.borders.map((b) => b.friendly));
}

/** How many provinces a front takes on, as the player is told: one that is on a border counts as such only. */
export function frontSize(front: Mission): [borders: number, ports: number, coast: number] {
  const borders = borderCells(front);
  const others = (cells: readonly number[]) => cells.filter((p) => !borders.has(p)).length;
  return [borders.size, others(front.ports), others(front.coast)];
}

/** Whether a corps can be told, or no longer told, to hold a province of the front of its field army. */
export function assignable(field: Army, province: number): boolean {
  return !!field.queue[0]?.borders.some((b) => b.friendly === province) ||
    // On the coast only where divisions are to stand now: the rest is left empty.
    [...field.sectors, ...field.pins].some((s) => s.province === province);
}

/** All that a front may have divisions on: its borders and the coast it guards. */
function frontCells(front: Mission): Set<number> {
  return new Set([...borderCells(front), ...front.ports, ...front.coast]);
}

/** Whether an operation takes up all that another of the same kind, and about the same nation, would. */
export function covers(one: Mission, other: Mission): boolean {
  if (one.kind !== other.kind || one.everyone !== other.everyone || one.shore !== other.shore || one.nations.join() !== other.nations.join()) return false;
  const borders = new Set(one.borders.map((b) => `${b.friendly}-${b.hostile}`));
  const held = frontCells(one);
  return [...other.ports, ...other.coast].every((p) => held.has(p)) && other.borders.every((b) => borders.has(`${b.friendly}-${b.hostile}`)) &&
    other.targets.every((p) => one.targets.includes(p)) && other.territory.every((p) => one.territory.includes(p));
}

/**
 * The own provinces of one front that another holds as well. The coast between the ports counts only for one that
 * has nothing else: with a border hardly any division gets there.
 */
export function shared(one: Mission, other: Mission): number[] {
  if (one.kind !== MissionKind.FRONT || other.kind !== MissionKind.FRONT) return [];
  const main = (m: Mission) => (m.borders.length ? new Set([...borderCells(m), ...m.ports]) : frontCells(m));
  const held = main(other);
  return [...main(one)].filter((p) => held.has(p));
}

/**
 * Who else stands on the border of a front the army is told, and on how many of its provinces at most.
 * Only the corps of one field army share a border out: any other two have their divisions on the same
 * provinces, a field army and one of its corps with a front of its own among them.
 */
export function sharers(army: Army, front: Mission, armies: readonly Army[]): { others: Army[]; cells: number; fields: boolean; on: "border" | "coast" | "both" } {
  // A field army stands there only with corps that follow it: not the one that is told this front.
  const stands = (a: Army) => !a.field || armies.some((c) => c.parent === a.id && c.id !== army.id && !independent(c));
  // Not one that only waits its turn, or was stopped.
  const cells = (a: Army) => (a.queue.length && (a.running || a.wait === Wait.START) && stands(a) ? shared(front, a.queue[0]) : []);
  const others = stands(army) ? armies.filter((a) => a.id !== army.id && cells(a).length > 0) : [];
  const borders = borderCells(front);
  const both = others.flatMap(cells);
  const on = both.every((p) => borders.has(p)) ? "border" : both.some((p) => borders.has(p)) ? "both" : "coast";
  return { others, cells: Math.max(0, ...others.map((a) => cells(a).length)), on, fields: [army, ...others].some((a) => a.field || !!a.parent) };
}

/** Our provinces of the front that the divisions of a corps hold; none if they hold none. In a field army it is their sector. */
function heldBy(corps: Army, holder: Army): Set<number> {
  if (!holder.running || holder.queue[0]?.kind !== MissionKind.FRONT) return new Set();
  if (holder.field) return new Set(holder.sectors.filter((s) => s.corps === corps.id).map((s) => s.province));
  return frontCells(holder.queue[0]);
}

/**
 * The provinces of a front where nobody stands who holds it. Each corps takes its places without
 * regard to the others (docs/operations.md section 4), but what the player looks for is a province
 * that lies open: one that another front of ours holds with a division does not. So where fronts
 * overlap, all show the same gaps. Of the ports only those count that it sets divisions aside for:
 * the others are left empty on purpose.
 */
export function unmanned(store: Store, army: Army): Set<number> {
  const front = army.queue[0];
  return withoutTroops(store, army, front ? [...borderCells(front), ...army.due] : []);
}

/** The coast of a front beyond what {@link unmanned} looks at: how much of it has a division, and how much there is. */
export function restOfCoast(store: Store, army: Army): [held: number, all: number] {
  const front = army.queue[0];
  const counted = new Set([...borderCells(front), ...army.due]);
  const rest = [...front.ports, ...front.coast].filter((p) => !counted.has(p));
  return [rest.length - withoutTroops(store, army, rest).size, rest.length];
}

function withoutTroops(store: Store, army: Army, cells: readonly number[]): Set<number> {
  const empty = new Set(cells);
  if (!empty.size) return empty;
  const sectors = new Map(army.sectors.map(({ province, corps }) => [province, corps]));
  const fronts = new Map<number, Set<number>>();
  for (const d of store.divisions) {
    if (!d.own || d.retreating || !empty.has(d.province)) continue;
    if (d.army === (army.field ? sectors.get(d.province) : army.id)) {
      empty.delete(d.province);
      continue;
    }
    const corps = store.army(d.army);
    const holder = corps && (independent(corps) ? corps : store.army(corps.parent));
    if (!holder || holder.id === army.id) continue;
    let front = fronts.get(corps.id);
    if (!front) fronts.set(corps.id, (front = heldBy(corps, holder)));
    if (front.has(d.province)) empty.delete(d.province);
  }
  return empty;
}

export function blocked(army: Army): boolean {
  return army.wait === Wait.FAILED || army.wait === Wait.PAUSED;
}

/** Whether there are operations to start or to go back to. */
export function startable(army: Army): boolean {
  return !army.running && (army.queue.length > 0 || blocked(army));
}

/** Whether there are operations under way, or that would go on after a direct movement. */
export function stoppable(army: Army): boolean {
  return army.running || army.resumes;
}

export function independent(army: Army): boolean {
  return !!army.queue.length || army.destination !== undefined || blocked(army);
}
