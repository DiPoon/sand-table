// The operational layer on the client: which provinces a drag picks up, the
// command each tool sends, and the lines sent but not yet applied. No DOM.
// The rules are in docs/operations-plan.md section 5.14.
//
// The client never works out where divisions go: it sends lines, and draws
// the posts and paths the server sends back.

import { Execution, ExecutionMode } from "./gen/sandtable/v1/sandtable_pb";
import { dist, type Point } from "./geometry";
import type { CommandCmd } from "./net";
import type { Army, Store } from "./store";

export type Tool = "front" | "offensive" | "fallback" | "erase";

/** A line holds at most this many provinces, and an army at most this many offensive lines (section 5.12). */
export const MAX_LINE = 256;
export const MAX_OFFENSIVE_LINES = 8;

/** The lines of an army. */
export interface Lines {
  front: number[];
  offensives: number[][];
  fallback: number[];
}

/** What an army does, with its mode and commander. */
export interface Orders {
  executing: Execution;
  mode: ExecutionMode;
  commander: number;
}

interface Pending {
  army: number;
  lines?: Partial<Lines>;
  orders?: Partial<Orders>;
  applyTick: number; // -1 until the server accepted it
}

/**
 * Commands sent and not yet in the view. The view only changes once a
 * command is applied (its apply_tick has passed), and during the preparation
 * or a pause no tick runs at all; meanwhile the line the player drew is the
 * line on the screen, drawn faint. A new line is built on the view plus these,
 * so that a second stroke does not wipe out the first (section 9).
 */
export class Plans {
  private pending = new Map<number, Pending>(); // by client_seq

  /** Remembers a sent command. */
  sent(seq: number, army: number, change: { lines?: Partial<Lines>; orders?: Partial<Orders> }) {
    this.pending.set(seq, { army, lines: change.lines, orders: change.orders, applyTick: -1 });
  }

  /** The server accepted the command: it applies at this tick. */
  accepted(seq: number, applyTick: number) {
    const p = this.pending.get(seq);
    if (p) p.applyTick = applyTick;
  }

  /** The server refused the command. Returns whether it was one of these. */
  rejected(seq: number): boolean {
    return this.pending.delete(seq);
  }

  /** The view reached this tick: commands applied by now are in it. */
  reached(tick: number) {
    for (const [seq, p] of this.pending) if (p.applyTick >= 0 && tick >= p.applyTick) this.pending.delete(seq);
  }

  /** A new snapshot (a reconnect): results of earlier commands will not come. */
  clear() {
    this.pending.clear();
  }

  /** Whether a change to this army is still on its way. */
  waiting(army: number): boolean {
    for (const p of this.pending.values()) if (p.army === army) return true;
    return false;
  }

  /** The army's lines: the view's, with every pending change laid over them in the order sent. */
  lines(army: Army): Lines {
    const out: Lines = { front: army.front, offensives: army.offensives, fallback: army.fallback };
    for (const p of this.pending.values()) if (p.army === army.id && p.lines) Object.assign(out, p.lines);
    return out;
  }

  /** The pending lines of an army alone, to draw faint. */
  pendingLines(army: number): Partial<Lines> {
    const out: Partial<Lines> = {};
    for (const p of this.pending.values()) if (p.army === army && p.lines) Object.assign(out, p.lines);
    return out;
  }

  /** The army's execution, mode and commander, with pending changes laid over them. */
  orders(army: Army): Orders {
    const out: Orders = { executing: army.executing, mode: army.mode, commander: army.commander };
    for (const p of this.pending.values()) if (p.army === army.id && p.orders) Object.assign(out, p.orders);
    return out;
  }
}

/**
 * The lines to build a new command on: the army's lines with the offensive
 * lines at the front that the faction already holds whole taken off. The
 * server drops such a line when an offensive reaches it (section 5.4); the
 * view may not show that yet, and sending it again would put a finished line
 * back (section 9). Control is public, so this needs nothing hidden. A line
 * held whole that is not yet dropped would be dropped as soon as the
 * offensive runs, so leaving it out changes nothing.
 */
export function withoutReached(lines: Lines, store: Store, faction: number): Lines {
  let first = 0;
  while (
    first < lines.offensives.length &&
    lines.offensives[first].every((p) => store.provinces[p]?.controller === faction)
  )
    first++;
  return first === 0 ? lines : { ...lines, offensives: lines.offensives.slice(first) };
}

// ---- Commands ----

export function frontCommand(army: number, provinces: number[]): CommandCmd {
  return { case: "setFrontLine", value: { armyId: army, provinces } };
}

export function offensiveCommand(army: number, lines: number[][]): CommandCmd {
  return { case: "setOffensiveLines", value: { armyId: army, lines: lines.map((provinces) => ({ provinces })) } };
}

export function fallbackCommand(army: number, provinces: number[]): CommandCmd {
  return { case: "setFallbackLine", value: { armyId: army, provinces } };
}

export function executionCommand(army: number, executing: Execution, mode: ExecutionMode): CommandCmd {
  return { case: "setExecution", value: { armyId: army, executing, mode } };
}

export function commanderCommand(army: number, commander: number): CommandCmd {
  return { case: "setCommander", value: { armyId: army, commander } };
}

// ---- Picking provinces ----

/**
 * The province a front stroke picks at a point: the province under the
 * pointer if it is one of the faction's contact provinces; if the pointer is
 * across the border, the faction's contact province next to it that is
 * nearest the pointer; otherwise none (-1), so that the line snaps to the
 * border and strays far from it are ignored.
 */
export function frontPick(store: Store, sites: readonly Point[], faction: number, province: number, at: Point): number {
  const st = store.static;
  if (!st || province < 0 || !st.passable(province)) return -1;
  if (store.isContact(faction, province)) return province;
  if (store.provinces[province]?.controller === faction) return -1;
  let best = -1;
  let bestDist = Infinity;
  for (const n of st.neighbours[province]) {
    if (!store.isContact(faction, n)) continue;
    const d = dist(sites[n], at);
    if (d < bestDist) {
      bestDist = d;
      best = n;
    }
  }
  return best;
}

/**
 * Points from a to b, at most step apart, b included and a left out (it was
 * the end of the last piece). A fast pointer moves several cells between two
 * events; looking at the points in between keeps the cells it passed.
 */
export function between(a: Point, b: Point, step: number): Point[] {
  const n = Math.max(1, Math.ceil(dist(a, b) / Math.max(step, 1e-9)));
  const out: Point[] = [];
  for (let k = 1; k <= n; k++) out.push({ x: a.x + ((b.x - a.x) * k) / n, y: a.y + ((b.y - a.y) * k) / n });
  return out;
}

/**
 * One drag with a tool. The game feeds it the province and the world point
 * under the pointer as it moves, and asks for the command when it ends.
 */
export class Stroke {
  private readonly picked: number[] = [];
  /** For the eraser: the front cells picked when snapping across the border (see add). */
  private readonly snapped: number[] = [];
  private readonly seen = new Set<number>();
  private started = false;
  /** Set by finish when the front would hold more than MAX_LINE provinces: nothing is sent. */
  tooLong = false;
  /** Whether the stroke adds to the current front instead of replacing it. */
  private addToFront: boolean;

  constructor(
    readonly tool: Tool,
    private readonly store: Store,
    private readonly sites: readonly Point[],
    readonly army: number,
    private readonly faction: number,
    private readonly base: Lines,
    /** Shift held, or the "chain" switch on. */
    private readonly extend: boolean,
  ) {
    this.addToFront = extend;
  }

  /** The provinces picked so far, in order. */
  get provinces(): readonly number[] {
    return this.picked;
  }

  /** The pointer is over this province at this world point. */
  add(province: number, at: Point) {
    const store = this.store;
    let p = -1;
    switch (this.tool) {
      case "front":
        p = frontPick(store, this.sites, this.faction, province, at);
        if (!this.started && p >= 0 && this.base.front.includes(p)) this.addToFront = true;
        break;
      case "erase": {
        // Two readings: the front cell under the pointer only, and, for a drag along the front as
        // drawn on the border, the army's front cell the pointer snaps to from across the border.
        // eraseResult picks one: a click must not snap onto the front, since across the border lie
        // the offensive lines it erases.
        if (this.base.front.includes(province)) p = province;
        const snapped = frontPick(store, this.sites, this.faction, province, at);
        const q = this.base.front.includes(snapped) ? snapped : p;
        if (q >= 0 && !this.snapped.includes(q)) this.snapped.push(q);
        break;
      }
      case "offensive":
        // Enemy (or unheld) ground the army is to take.
        if (province >= 0 && store.static?.passable(province) && store.provinces[province]?.controller !== this.faction) p = province;
        break;
      case "fallback":
        if (province >= 0 && store.static?.passable(province) && store.provinces[province]?.controller === this.faction) p = province;
        break;
    }
    if (p >= 0) this.started = true;
    if (p < 0 || this.seen.has(p) || this.picked.length >= MAX_LINE) return;
    this.seen.add(p);
    this.picked.push(p);
  }

  /**
   * The command this stroke sends, and the lines it leaves, or null when it
   * changes nothing. A front is a set (sent in ID order); the other lines keep
   * the order they were drawn in.
   */
  finish(snap = false): { cmd: CommandCmd; lines: Partial<Lines> } | null {
    const a = this.army;
    const base = this.base;
    switch (this.tool) {
      case "front": {
        if (this.picked.length === 0) return null;
        const set = new Set(this.addToFront ? [...base.front, ...this.picked] : this.picked);
        const front = [...set].sort((x, y) => x - y);
        return this.front(front);
      }
      case "offensive": {
        if (this.picked.length === 0) return null;
        const line = [...this.picked];
        let offensives: number[][];
        if (this.extend && base.offensives.length < MAX_OFFENSIVE_LINES) offensives = [...base.offensives, line];
        else if (base.offensives.length > 0) offensives = [...base.offensives.slice(0, -1), line];
        else offensives = [line];
        return { cmd: offensiveCommand(a, offensives), lines: { offensives } };
      }
      case "fallback": {
        if (this.picked.length === 0) return null;
        const fallback = [...this.picked];
        return { cmd: fallbackCommand(a, fallback), lines: { fallback } };
      }
      case "erase": {
        const gone = new Set(snap ? this.snapped : this.picked);
        const front = base.front.filter((p) => !gone.has(p));
        if (front.length === base.front.length) return null;
        return this.front(front);
      }
    }
  }

  /**
   * A front command, unless the front is longer than a command may carry. A
   * front can grow past that by following captures on a large map; cutting it
   * down without a word would lose part of it, so nothing is sent instead.
   */
  private front(front: number[]): { cmd: CommandCmd; lines: Partial<Lines> } | null {
    if (front.length > MAX_LINE) {
      this.tooLong = true;
      return null;
    }
    return { cmd: frontCommand(this.army, front), lines: { front } };
  }
}

/** Distance from a point to the segment a-b. */
export function segmentDistance(p: Point, a: Point, b: Point): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const len2 = dx * dx + dy * dy;
  const t = len2 > 0 ? Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / len2)) : 0;
  return dist(p, { x: a.x + dx * t, y: a.y + dy * t });
}

/** Distance from a point to a line drawn through the points, or Infinity for none. */
export function lineDistance(p: Point, points: readonly Point[]): number {
  if (points.length === 1) return dist(p, points[0]);
  let best = Infinity;
  for (let k = 1; k < points.length; k++) best = Math.min(best, segmentDistance(p, points[k - 1], points[k]));
  return best;
}

/**
 * The offensive or fallback line under a screen point, for the erase tool's
 * click. `toScreen` maps a province to its site on the screen.
 */
export function lineAt(
  p: Point,
  lines: Lines,
  toScreen: (province: number) => Point,
  within: number,
): { kind: "offensive"; index: number } | { kind: "fallback" } | null {
  let best: { kind: "offensive"; index: number } | { kind: "fallback" } | null = null;
  let bestDist = within;
  lines.offensives.forEach((line, index) => {
    const d = lineDistance(p, line.map(toScreen));
    if (d <= bestDist) {
      bestDist = d;
      best = { kind: "offensive", index };
    }
  });
  if (lines.fallback.length > 0) {
    const d = lineDistance(p, lines.fallback.map(toScreen));
    if (d <= bestDist) best = { kind: "fallback" };
  }
  return best;
}

/** What the erase tool's click on a line sends, or null for none. */
export function eraseLine(army: number, lines: Lines, hit: ReturnType<typeof lineAt>): { cmd: CommandCmd; lines: Partial<Lines> } | null {
  if (!hit) return null;
  if (hit.kind === "fallback") return { cmd: fallbackCommand(army, []), lines: { fallback: [] } };
  const offensives = lines.offensives.filter((_, k) => k !== hit.index);
  return { cmd: offensiveCommand(army, offensives), lines: { offensives } };
}

/** A pointer that moves at most this many pixels between down and up makes a click (a tap may jitter). */
export const CLICK_PX = 8;

/**
 * What an eraser stroke sends. `hit` is the offensive or fallback line under
 * the pointer where it ended, `moved` the farthest the pointer got from where
 * it went down, in pixels.
 *
 * - A click (or a tap): the line under it first; if there is none, the front
 *   cell under it, without snapping across the border.
 * - A drag: the front cells it passed, snapping across the border to the
 *   army's front as drawn on the border; if it took none, the line where it
 *   ended (a tap that jittered more than a click).
 */
export function eraseResult(
  stroke: Stroke,
  lines: Lines,
  hit: ReturnType<typeof lineAt>,
  moved: number,
): { cmd: CommandCmd; lines: Partial<Lines> } | null {
  if (moved <= CLICK_PX) return eraseLine(stroke.army, lines, hit) ?? stroke.finish(false);
  return stroke.finish(true) ?? (stroke.tooLong ? null : eraseLine(stroke.army, lines, hit));
}

export { Execution, ExecutionMode };
