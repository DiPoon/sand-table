// The operational layer on the client: which provinces a drag picks up, the
// command each tool sends, and the lines sent but not yet applied. No DOM.
// The rules are in docs/operations-plan.md section 5.14 and
// docs/attack-lines-plan.md section 5.13.
//
// The client never works out where divisions go: it sends lines, and draws
// the posts and paths the server sends back. The one thing it works out is
// the ground a stage would take, to show it (area.ts).

import { Execution, ExecutionMode, LineKind } from "./gen/sandtable/v1/sandtable_pb";
import { dist, type Point } from "./geometry";
import type { CommandCmd } from "./net";
import type { Army, Stage, StaticInfo, Store } from "./store";

export type Tool = "front" | "offensive" | "pocket" | "fallback" | "erase";

/** A line holds at most this many provinces, and an army at most this many stages (section 5.12). */
export const MAX_LINE = 256;
export const MAX_OFFENSIVE_LINES = 8;

/** The lines of an army. */
export interface Lines {
  front: number[];
  stages: Stage[];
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

  /** The server refused the command. Returns what it was to change, if it was one of these. */
  rejected(seq: number): { army: number; lines?: Partial<Lines> } | null {
    const p = this.pending.get(seq);
    if (!p) return null;
    this.pending.delete(seq);
    return { army: p.army, lines: p.lines };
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
    const out: Lines = { front: army.front, stages: army.stages, fallback: army.fallback };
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

// ---- Commands ----

export function frontCommand(army: number, provinces: number[]): CommandCmd {
  return { case: "setFrontLine", value: { armyId: army, provinces } };
}

export function offensiveCommand(army: number, stages: Stage[]): CommandCmd {
  const kinds = { line: LineKind.LINE, pocket: LineKind.POCKET, mainland: LineKind.MAINLAND };
  return { case: "setOffensiveLines", value: { armyId: army, lines: stages.map((s) => ({ provinces: s.provinces, kind: kinds[s.kind] })) } };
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

export function cancelCommand(army: number): CommandCmd {
  return { case: "cancelOrders", value: { armyId: army } };
}

/**
 * The stages with a new one added (section 5.2): a new offensive line takes the
 * place of the last stage if that is an offensive line, unless it is chained
 * (the chain switch or Shift); a pocket always goes after. Null when it would
 * need a ninth stage.
 */
export function withStage(stages: readonly Stage[], stage: Stage, extend: boolean): Stage[] | null {
  const last = stages[stages.length - 1];
  if (stage.kind === "line" && !extend && last?.kind === "line") return [...stages.slice(0, -1), stage];
  if (stages.length >= MAX_OFFENSIVE_LINES) return null;
  return [...stages, stage];
}

// ---- Filling the gaps of a stroke (section 5.13) ----

/**
 * The fewest provinces from a to b through passable ones, both left out; null
 * if there is no way. Neighbours with smaller IDs are tried first.
 */
export function fillGap(st: StaticInfo, a: number, b: number): number[] | null {
  const previous = new Map<number, number>([[a, -1]]);
  const queue = [a];
  for (let head = 0; head < queue.length; head++) {
    const here = queue[head];
    if (here === b) break;
    for (const next of st.neighbours[here]) {
      if (!st.passable(next) || previous.has(next)) continue;
      previous.set(next, here);
      queue.push(next);
    }
  }
  if (!previous.has(b)) return null;
  const path: number[] = [];
  for (let at = previous.get(b)!; at !== a; at = previous.get(at)!) path.push(at);
  return path.reverse();
}

/**
 * The way along the shore from a to b, both left out, for a stroke that went off
 * the map (into the sea) and came back: through coast provinces (cost (1, 0, 1),
 * our own counted the same) and bridges (land next to the coast, cost (3, 1, 1)),
 * the cheapest by those three numbers, then by province ID. Null if there is none.
 */
export function fillAlongShore(st: StaticInfo, a: number, b: number): number[] | null {
  const coast = (p: number) => st.provinces[p]?.coast === true && st.passable(p);
  const bridge = (p: number) => st.passable(p) && !coast(p) && st.neighbours[p].some(coast);
  const best = new Map<number, [number, number, number]>([[a, [0, 0, 0]]]);
  const previous = new Map<number, number>();
  const done = new Set<number>();
  const key = (p: number) => [...best.get(p)!, p];
  for (;;) {
    let here = -1;
    for (const p of best.keys()) {
      if (done.has(p)) continue;
      if (here < 0 || lessKey(key(p), key(here))) here = p;
    }
    if (here < 0) return null;
    if (here === b) break;
    done.add(here);
    const cost = best.get(here)!;
    for (const next of st.neighbours[here]) {
      if (done.has(next) || !(coast(next) || bridge(next))) continue;
      const step = coast(next) ? [1, 0, 1] : [3, 1, 1];
      const value: [number, number, number] = [cost[0] + step[0], cost[1] + step[1], cost[2] + step[2]];
      const known = best.get(next);
      if (!known || lessKey(value, known)) {
        best.set(next, value);
        previous.set(next, here);
      }
    }
  }
  const path: number[] = [];
  for (let at = previous.get(b)!; at !== a; at = previous.get(at)!) path.push(at);
  return path.reverse();
}

function lessKey(a: number[], b: number[]): boolean {
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return a[i] < b[i];
  return false;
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
  private readonly seen = new Set<number>();
  private started = false;
  /** The pointer left the map (over the sea or past its edge) since the last province picked. */
  private offMap = false;
  /** No more provinces are taken: the line is full, or a gap could not be filled. */
  private closed = false;
  /** Set when the line would hold more than MAX_LINE provinces (or a front more than a command carries): nothing is sent. */
  tooLong = false;
  /** Set by finish when the army already has MAX_OFFENSIVE_LINES stages and the line would be one more. */
  stagesFull = false;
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

  /** The pointer is over this province (-1 for none: off the map) at this world point. */
  add(province: number, at: Point) {
    const store = this.store;
    const st = store.static;
    if (this.tool === "offensive") {
      // Any passable province, ours too; again if it is not the one just picked (section 5.13).
      if (!st || province < 0 || !st.passable(province)) {
        if (this.picked.length > 0) this.offMap = true;
        return;
      }
      this.addToLine(st, province);
      return;
    }
    let p = -1;
    switch (this.tool) {
      case "front":
        p = frontPick(store, this.sites, this.faction, province, at);
        if (!this.started && p >= 0 && this.base.front.includes(p)) this.addToFront = true;
        break;
      case "erase":
        // Only the front cell under the pointer, never snapping across the border as the front
        // tool does: across the border lie the offensive lines, which the eraser removes instead.
        if (this.base.front.includes(province)) p = province;
        break;
      case "fallback":
        if (province >= 0 && st?.passable(province) && store.provinces[province]?.controller === this.faction) p = province;
        break;
      case "pocket":
        return; // a pocket is a click, not a stroke
    }
    if (p >= 0) this.started = true;
    if (p < 0 || this.seen.has(p) || this.picked.length >= MAX_LINE) return;
    this.seen.add(p);
    this.picked.push(p);
  }

  /** Takes a province into an offensive line, filling the gap from the last one. */
  private addToLine(st: StaticInfo, province: number) {
    if (this.closed) return;
    const last = this.picked[this.picked.length - 1];
    if (last === province) {
      this.offMap = false;
      return;
    }
    let cells = [province];
    if (last !== undefined && !st.neighbours[last].includes(province)) {
      // Back from off the map: along the shore first; otherwise, or for any other gap, the fewest provinces.
      const fill = (this.offMap ? fillAlongShore(st, last, province) : null) ?? fillGap(st, last, province);
      if (!fill) {
        this.closed = true;
        return;
      }
      cells = [...fill, province];
    }
    this.offMap = false;
    if (this.picked.length + cells.length > MAX_LINE) {
      this.closed = true;
      this.tooLong = true;
      return;
    }
    this.picked.push(...cells);
  }

  /**
   * The command this stroke sends, and the lines it leaves, or null when it
   * changes nothing. A front is a set (sent in ID order); the other lines keep
   * the order they were drawn in.
   */
  finish(): { cmd: CommandCmd; lines: Partial<Lines> } | null {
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
        if (this.picked.length === 0 || this.tooLong) return null;
        const stages = this.stages();
        if (!stages) {
          this.stagesFull = true;
          return null;
        }
        return { cmd: offensiveCommand(a, stages), lines: { stages } };
      }
      case "fallback": {
        if (this.picked.length === 0) return null;
        const fallback = [...this.picked];
        return { cmd: fallbackCommand(a, fallback), lines: { fallback } };
      }
      case "erase": {
        const gone = new Set(this.picked);
        const front = base.front.filter((p) => !gone.has(p));
        if (front.length === base.front.length) return null;
        return this.front(front);
      }
      case "pocket":
        return null;
    }
  }

  /** The army's stages with the line drawn so far in its place, or null if there is no room. */
  stages(): Stage[] | null {
    return withStage(this.base.stages, { kind: "line", provinces: [...this.picked] }, this.extend);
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
 * The stage (offensive line or pocket) or fallback line under a screen point,
 * for the erase tool's click. `toScreen` maps a province to its site on the screen.
 */
export function lineAt(
  p: Point,
  lines: Lines,
  toScreen: (province: number) => Point,
  within: number,
): { kind: "offensive"; index: number } | { kind: "fallback" } | null {
  let best: { kind: "offensive"; index: number } | { kind: "fallback" } | null = null;
  let bestDist = within;
  lines.stages.forEach((stage, index) => {
    const d = lineDistance(p, stage.provinces.map(toScreen));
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
  const stages = lines.stages.filter((_, k) => k !== hit.index);
  return { cmd: offensiveCommand(army, stages), lines: { stages } };
}

/**
 * An eraser stroke whose pointer never got farther than this many pixels from
 * where it went down is a click: a finger's tap may slide a little.
 */
export const TAP_PX = 24;

/**
 * What an eraser stroke sends. `hit` is the offensive or fallback line under
 * the pointer where it ended, `moved` the farthest the pointer got from where
 * it went down, in pixels.
 *
 * - A click (moved at most TAP_PX): the line under it first; if there is none,
 *   the front cell under it.
 * - A longer drag: the front cells it passed over, on our side of the border
 *   (the eraser never snaps across it, where the offensive lines lie). It
 *   never erases a line.
 */
export function eraseResult(
  stroke: Stroke,
  lines: Lines,
  hit: ReturnType<typeof lineAt>,
  moved: number,
): { cmd: CommandCmd; lines: Partial<Lines> } | null {
  if (moved <= TAP_PX) return eraseLine(stroke.army, lines, hit) ?? stroke.finish();
  return stroke.finish();
}

export { Execution, ExecutionMode };
