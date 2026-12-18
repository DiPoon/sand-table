// Construction, new divisions and the order in which products are handed out,
// with the commands sent but not applied yet. Knows the store, not the DOM.

import {
  type Claimant as ClaimantMessage, ClaimantKind, type Command, Facility, WorkKind,
} from "./gen/sandtable/v1/sandtable_pb";
import { ProductionKind } from "./gen/sandtable/v1/staff_pb";
import { type Claimant, LINES, type ProductionList, type Store, switchable, type Work } from "./store";

export type BuildTool = "factory" | "hub" | "rail" | "raise";

export type WorksCommand =
  | { case: "build"; value: { facility: Facility; provinces: number[]; level: number } }
  | { case: "buildRail"; value: { route: number[]; level: number } }
  | { case: "raise"; value: { province: number; unitType: number; armyId: number; count: number } }
  | { case: "pauseWorks"; value: { workIds: number[]; paused: boolean } }
  | { case: "cancelWorks"; value: { workIds: number[] } }
  | { case: "prioritize"; value: { who: Claimant; before?: Claimant } }
  | { case: "resetPriority"; value: { who?: Claimant } };

/** The order of the classes when the player has not touched it, as on the server. */
export const AUTOMATIC: readonly Claimant[] = [
  ClaimantKind.FIGHTING, ClaimantKind.RESTING, ClaimantKind.RAISING,
  ClaimantKind.HUBS, ClaimantKind.RAILS, ClaimantKind.FACTORIES,
].map((kind) => ({ kind, id: 0 }));

export const same = (a: Claimant, b: Claimant) => a.kind === b.kind && a.id === b.id;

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
  /** Products spent, and needed in all, from the present level to the goal. */
  done: number;
  total: number;
  /** Received in the last tick, and the most it could have. */
  received: number;
  pace: number;
}

/**
 * A line of the production list with the works that stand there, or above them all what the player
 * put first: the recovery of a division or an army, or a work.
 */
export interface Row {
  /** A line of the list, or what the player put first. */
  line?: ProductionKind;
  who?: Claimant;
  jobs: Job[];
  /** Products that went here in the last tick. */
  received: number;
  /** Whether anything here could take products. */
  wanting: boolean;
  /** Below a line without end: nothing is left for it. */
  unreached?: boolean;
}

interface Pending {
  cmd: WorksCommand;
  applyTick: number; // -1 until accepted
}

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
    const claimant = (c: ClaimantMessage | undefined) => c && { kind: c.kind, id: c.id };
    for (const { cmd } of commands) {
      let known: WorksCommand;
      switch (cmd.case) {
        case "build":
        case "buildRail":
        case "raise":
        case "pauseWorks":
        case "cancelWorks":
          known = cmd;
          break;
        case "prioritize":
          if (!cmd.value.who) continue;
          known = { case: cmd.case, value: { who: claimant(cmd.value.who)!, before: claimant(cmd.value.before) } };
          break;
        case "resetPriority":
          known = { case: cmd.case, value: { who: claimant(cmd.value.who) } };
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

  /** The order of the lines as at first, and nothing put before them. */
  isStandard(): boolean {
    return !this.pinned().length && this.list().lines.every(({ kind }, i) => kind === LINES[i]);
  }

  /** Whether the list ordered this work. */
  byList(work: Work): boolean {
    return this.#store.production.works.has(work.id);
  }

  /** What the player put before the lines, from the top. */
  pinned(): Claimant[] {
    const { works } = this.#store.production;
    const order = this.order();
    // A work after the classes got its place from a list this browser knows nothing of.
    const classes = order.findIndex((c) => c.kind <= ClaimantKind.FACTORIES);
    return order.filter((c, i) => c.kind > ClaimantKind.FACTORIES && (c.kind !== ClaimantKind.WORK || (i < classes && !works.has(c.id))));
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
    if (kind === WorkKind.FACTORY) return p?.factory ?? 0;
    if (kind === WorkKind.HUB) return p?.hub ?? 0;
    return this.#store.rail(a, b)?.level ?? 0;
  }

  /** The works once the commands sent are applied. New ones have no number yet: their ID is negative. */
  current(): Work[] {
    let works = this.#store.works.map((w) => ({ ...w }));
    let id = -1;
    const build = (kind: WorkKind, a: number, b: number, level: number) => {
      if (this.level(kind, a, b) >= level) return;
      const known = works.find((w) => w.kind === kind && w.province === a && w.other === b);
      if (known) known.level = level;
      else works.push(newWork(id--, kind, a, b, level));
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
    return works;
  }

  /** The places in the order once the commands sent are applied. */
  order(): Claimant[] {
    let order = this.#store.order.length ? [...this.#store.order] : [...AUTOMATIC];
    for (const { cmd } of this.pending.values()) {
      if (cmd.case === "prioritize") {
        const { who, before } = cmd.value;
        const rest = order.filter((c) => !same(c, who));
        const at = before ? rest.findIndex((c) => same(c, before)) : rest.length;
        if (at >= 0) order = [...rest.slice(0, at), who, ...rest.slice(at)];
      } else if (cmd.case === "resetPriority") {
        const { who } = cmd.value;
        order = who ? order.filter((c) => !same(c, who)) : [...AUTOMATIC];
      }
    }
    return order;
  }

  /** The commands that put these before everything else, in this order. */
  first(who: readonly Claimant[]): WorksCommand[] {
    const before = this.order().find((c) => !who.some((w) => same(w, c)));
    return who.map((who) => ({ case: "prioritize", value: { who, before } }));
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

  /** What one more level of a facility in these provinces takes: a command for each goal, and the cost. */
  extend(kind: WorkKind.FACTORY | WorkKind.HUB, provinces: readonly number[]): { cmds: WorksCommand[]; cost: number; sites: number; gain: number; ticks: number } {
    const goals = new Map<number, number[]>();
    let cost = 0;
    let sites = 0;
    let gain = 0; // in what arrives at the hubs each tick
    let ticks = 0; // at the fastest, the levels ordered before included
    const { factoryPace, hubPace } = this.#store.static!.economy;
    const pace = kind === WorkKind.FACTORY ? factoryPace : hubPace;
    const output = (level: number) => this.#store.static!.economy.factoryOutput[level - 1] ?? 0;
    for (const p of new Set(provinces)) {
      const goal = this.goal(kind, p) + 1;
      if (!this.ours(p) || goal > this.costs(kind).length) continue;
      goals.set(goal, [...(goals.get(goal) ?? []), p]);
      cost += this.next(kind, p, 0, goal - 1);
      sites++;
      ticks = Math.max(ticks, Math.ceil(this.cost(kind, p, 0, goal) / pace));
      if (kind === WorkKind.FACTORY) gain += ((output(goal) - output(goal - 1)) * (this.#store.provinces[p].own?.gathering ?? 0)) / 1000;
    }
    const facility = kind === WorkKind.FACTORY ? Facility.FACTORY : Facility.HUB;
    const cmds = [...goals].map(([level, provinces]): WorksCommand => ({ case: "build", value: { facility, provinces, level } }));
    return { cmds, cost, sites, gain, ticks };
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
   * the order sets the goal, and would lower one that is higher already.
   */
  railway(route: readonly number[]): { cmds: WorksCommand[]; level: number; cost: number; edges: number } | null {
    const works = this.current();
    const goal = ([a, b]: readonly [number, number]) =>
      Math.max(this.level(WorkKind.RAIL, a, b), works.find((w) => w.kind === WorkKind.RAIL && w.province === a && w.other === b)?.level ?? 0);
    const edges = edgesOf(route);
    if (!edges.length) return null;
    const level = Math.min(...edges.map(goal)) + 1;
    if (level > this.costs(WorkKind.RAIL).length) return null;
    const open = edges.filter((e) => goal(e) < level);
    const cost = open.reduce((sum, [a, b]) => sum + this.next(WorkKind.RAIL, a, b, goal([a, b])), 0);
    const pieces: number[][] = [];
    route.slice(1).forEach((b, i) => {
      const a = route[i];
      if (goal([Math.min(a, b), Math.max(a, b)]) >= level) return;
      if (pieces.at(-1)?.at(-1) === a) pieces.at(-1)!.push(b);
      else pieces.push([a, b]);
    });
    const cmds = pieces.map((route): WorksCommand => ({ case: "buildRail", value: { route, level } }));
    return { cmds, level, cost, edges: open.length };
  }

  /** What the player put first, and then the lines of the list, with the works that stand at each. */
  rows(): Row[] {
    const works = this.current();
    const { works: auto, standings } = this.#store.production;
    const own = new Set<number>();
    const rows: Row[] = [];
    for (const who of this.pinned()) {
      const here = who.kind === ClaimantKind.WORK ? works.filter((w) => w.id === who.id) : [];
      if (who.kind === ClaimantKind.WORK) {
        if (!here.length) continue; // it is being cancelled
        own.add(who.id);
        // The edges of a railway that were moved together stay one line.
        const above = rows.at(-1);
        if (above?.who?.kind === ClaimantKind.WORK) {
          const joined = this.jobs([...above.jobs.flatMap((j) => j.works), ...here]);
          if (joined.length === 1) {
            above.jobs = joined;
            continue;
          }
        }
      }
      rows.push({ who, jobs: this.jobs(here), received: 0, wanting: false });
    }
    for (const { kind } of this.list().lines) {
      const here = works.filter((w) => !own.has(w.id) && (auto.get(w.id) ?? ProductionKind.MANUAL) === kind);
      rows.push({ line: kind, jobs: this.jobs(here), received: 0, wanting: false, unreached: standings.find((s) => s.kind === kind)?.unreached });
    }
    this.share(rows);
    return rows;
  }

  /** Adds up what went to each row: to its jobs, or to the divisions supplied in its place. */
  private share(rows: Row[]) {
    const { divisions, provinces, static: st } = this.#store;
    const pinned = (kind: ClaimantKind, id: number) => rows.find((r) => r.who?.kind === kind && r.who.id === id);
    const line = (kind: ProductionKind) => rows.find((r) => r.line === kind);
    for (const d of divisions) {
      if (!d.own) continue;
      const fighting = provinces[d.province]?.inBattle && !d.retreating;
      const row = pinned(ClaimantKind.DIVISION, d.id) ?? (d.army ? pinned(ClaimantKind.ARMY, d.army) : undefined) ??
        line(fighting ? ProductionKind.FIGHTING : ProductionKind.RESTING);
      if (!row) continue;
      row.received += d.received;
      row.wanting ||= d.received > 0 || d.strength < (st?.unitTypes[d.type]?.maxStrength ?? 0);
    }
    for (const row of rows) {
      for (const job of row.jobs) {
        row.received += job.received;
        row.wanting ||= job.works.some((w) => !w.paused);
      }
    }
  }

  /** What a facility of the first level is worth, and what it takes: for the tools. */
  worth() {
    const { economy, unitTypes } = this.#store.static!;
    return {
      factory: { cost: economy.factoryCost[0] ?? 0, output: economy.factoryOutput[0] ?? 0, pace: economy.factoryPace },
      hub: { cost: economy.hubCost[0] ?? 0, storage: economy.hubStorage[0] ?? 0, throughput: economy.hubThroughput[0] ?? 0 },
      rail: { cost: economy.railCost[0] ?? 0, capacity: economy.railCapacity[0] ?? 0 },
      raise: { cost: Math.min(...unitTypes.map((u) => u.raiseCost)) },
    };
  }

  /**
   * Whether the time that is left is enough to build something that takes so
   * many ticks and products, if all that comes in went to it.
   */
  inTime(ticks: number, cost: number): boolean {
    const { static: st, tick, books } = this.#store;
    if (!st?.timeLimit) return true;
    const short = cost - this.#store.stockpile().stock;
    const supplied = short <= 0 ? 0 : short / books.gathered; // Infinity when nothing comes in
    return Math.max(ticks, supplied) <= st.timeLimit - tick;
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

function newWork(id: number, kind: WorkKind, province: number, other: number, level: number): Work {
  return { id, kind, province, other, level, unitType: 0, army: 0, progress: 0, paused: false, received: 0, shortage: 0 };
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
