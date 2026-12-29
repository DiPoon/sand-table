// Construction and new divisions, with the commands sent but not applied yet. Knows the store, not the DOM.

import { type Command, Facility, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, ProductionKind } from "./gen/sandtable/v1/staff_pb";
import { LINES, type ProductionList, type Store, switchable, tearsDown, type Work } from "./store";

/** `waters` builds nothing: it paints the seas that supplies are not to go over. */
export type BuildTool = "factory" | "hub" | "rail" | "raise" | "waters";

export type WorksCommand =
  | { case: "build"; value: { facility: Facility; provinces: number[]; level: number } }
  | { case: "buildRail"; value: { route: number[]; level: number } }
  | { case: "demolish"; value: { facility: Facility; provinces: number[] } }
  | { case: "demolishRail"; value: { route: number[] } }
  | { case: "raise"; value: { province: number; unitType: number; armyId: number; count: number } }
  | { case: "pauseWorks"; value: { workIds: number[]; paused: boolean } }
  | { case: "cancelWorks"; value: { workIds: number[] } };

/** The list with one line in front of another, or last. */
export function moved(list: ProductionList, kind: ProductionKind, before: ProductionKind | undefined): ProductionList {
  const line = list.lines.find((l) => l.kind === kind)!;
  const rest = list.lines.filter((l) => l !== line);
  const at = before === undefined ? rest.length : rest.findIndex((l) => l.kind === before);
  return { ...list, lines: [...rest.slice(0, at), line, ...rest.slice(at)] };
}

/** The list with a line switched on or off. */
export function switched(list: ProductionList, kind: ProductionKind, on: boolean): ProductionList {
  return { ...list, lines: list.lines.map((l) => (l.kind === kind && switchable(kind) ? { ...l, on } : l)) };
}

/** The list in its first order, with the same lines on. */
export function standard(list: ProductionList): ProductionList {
  return { ...list, lines: LINES.map((kind) => list.lines.find((l) => l.kind === kind)!) };
}

/** One line of the list: a work, or the edges of a railway that go together. */
export interface Job {
  key: string;
  works: Work[];
  /** Products spent, and needed in all, from the present level to the goal. Ticks of the level that goes now where something is torn down. */
  done: number;
  total: number;
  /** Received in the last tick, and the most it could have. */
  received: number;
  pace: number;
}

/** A line of the production list with the works that stand there. */
export interface Row {
  line: ProductionKind;
  jobs: Job[];
  /** Products that went here in the last tick. */
  received: number;
  /** Whether anything here could take products. */
  wanting: boolean;
  /** Below a line without end: nothing is left for it. */
  unreached?: boolean;
  /** Why most of the divisions of a line of recovery go short, if any do. */
  lack?: Lack;
}

interface Pending {
  cmd: WorksCommand;
  applyTick: number; // -1 until accepted
}

/** What can be built, and the work that tears it down. */
export type BuildKind = WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL;
const RAZES: Record<BuildKind, WorkKind> = {
  [WorkKind.FACTORY]: WorkKind.DEMOLISH_FACTORY,
  [WorkKind.HUB]: WorkKind.DEMOLISH_HUB,
  [WorkKind.RAIL]: WorkKind.DEMOLISH_RAIL,
};
/** What each work that tears down does away with. */
const RAZED: Partial<Record<WorkKind, BuildKind>> = {
  [WorkKind.DEMOLISH_FACTORY]: WorkKind.FACTORY,
  [WorkKind.DEMOLISH_HUB]: WorkKind.HUB,
  [WorkKind.DEMOLISH_RAIL]: WorkKind.RAIL,
};

export class Works {
  private pending = new Map<number, Pending>();
  /** The list as last changed, until the staff has it. */
  private wish: { seq: number; list: ProductionList } | null = null;
  readonly #store: Store;

  constructor(store: Store) {
    this.#store = store;
  }

  restore(commands: readonly Command[], snapshotTick: number) {
    this.pending.clear();
    this.wish = null;
    let key = -1;
    for (const { cmd } of commands) {
      let known: WorksCommand;
      switch (cmd.case) {
        case "build":
        case "buildRail":
        case "demolish":
        case "demolishRail":
        case "raise":
        case "pauseWorks":
        case "cancelWorks":
          known = cmd;
          break;
        default:
          continue;
      }
      this.sent(key--, known, snapshotTick + 1);
    }
  }

  sent(seq: number, cmd: WorksCommand, applyTick = -1) {
    this.pending.set(seq, { cmd, applyTick });
  }

  /** The list as the player wants it now. */
  list(): ProductionList {
    return this.wish?.list ?? this.#store.production.list;
  }

  /** The player changed the list: shown at once, and kept until the plan has it. */
  listSent(seq: number, list: ProductionList) {
    this.wish = { seq, list };
  }

  /** The order of the lines as at first. */
  isStandard(): boolean {
    return this.list().lines.every(({ kind }, i) => kind === LINES[i]);
  }

  /** Whether the list ordered this work. */
  byList(work: Work): boolean {
    return this.#store.production.works.has(work.id);
  }

  accepted(seq: number, applyTick: number) {
    if (this.wish?.seq === seq) this.wish = null;
    const p = this.pending.get(seq);
    if (p) p.applyTick = applyTick;
  }

  rejected(seq: number): boolean {
    if (this.wish?.seq === seq) {
      this.wish = null;
      return true;
    }
    return this.pending.delete(seq);
  }

  reached(tick: number) {
    for (const [seq, p] of this.pending) if (p.applyTick >= 0 && tick >= p.applyTick) this.pending.delete(seq);
  }

  private level(kind: WorkKind, a: number, b: number): number {
    const p = this.#store.provinces[a];
    if (kind === WorkKind.FACTORY || kind === WorkKind.DEMOLISH_FACTORY) return p?.factory ?? 0;
    if (kind === WorkKind.HUB || kind === WorkKind.DEMOLISH_HUB) return p?.hub ?? 0;
    return this.#store.rail(a, b)?.level ?? 0;
  }

  /** The works once the commands sent are applied. New ones have no number yet: their ID is negative. */
  current(): Work[] {
    let works = this.#store.works.map((w) => ({ ...w }));
    let id = -1;
    // A facility is either built or torn down: what is ordered last takes the place of the other.
    const drop = (kind: WorkKind, a: number, b: number) => {
      works = works.filter((w) => !(w.kind === kind && w.province === a && w.other === b));
    };
    const build = (kind: BuildKind, a: number, b: number, level: number) => {
      const here = this.level(kind, a, b);
      if (here > level) return;
      drop(RAZES[kind], a, b);
      if (here === level) return;
      const known = works.find((w) => w.kind === kind && w.province === a && w.other === b);
      if (known) known.level = level;
      else works.push(newWork(id--, kind, a, b, level));
    };
    const raze = (kind: BuildKind, a: number, b: number) => {
      if (!this.level(kind, a, b) || works.some((w) => w.kind === RAZES[kind] && w.province === a && w.other === b)) return;
      drop(kind, a, b);
      works.push(newWork(id--, RAZES[kind], a, b, 0));
    };
    for (const { cmd } of this.pending.values()) {
      switch (cmd.case) {
        case "build": {
          const kind = cmd.value.facility === Facility.FACTORY ? WorkKind.FACTORY : WorkKind.HUB;
          for (const p of cmd.value.provinces) build(kind, p, 0, cmd.value.level);
          break;
        }
        case "buildRail":
          for (const [a, b] of edgesOf(cmd.value.route)) build(WorkKind.RAIL, a, b, cmd.value.level);
          break;
        case "demolish":
          for (const p of cmd.value.provinces) raze(cmd.value.facility === Facility.FACTORY ? WorkKind.FACTORY : WorkKind.HUB, p, 0);
          break;
        case "demolishRail":
          for (const [a, b] of edgesOf(cmd.value.route)) raze(WorkKind.RAIL, a, b);
          break;
        case "raise":
          for (let k = 0; k < cmd.value.count; k++) {
            works.push({ ...newWork(id--, WorkKind.RAISE, cmd.value.province, 0, 0), unitType: cmd.value.unitType, army: cmd.value.armyId });
          }
          break;
        case "pauseWorks":
          for (const w of works) if (cmd.value.workIds.includes(w.id)) w.paused = cmd.value.paused;
          break;
        case "cancelWorks":
          works = works.filter((w) => !cmd.value.workIds.includes(w.id));
          break;
      }
    }
    // What is raised for a corps goes on without one once the corps is dissolved.
    for (const w of works) if (w.army && this.#store.plans.dissolving(w.army)) w.army = 0;
    return works;
  }

  /** The level a facility will have once everything ordered is built. */
  goal(kind: WorkKind.FACTORY | WorkKind.HUB, province: number): number {
    const work = this.current().find((w) => w.kind === kind && w.province === province);
    return Math.max(this.level(kind, province, 0), work?.level ?? 0);
  }

  /** What building up to a level from what is there costs, in products. */
  cost(kind: WorkKind, a: number, b: number, level: number): number {
    const costs = this.costs(kind);
    const spent = this.spent(kind, a, b);
    const from = this.level(kind, a, b);
    return Math.max(0, costs.slice(from, level).reduce((x, y) => x + y, 0) - spent);
  }

  /** Products spent so far on the level being built, or left off. */
  private spent(kind: WorkKind, a: number, b: number): number {
    if (kind === WorkKind.RAIL) return this.#store.rail(a, b)?.work ?? 0;
    const own = this.#store.provinces[a]?.own;
    return (kind === WorkKind.HUB ? own?.hubWork : own?.factoryWork) ?? 0;
  }

  /** What one more level above a goal takes: less what is there already, if that is the next to be built. */
  private next(kind: WorkKind, a: number, b: number, goal: number): number {
    return this.costs(kind)[goal] - (goal === this.level(kind, a, b) ? this.spent(kind, a, b) : 0);
  }

  /** Facilities left half-built: no work goes on there, and the next one will go on from what is there. Their ID is 0. */
  leftovers(): Work[] {
    const { provinces, rails } = this.#store;
    const busy = new Set(this.current().map((w) => `${w.kind}:${w.province}:${w.other}`));
    const out: Work[] = [];
    const add = (kind: WorkKind, at: number) => {
      if (this.spent(kind, at, 0) > 0 && !busy.has(`${kind}:${at}:0`)) {
        out.push({ ...newWork(0, kind, at, 0, this.level(kind, at, 0) + 1), paused: true });
      }
    };
    provinces.forEach((p, id) => {
      if (!p.own) return;
      add(WorkKind.FACTORY, id);
      add(WorkKind.HUB, id);
    });
    for (const r of rails) {
      if ((r.work ?? 0) > 0 && !busy.has(`${WorkKind.RAIL}:${r.a}:${r.b}`)) {
        out.push({ ...newWork(0, WorkKind.RAIL, r.a, r.b, r.level + 1), paused: true });
      }
    }
    return out;
  }

  private costs(kind: WorkKind): number[] {
    const { factoryCost, hubCost, railCost } = this.#store.static!.economy;
    return kind === WorkKind.FACTORY ? factoryCost : kind === WorkKind.HUB ? hubCost : railCost;
  }

  private ours(p: number): boolean {
    const { static: st, provinces, factionId } = this.#store;
    return !!st?.passable(p) && provinces[p]?.controller === factionId;
  }

  /**
   * What one more level of a facility in these provinces takes: a command for each goal, and the
   * cost. There is an end to the works a side may have: the provinces that come first have them,
   * and `left` is how many go without.
   */
  extend(kind: WorkKind.FACTORY | WorkKind.HUB, provinces: readonly number[]): { cmds: WorksCommand[]; cost: number; sites: number; left: number; gain: number; ticks: number } {
    const room = this.room();
    let left = 0;
    const goals = new Map<number, number[]>();
    let cost = 0;
    let sites = 0;
    let gain = 0; // in what is made each tick
    let ticks = 0; // at the fastest, the levels ordered before included
    const { factoryPace, hubPace } = this.#store.static!.economy;
    const pace = kind === WorkKind.FACTORY ? factoryPace : hubPace;
    const output = (level: number) => this.#store.static!.economy.factoryOutput[level - 1] ?? 0;
    for (const p of new Set(provinces)) {
      const goal = this.goal(kind, p) + 1;
      if (!this.ours(p) || goal > this.costs(kind).length) continue;
      if (!room(kind, p, 0)) {
        left++;
        continue;
      }
      goals.set(goal, [...(goals.get(goal) ?? []), p]);
      cost += this.next(kind, p, 0, goal - 1);
      sites++;
      ticks = Math.max(ticks, Math.ceil(this.cost(kind, p, 0, goal) / pace));
      if (kind === WorkKind.FACTORY) gain += output(goal) - output(goal - 1);
    }
    const facility = kind === WorkKind.FACTORY ? Facility.FACTORY : Facility.HUB;
    const cmds = [...goals].flatMap(([level, provinces]) => inParts(provinces, MAX_SITES)
      .map((provinces): WorksCommand => ({ case: "build", value: { facility, provinces, level } })));
    return { cmds, cost, sites, left, gain, ticks };
  }

  /** Tells for one facility after another whether there is room for its work, which then takes it. One that has a work already needs none. */
  private room(): (kind: BuildKind, a: number, b: number) => boolean {
    const works = this.current();
    const known = new Set(works.map((w) => `${RAZED[w.kind] ?? w.kind}:${w.province}:${w.other}`));
    let free = MAX_WORKS - works.length;
    return (kind, a, b) => known.has(`${kind}:${a}:${b}`) || free-- > 0;
  }

  /**
   * A route along own provinces through the given ones, in order: neighbours
   * directly, others by the fewest steps. Going back over it takes back what
   * was beyond. Null where none leads.
   */
  route(through: readonly number[]): number[] | null {
    const st = this.#store.static;
    if (!st || !through.length || !through.every((p) => this.ours(p))) return null;
    const route = [through[0]];
    for (const to of through.slice(1)) {
      const from = route.at(-1)!;
      if (from === to) continue;
      const previous = new Map<number, number>([[from, from]]);
      const queue = [from];
      for (let k = 0; k < queue.length && !previous.has(to); k++) {
        for (const q of st.neighbours[queue[k]]) {
          if (previous.has(q) || !this.ours(q)) continue;
          previous.set(q, queue[k]);
          queue.push(q);
        }
      }
      if (!previous.has(to)) return null;
      const leg = [to];
      while (leg[0] !== from) leg.unshift(previous.get(leg[0])!);
      for (const p of leg.slice(1)) {
        const before = route.indexOf(p);
        if (before >= 0) route.length = before;
        route.push(p);
      }
    }
    return route;
  }

  /**
   * The orders for a railway along a route: one level more than its narrowest
   * stretch, so that a half-built or narrow part is brought up to the rest first.
   * Only the stretches below that level are ordered, one command for each piece:
   * the order sets the goal, and would lower one that is higher already. `left` is as in `extend`:
   * the railway ends where there is no room for more works.
   */
  railway(route: readonly number[]): { cmds: WorksCommand[]; level: number; cost: number; edges: number; left: number } | null {
    const works = this.current();
    const goal = ([a, b]: readonly [number, number]) =>
      Math.max(this.level(WorkKind.RAIL, a, b), works.find((w) => w.kind === WorkKind.RAIL && w.province === a && w.other === b)?.level ?? 0);
    const edges = edgesOf(route);
    if (!edges.length) return null;
    const level = Math.min(...edges.map(goal)) + 1;
    if (level > this.costs(WorkKind.RAIL).length) return null;
    const room = this.room();
    const all = edges.filter((e) => goal(e) < level);
    const end = all.findIndex(([a, b]) => !room(WorkKind.RAIL, a, b));
    const open = end < 0 ? all : all.slice(0, end);
    const laid = new Set(open.map(([a, b]) => `${a}:${b}`));
    const cost = open.reduce((sum, [a, b]) => sum + this.next(WorkKind.RAIL, a, b, goal([a, b])), 0);
    const pieces: number[][] = [];
    route.slice(1).forEach((b, i) => {
      const a = route[i];
      if (!laid.has(`${Math.min(a, b)}:${Math.max(a, b)}`)) return;
      const last = pieces.at(-1);
      if (last?.at(-1) === a && last.length <= MAX_SITES) last.push(b);
      else pieces.push([a, b]);
    });
    const cmds = pieces.map((route): WorksCommand => ({ case: "buildRail", value: { route, level } }));
    return { cmds, level, cost, edges: open.length, left: all.length - open.length };
  }

  /** The lines of the list, with the works that stand at each. */
  rows(): Row[] {
    const works = this.current();
    const { works: auto, standings } = this.#store.production;
    const rows = this.list().lines.map(({ kind }): Row => {
      const here = works.filter((w) => (auto.get(w.id) ?? ProductionKind.MANUAL) === kind);
      return { line: kind, jobs: this.jobs(here), received: 0, wanting: false, unreached: standings.find((s) => s.kind === kind)?.unreached };
    });
    this.share(rows);
    return rows;
  }

  /** Adds up what went to each row: to its jobs, or to the divisions it recovers. */
  private share(rows: Row[]) {
    const { divisions, provinces, static: st, factionId } = this.#store;
    // As the staff sorts them: those next to land of another nation come first, in a battle or not.
    const front = (p: number) => st!.neighbours[p].some((q) =>
      st!.passable(q) && ![0, factionId].includes(provinces[q]?.controller ?? 0));
    const line = (kind: ProductionKind) => rows.find((r) => r.line === kind);
    const short = new Map<Row, Map<Lack, number>>();
    for (const d of divisions) {
      // Who fights in land of another nation draws on the province it came from. Without one it is on neither line.
      const at = [d.province, d.enteredFrom].find((p) => provinces[p]?.controller === factionId);
      if (!d.own || at === undefined) continue;
      const fighting = !d.retreating && front(at);
      const row = line(fighting ? ProductionKind.FIGHTING : ProductionKind.RESTING);
      if (!row) continue;
      row.received += d.received;
      // One that is cut off may want nothing yet.
      const wants = d.strength < (st?.unitTypes[d.type]?.maxStrength ?? 0);
      row.wanting ||= d.received > 0 || wants;
      if (wants && d.lack !== Lack.UNSPECIFIED) {
        const count = short.get(row) ?? new Map<Lack, number>();
        short.set(row, count.set(d.lack, (count.get(d.lack) ?? 0) + 1));
      }
    }
    for (const [row, count] of short) row.lack = [...count].sort((a, b) => b[1] - a[1] || a[0] - b[0])[0][0];
    for (const row of rows) {
      for (const job of row.jobs) {
        row.received += job.received;
        row.wanting ||= job.works.some((w) => !w.paused && !tearsDown(w.kind));
      }
    }
  }

  /** Whether a facility is being torn down: ordering one more level there stops that. */
  razing(kind: BuildKind, a: number, b = 0): boolean {
    return this.current().some((w) => w.kind === RAZES[kind] && w.province === a && w.other === b);
  }

  /**
   * What tears down a facility of the player's, or the railway from a province to another one: the
   * command, its level and how long all of it takes. Null where there is none, or it is torn down already.
   */
  raze(kind: BuildKind, a: number, b = 0): { cmd: WorksCommand; level: number; ticks: number } | null {
    const [lo, hi] = kind === WorkKind.RAIL ? [Math.min(a, b), Math.max(a, b)] : [a, 0];
    const level = this.level(kind, lo, hi);
    const ours = this.ours(a) && (kind !== WorkKind.RAIL || this.ours(b));
    if (!level || !ours || this.current().some((w) => w.kind === RAZES[kind] && w.province === lo && w.other === hi)) return null;
    const cmd: WorksCommand = kind === WorkKind.RAIL ? { case: "demolishRail", value: { route: [a, b] } }
      : { case: "demolish", value: { facility: kind === WorkKind.FACTORY ? Facility.FACTORY : Facility.HUB, provinces: [a] } };
    return { cmd, level, ticks: level * this.#store.static!.economy.demolishTicks };
  }

  /** What a facility of the first level is worth, and what it takes: for the tools. */
  worth() {
    const { economy, unitTypes } = this.#store.static!;
    return {
      factory: { cost: economy.factoryCost[0] ?? 0, output: economy.factoryOutput[0] ?? 0, pace: economy.factoryPace },
      hub: { cost: economy.hubCost[0] ?? 0, storage: (economy.hubStorage[0] ?? 0) - economy.cellStorage },
      rail: { cost: economy.railCost[0] ?? 0, capacity: (economy.railCapacity[0] ?? 0) - economy.roadCapacity },
      raise: { cost: Math.min(...unitTypes.filter((u) => !u.naval).map((u) => u.raiseCost)) },
    };
  }

  /**
   * Whether the time that is left is enough to build something that takes so
   * many ticks and products, if all that comes in went to it.
   */
  inTime(ticks: number, cost: number): boolean {
    const { timeLimit, tick, books } = this.#store;
    if (!timeLimit) return true;
    const short = cost - this.#store.stockpile().stock;
    const supplied = short <= 0 ? 0 : short / books.made; // Infinity when nothing comes in
    return Math.max(ticks, supplied) <= timeLimit - tick;
  }

  /** The player's hubs where divisions can be raised now. */
  raisingHubs(): number[] {
    return this.#store.provinces.flatMap((p, id) => (p.own && p.hub > 0 && !p.inBattle ? [id] : []));
  }

  /** Works as jobs: alike railways that touch are one, the others stand alone. */
  jobs(works: Work[]): Job[] {
    const groups: Work[][] = [];
    for (const w of works) {
      const joined = w.kind !== WorkKind.RAIL ? [] : groups.filter((g) => g.some((x) =>
        x.kind === WorkKind.RAIL && x.level === w.level && x.paused === w.paused && !x.id === !w.id &&
        [x.province, x.other].some((p) => p === w.province || p === w.other)));
      const group = [...joined.flat(), w];
      const first = joined.length ? groups.indexOf(joined[0]) : groups.length;
      const rest = groups.filter((g) => !joined.includes(g));
      groups.length = 0;
      groups.push(...rest.slice(0, first), group, ...rest.slice(first));
    }
    return groups.map((g) => this.job(g));
  }

  private job(works: Work[]): Job {
    const { economy, unitTypes } = this.#store.static!;
    const job: Job = { key: `${works[0].kind}:${works[0].id}`, works, done: 0, total: 0, received: 0, pace: 0 };
    for (const w of works) {
      job.received += w.received;
      if (tearsDown(w.kind)) {
        // In ticks, and of the level that goes now: one after another goes until nothing is left.
        job.done += w.progress;
        job.total += economy.demolishTicks;
        continue;
      }
      if (w.kind === WorkKind.RAISE) {
        job.done += w.progress;
        job.total += unitTypes[w.unitType]?.raiseCost ?? 0;
        job.pace += unitTypes[w.unitType]?.raisePace ?? 0;
        continue;
      }
      const left = this.cost(w.kind, w.province, w.other, w.level);
      const from = this.level(w.kind, w.province, w.other);
      const all = this.costs(w.kind).slice(from, w.level).reduce((x, y) => x + y, 0);
      job.done += all - left;
      job.total += all;
      job.pace += w.kind === WorkKind.FACTORY ? economy.factoryPace : w.kind === WorkKind.HUB ? economy.hubPace : economy.railPace;
    }
    return job;
  }
}

/** The provinces, or edges, the server takes in one command. */
export const MAX_SITES = 400;
/** The works a side may have under way, those of its production list included. */
export const MAX_WORKS = 400;

function inParts<T>(list: T[], most: number): T[][] {
  return Array.from({ length: Math.ceil(list.length / most) }, (_, i) => list.slice(i * most, (i + 1) * most));
}

function newWork(id: number, kind: WorkKind, province: number, other: number, level: number): Work {
  return { id, kind, province, other, level, unitType: 0, army: 0, progress: 0, paused: false, received: 0, lack: Lack.UNSPECIFIED };
}

/** The edges of a route, lower province first as on the server, without repeats. */
export function edgesOf(route: readonly number[]): [number, number][] {
  const seen = new Map<string, [number, number]>();
  route.slice(1).forEach((b, i) => {
    const a = route[i];
    if (a !== b) seen.set(`${Math.min(a, b)}-${Math.max(a, b)}`, [Math.min(a, b), Math.max(a, b)]);
  });
  return [...seen.values()];
}

/** What divisions took from the stock of a province in the last tick. Those who fight in the next one draw on the one they came from. */
export const repairedFrom = (store: Store, province: number): number =>
  store.divisions.reduce((n, d) => n + (d.own && (d.enteredFrom < 0 ? d.province : d.enteredFrom) === province ? d.received : 0), 0);
