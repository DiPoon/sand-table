// The ground an offensive line or a pocket would take (docs/attack-lines-plan.md
// sections 5.3, 5.4, 5.12), for the preview and for checking a stroke before it
// is sent. This is the server's crates/sim/src/area.rs written again: the same
// closing path, ties, polygon test, hanging cells, lumps and projection. The
// reference cases in testdata/reference/area (written by the server) keep the
// two the same.
//
// Everything here is public: who holds which province, the map, the capitals.
// No DOM.

import type { Execution } from "./gen/sandtable/v1/sandtable_pb";
import { Execution as Exec } from "./gen/sandtable/v1/sandtable_pb";
import type { Stage, StaticInfo } from "./store";

/** Who holds each province: a faction number, 0 for nobody. By province ID. */
export type Control = ArrayLike<number>;

class Ground {
  constructor(
    readonly st: StaticInfo,
    readonly control: Control,
    readonly faction: number,
  ) {}

  ours(p: number): boolean {
    return this.control[p] === this.faction;
  }

  /** Someone else's ground: passable and not ours (an enemy's, or nobody's). */
  foreign(p: number): boolean {
    return this.st.passable(p) && !this.ours(p);
  }

  coast(p: number): boolean {
    return this.st.provinces[p]?.coast === true;
  }

  /** Passable neighbours, in ID order. */
  neighbours(p: number): number[] {
    return this.st.neighbours[p].filter((q) => this.st.passable(q));
  }

  /** Land off the coast that touches the coast. */
  bridge(p: number): boolean {
    return this.st.passable(p) && !this.coast(p) && this.neighbours(p).some((q) => this.coast(q));
  }

  touchesOurs(p: number): boolean {
    return this.neighbours(p).some((q) => this.ours(q));
  }
}

/** Why an offensive line is not taken: an end that joins nothing, or a coast-to-coast line that closes nowhere. */
export type OpenLine = "end" | "closing";

/** Whether the line's ends join the front or the edge of the map (section 5.3). The line is not empty. */
export function checkLine(st: StaticInfo, control: Control, faction: number, line: readonly number[]): OpenLine | null {
  const g = new Ground(st, control, faction);
  const joined = [line[0], line[line.length - 1]].map((e) => {
    const inland = g.ours(e) || g.touchesOurs(e);
    return { ok: inland || g.coast(e), inland };
  });
  if (joined.some((j) => !j.ok)) return "end";
  const coastOnly = joined.every((j) => !j.inland);
  if (coastOnly && closing(g, line) === null) return "closing";
  return null;
}

/** The closing path from the line's last province to its first, both ends included; null for none. */
export function closingPath(st: StaticInfo, control: Control, faction: number, line: readonly number[]): number[] | null {
  return closing(new Ground(st, control, faction), line);
}

function closing(g: Ground, line: readonly number[]): number[] | null {
  const first = line[0];
  const last = line[line.length - 1];
  if (first === last) {
    if (g.ours(first)) return [first];
    // A tail: to the nearest ground of ours and back the same way.
    const path = search(g, first, null);
    if (!path) return null;
    return [...path, ...path.slice(0, -1).reverse()];
  }
  // Start from the end with the smaller ID, so that the drawing direction does not matter.
  const [start, goal] = first < last ? [first, last] : [last, first];
  const path = search(g, start, goal);
  if (!path) return null;
  if (path[0] !== last) path.reverse();
  return path;
}

/** (weight of foreign provinces, foreign bridges, provinces), compared in that order. */
type Cost = [number, number, number];

interface Entry {
  cost: Cost;
  province: number;
  touched: boolean;
}

/** Entries in the order the server's queue pops them: (cost, province ID, false before true). */
function before(a: Entry, b: Entry): boolean {
  for (let i = 0; i < 3; i++) if (a.cost[i] !== b.cost[i]) return a.cost[i] < b.cost[i];
  if (a.province !== b.province) return a.province < b.province;
  return !a.touched && b.touched;
}

/** A binary min-heap of entries. */
class Queue {
  private items: Entry[] = [];

  get size(): number {
    return this.items.length;
  }

  push(e: Entry) {
    const items = this.items;
    items.push(e);
    let i = items.length - 1;
    while (i > 0) {
      const parent = (i - 1) >> 1;
      if (!before(items[i], items[parent])) break;
      [items[i], items[parent]] = [items[parent], items[i]];
      i = parent;
    }
  }

  pop(): Entry {
    const items = this.items;
    const top = items[0];
    const end = items.pop()!;
    if (items.length > 0) {
      items[0] = end;
      let i = 0;
      for (;;) {
        const l = 2 * i + 1;
        const r = l + 1;
        let m = i;
        if (l < items.length && before(items[l], items[m])) m = l;
        if (r < items.length && before(items[r], items[m])) m = r;
        if (m === i) break;
        [items[i], items[m]] = [items[m], items[i]];
        i = m;
      }
    }
    return top;
  }
}

function less(a: Cost, b: Cost): boolean {
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] < b[i];
  return false;
}

function same(a: Cost | undefined, b: Cost): boolean {
  return !!a && a[0] === b[0] && a[1] === b[1] && a[2] === b[2];
}

/**
 * The closing path's Dijkstra over (province, passed our ground). With a goal it
 * looks for (goal, true); without one (a tail) for the first state that is true.
 * Returns the path from start.
 */
function search(g: Ground, start: number, goal: number | null): number[] | null {
  const n = g.st.provinces.length;
  const slot = (p: number, touched: boolean) => p * 2 + (touched ? 1 : 0);
  const best: (Cost | undefined)[] = new Array(n * 2);
  // The state before each on the cheapest way; -1 for the start and for states not reached.
  const previous: number[] = new Array(n * 2).fill(-1);
  const queue = new Queue();
  const target = goal ?? start;
  const begin = { province: start, touched: g.ours(start) };
  const startSlot = slot(begin.province, begin.touched);
  best[startSlot] = [0, 0, 0];
  queue.push({ cost: [0, 0, 0], province: start, touched: begin.touched });
  const walkable = (p: number) => g.ours(p) || g.coast(p) || g.bridge(p);
  let arrived = -1;
  while (queue.size > 0) {
    const { cost, province: here, touched } = queue.pop();
    const at = slot(here, touched);
    if (!same(best[at], cost)) continue;
    const done = goal === null ? touched : here === goal && touched;
    if (done) {
      arrived = at;
      break;
    }
    const isStart = here === begin.province && touched === begin.touched;
    if (!isStart && !walkable(here)) continue;
    for (const next of g.neighbours(here)) {
      if (!walkable(next) && next !== target) continue;
      const step: Cost = g.ours(next) ? [0, 0, 1] : g.bridge(next) ? [3, 1, 1] : [1, 0, 1];
      const flag = touched || g.ours(next);
      const value: Cost = [cost[0] + step[0], cost[1] + step[1], cost[2] + step[2]];
      const to = slot(next, flag);
      const known = best[to];
      if (!known || less(value, known)) {
        best[to] = value;
        previous[to] = at;
        queue.push({ cost: value, province: next, touched: flag });
      }
    }
  }
  if (arrived < 0) return null;
  let at = arrived;
  const path = [at >> 1];
  while (previous[at] >= 0) {
    at = previous[at];
    path.push(at >> 1);
  }
  return path.reverse();
}

/**
 * An offensive line's ground (section 5.4): the foreign provinces it passes, the
 * foreign provinces the line and its closing path enclose, and those hanging
 * between the closing path and the sea. Ascending ID. With no closing path, the
 * foreign provinces it passes only.
 */
export function lineArea(st: StaticInfo, control: Control, faction: number, line: readonly number[]): number[] {
  const g = new Ground(st, control, faction);
  const n = st.provinces.length;
  const taken = new Array<boolean>(n).fill(false);
  for (const p of line) if (g.foreign(p)) taken[p] = true;
  const close = closing(g, line);
  if (close) {
    const inner = close.length >= 2 ? close.slice(1, -1) : [];
    const onWalk = new Array<boolean>(n).fill(false);
    const walk = [...line, ...inner];
    for (const p of walk) {
      onWalk[p] = true;
      if (g.foreign(p)) taken[p] = true;
    }
    const polygon: [number, number][] = walk.map((p) => [st.provinces[p].x, st.provinces[p].y]);
    for (let p = 0; p < n; p++) {
      if (!onWalk[p] && g.foreign(p) && inside(polygon, [st.provinces[p].x, st.provinces[p].y])) taken[p] = true;
    }
    const hanging: number[] = [];
    for (const c of inner) {
      if (!g.foreign(c)) continue;
      for (const q of g.neighbours(c)) {
        const free = g.foreign(q) && !onWalk[q] && !taken[q];
        if (free && g.neighbours(q).every((r) => taken[r] || g.ours(r))) hanging.push(q);
      }
    }
    for (const q of hanging) taken[q] = true;
  }
  const out: number[] = [];
  for (let p = 0; p < n; p++) if (taken[p]) out.push(p);
  return out;
}

/**
 * Whether a point lies inside the closed polygon: the even-odd ray test in
 * integers, the server's formula letter for letter. Coordinates are km, so the
 * products stay far below 2⁵³.
 */
export function inside(polygon: readonly (readonly [number, number])[], p: readonly [number, number]): boolean {
  if (polygon.length < 3) return false;
  let crossings = 0;
  for (let k = 0; k < polygon.length; k++) {
    const a = polygon[k];
    const b = polygon[(k + 1) % polygon.length];
    if (a[1] > p[1] !== b[1] > p[1]) {
      const dy = b[1] - a[1];
      const dx = b[0] - a[0];
      const l = (p[0] - a[0]) * dy;
      const r = (p[1] - a[1]) * dx;
      if ((dy > 0 && l < r) || (dy < 0 && l > r)) crossings++;
    }
  }
  return crossings % 2 === 1;
}

/** Foreign provinces in lumps of neighbours, and which lumps are the mainland (section 5.12). */
export class Lumps {
  /** The lump of each province, -1 if it is not foreign. */
  private readonly lump: number[];
  private readonly mainland: boolean[];

  constructor(st: StaticInfo, control: Control, faction: number) {
    const g = new Ground(st, control, faction);
    const n = st.provinces.length;
    this.lump = new Array<number>(n).fill(-1);
    const sizes: number[] = [];
    for (let p = 0; p < n; p++) {
      if (this.lump[p] >= 0 || !g.foreign(p)) continue;
      const id = sizes.length;
      sizes.push(0);
      this.lump[p] = id;
      const queue = [p];
      for (let head = 0; head < queue.length; head++) {
        const here = queue[head];
        sizes[id]++;
        for (const next of g.neighbours(here)) {
          if (this.lump[next] < 0 && g.foreign(next)) {
            this.lump[next] = id;
            queue.push(next);
          }
        }
      }
    }
    this.mainland = sizes.map(() => false);
    for (const f of st.factions) {
      if (f.id === faction || f.capital < 0) continue;
      const id = this.lump[f.capital];
      if (id >= 0) this.mainland[id] = true;
    }
    if (!this.mainland.includes(true) && sizes.length > 0) {
      let biggest = 0;
      for (let id = 1; id < sizes.length; id++) if (sizes[id] > sizes[biggest]) biggest = id;
      this.mainland[biggest] = true;
    }
  }

  trapped(p: number): boolean {
    const id = this.lump[p];
    return id >= 0 && !this.mainland[id];
  }

  members(p: number): number[] {
    const id = this.lump[p];
    const out: number[] = [];
    if (id < 0) return out;
    this.lump.forEach((l, q) => {
      if (l === id) out.push(q);
    });
    return out;
  }
}

/** A lump none of whose provinces touches ours is "out of reach": nothing can be attacked. */
export type Pocket =
  | { kind: "ours" }
  | { kind: "trapped"; area: number[] }
  | { kind: "mainland"; area: number[] }
  | { kind: "outOfReach" };

/** What the province pointed at is in this picture. */
export function pocket(st: StaticInfo, control: Control, faction: number, p: number): Pocket {
  if (control[p] === faction || !st.passable(p)) return { kind: "ours" };
  const lumps = new Lumps(st, control, faction);
  const members = lumps.members(p);
  const g = new Ground(st, control, faction);
  if (!members.some((q) => g.touchesOurs(q))) return { kind: "outOfReach" };
  return { kind: lumps.trapped(p) ? "trapped" : "mainland", area: members };
}

/** An army as the projection needs it. */
export interface ArmyStages {
  id: number;
  executing: Execution;
  stages: readonly Stage[];
  area: readonly number[] | null;
}

export function sameStage(a: Stage | undefined, b: Stage | undefined): boolean {
  return !!a && !!b && a.kind === b.kind && a.provinces.length === b.provinces.length && a.provinces.every((p, i) => p === b.provinces[i]);
}

/**
 * The projected picture P(A, k) (section 5.3): the control now, with the
 * faction's armies in ID order painting the ground of their offensive lines in
 * turn. Army `army` paints `stages` before index k only; the others paint all
 * their stages as the view has them. A stage that is an army's running first
 * stage with an area set paints that area.
 */
export function projection(
  st: StaticInfo,
  control: Control,
  faction: number,
  armies: readonly ArmyStages[],
  army: number,
  stages: readonly Stage[],
  k: number,
): number[] {
  const out = Array.from(control);
  const ordered = [...armies].sort((a, b) => a.id - b.id);
  for (const other of ordered) {
    const mine = other.id === army;
    const list = mine ? stages.slice(0, k) : other.stages;
    // The picture with only that army's own standing stages painted.
    const alone = Array.from(control);
    for (const [i, stage] of list.entries()) {
      const running =
        i === 0 && other.executing === Exec.OFFENSIVE && sameStage(other.stages[0], stage) && other.area !== null;
      // Another army's stages are painted only as far as it can reach them without waiting on
      // another army (issue #29, "waits that cannot end"): stop at its first stage that is not
      // running and does not stand on its own.
      if (!mine && !running && !standsAlone(st, alone, faction, stage)) break;
      if (stage.kind !== "line") continue;
      const area = running && other.area ? other.area : lineArea(st, out, faction, stage.provinces);
      if (!mine && i + 1 < list.length) {
        const own = running && other.area ? other.area : lineArea(st, alone, faction, stage.provinces);
        for (const p of own) alone[p] = faction;
      }
      for (const p of area) out[p] = faction;
    }
  }
  return out;
}

/** Whether a stage stands on its own in `alone` (only that army's earlier stages painted). */
function standsAlone(st: StaticInfo, alone: Control, faction: number, stage: Stage): boolean {
  if (stage.kind === "line") return checkLine(st, alone, faction, stage.provinces) === null;
  const kind = pocket(st, alone, faction, stage.provinces[0]).kind;
  if (stage.kind === "mainland") return kind !== "outOfReach";
  return kind === "ours" || kind === "trapped";
}

/**
 * The other armies a waiting army waits on (issue #29, "waits that cannot end"):
 * those without whose stages its first stage would no longer hold in its
 * picture P(A, 0). Empty when it waits on no single army.
 */
export function waitingOn(
  st: StaticInfo,
  control: Control,
  faction: number,
  armies: readonly ArmyStages[],
  army: number,
): number[] {
  const self = armies.find((a) => a.id === army);
  const stage = self?.stages[0];
  if (!self || !stage) return [];
  const holds = (others: readonly ArmyStages[]) => {
    const picture = projection(st, control, faction, others, army, self.stages, 0);
    return stage.kind === "line"
      ? checkLine(st, picture, faction, stage.provinces) === null
      : pocket(st, picture, faction, stage.provinces[0]).kind === "trapped";
  };
  return armies
    .filter((b) => b.id !== army && b.stages.length > 0)
    .filter((b) => !holds(armies.filter((a) => a.id !== b.id)))
    .map((b) => b.id);
}

/**
 * What the pocket tool points at (section 5.13): the province in the picture once the lines set are
 * done, `stages` being the army's with what was sent for it. The other armies count as the view has
 * them, as the server will see them. When orders sent to them and not applied yet (`sent`: the armies
 * with those laid over) would make it something else, it is "unsettled": ground a road just drawn is
 * to cut off must not be taken for the mainland. An army whose first stage those change loses the
 * ground set for the old one, as on the server.
 */
export function pointAt(
  st: StaticInfo,
  control: Control,
  faction: number,
  armies: readonly ArmyStages[],
  sent: readonly ArmyStages[],
  army: number,
  stages: readonly Stage[],
  province: number,
): Pocket | { kind: "unsettled" } {
  const seen = (all: readonly ArmyStages[]) =>
    pocket(st, projection(st, control, faction, all, army, stages, stages.length), faction, province);
  const found = seen(armies);
  const later = sent.map((a) => {
    const now = armies.find((v) => v.id === a.id);
    return sameStage(now?.stages[0], a.stages[0]) ? a : { ...a, area: null };
  });
  return seen(later).kind === found.kind ? found : { kind: "unsettled" };
}

/** What is wrong with a stage, if anything. */
export type StageFault = { kind: "open"; why: OpenLine } | { kind: "notTrapped" } | { kind: "outOfReach" };

/**
 * Checks the stages an army is to get, as the server does (section 5.3): each
 * stage the army does not hold already (by kind and provinces) in its picture
 * P(A, k). Returns the first fault and the index of its stage, or null.
 */
export function checkStages(
  st: StaticInfo,
  control: Control,
  faction: number,
  armies: readonly ArmyStages[],
  army: number,
  held: readonly Stage[],
  stages: readonly Stage[],
): { index: number; fault: StageFault } | null {
  for (let k = 0; k < stages.length; k++) {
    const stage = stages[k];
    if (held.some((h) => sameStage(h, stage))) continue;
    const picture = projection(st, control, faction, armies, army, stages, k);
    if (stage.kind === "line") {
      const why = checkLine(st, picture, faction, stage.provinces);
      if (why) return { index: k, fault: { kind: "open", why } };
    } else {
      const found = pocket(st, picture, faction, stage.provinces[0]).kind;
      if (found === "mainland" && stage.kind === "pocket") return { index: k, fault: { kind: "notTrapped" } };
      if (found === "outOfReach") return { index: k, fault: { kind: "outOfReach" } };
    }
  }
  return null;
}

/**
 * The ground each stage would take, for drawing: the part not yet ours of the
 * running first stage's ground from the server if it has one, otherwise what this stage would take once the
 * stages before it are done (ground to take: its lump in that picture, or
 * nothing if it can not be taken, or was to be cut off and is not). `computed` tells which ones were worked out here.
 */
export function stageAreas(
  st: StaticInfo,
  control: Control,
  faction: number,
  armies: readonly ArmyStages[],
  army: ArmyStages,
  stages: readonly Stage[],
): { area: number[]; computed: boolean }[] {
  return stages.map((stage, k) => {
    if (k === 0 && army.area && army.executing === Exec.OFFENSIVE && sameStage(army.stages[0], stage)) {
      // The server's ground holds our own provinces inside the line too (to take back if lost): only the rest is filled.
      return { area: army.area.filter((p) => control[p] !== faction), computed: false };
    }
    const picture = projection(st, control, faction, armies, army.id, stages, k);
    if (stage.kind === "line") {
      if (checkLine(st, picture, faction, stage.provinces)) return { area: [], computed: true };
      return { area: lineArea(st, picture, faction, stage.provinces), computed: true };
    }
    const found = pocket(st, picture, faction, stage.provinces[0]);
    const taken = found.kind === "trapped" || (found.kind === "mainland" && stage.kind === "mainland");
    return { area: taken ? found.area : [], computed: true };
  });
}

/**
 * Why the server refused stages with OPEN_LINE (section 5.3): the line stages
 * sent, looked at again in order (skipping those the army holds) in their
 * pictures, the ends first; the first fault found, or null if none is found
 * now (the view has moved on since).
 */
export function refusedLine(
  st: StaticInfo,
  control: Control,
  faction: number,
  armies: readonly ArmyStages[],
  army: number,
  held: readonly Stage[],
  stages: readonly Stage[],
): OpenLine | null {
  for (let k = 0; k < stages.length; k++) {
    const stage = stages[k];
    if (stage.kind !== "line" || held.some((h) => sameStage(h, stage))) continue;
    const why = checkLine(st, projection(st, control, faction, armies, army, stages, k), faction, stage.provinces);
    if (why) return why;
  }
  return null;
}
