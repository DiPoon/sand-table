// Construction, new divisions and the order in which products are handed out,
// with the commands sent but not applied yet. Knows the store, not the DOM.

import {
  type Claimant as ClaimantMessage, ClaimantKind, type Command, Facility, WorkKind,
} from "./gen/sandtable/v1/sandtable_pb";
import type { Claimant, Store, Work } from "./store";

export type BuildTool = "factory" | "hub" | "rail";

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

const CLASS_OF: Record<WorkKind, ClaimantKind> = {
  [WorkKind.UNSPECIFIED]: ClaimantKind.UNSPECIFIED,
  [WorkKind.FACTORY]: ClaimantKind.FACTORIES,
  [WorkKind.HUB]: ClaimantKind.HUBS,
  [WorkKind.RAIL]: ClaimantKind.RAILS,
  [WorkKind.RAISE]: ClaimantKind.RAISING,
};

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

/** A place in the order with what stands there. */
export interface Row {
  who: Claimant;
  jobs: Job[];
}

interface Pending {
  cmd: WorksCommand;
  applyTick: number; // -1 until accepted
}

export class Works {
  private pending = new Map<number, Pending>();
  readonly #store: Store;

  constructor(store: Store) {
    this.#store = store;
  }

  restore(commands: readonly Command[], snapshotTick: number) {
    this.pending.clear();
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

  isAutomatic(): boolean {
    const order = this.order();
    return order.length === AUTOMATIC.length && order.every((c, i) => same(c, AUTOMATIC[i]));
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
  extend(kind: WorkKind.FACTORY | WorkKind.HUB, provinces: readonly number[]): { cmds: WorksCommand[]; cost: number; sites: number } {
    const goals = new Map<number, number[]>();
    let cost = 0;
    let sites = 0;
    for (const p of new Set(provinces)) {
      const goal = this.goal(kind, p) + 1;
      if (!this.ours(p) || goal > this.costs(kind).length) continue;
      goals.set(goal, [...(goals.get(goal) ?? []), p]);
      cost += this.next(kind, p, 0, goal - 1);
      sites++;
    }
    const facility = kind === WorkKind.FACTORY ? Facility.FACTORY : Facility.HUB;
    const cmds = [...goals].map(([level, provinces]): WorksCommand => ({ case: "build", value: { facility, provinces, level } }));
    return { cmds, cost, sites };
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
   * The order for a railway along a route: one level more than its narrowest
   * stretch, so that a half-built or narrow part is brought up to the rest first.
   */
  railway(route: readonly number[]): { cmd: WorksCommand; level: number; cost: number; edges: number } | null {
    const works = this.current();
    const goal = ([a, b]: readonly [number, number]) =>
      Math.max(this.level(WorkKind.RAIL, a, b), works.find((w) => w.kind === WorkKind.RAIL && w.province === a && w.other === b)?.level ?? 0);
    const edges = edgesOf(route);
    if (!edges.length) return null;
    const level = Math.min(...edges.map(goal)) + 1;
    if (level > this.costs(WorkKind.RAIL).length) return null;
    const open = edges.filter((e) => goal(e) < level);
    const cost = open.reduce((sum, [a, b]) => sum + this.next(WorkKind.RAIL, a, b, goal([a, b])), 0);
    return { cmd: { case: "buildRail", value: { route: [...route], level } }, level, cost, edges: open.length };
  }

  /** The places of the order with the works that stand at each. Railways that go together are one job. */
  rows(): Row[] {
    const order = this.order();
    const works = this.current();
    const own = new Set(order.filter((c) => c.kind === ClaimantKind.WORK).map((c) => c.id));
    const rows: Row[] = [];
    for (const who of order) {
      const here = works.filter((w) => who.kind === ClaimantKind.WORK ? w.id === who.id : CLASS_OF[w.kind] === who.kind && !own.has(w.id));
      if (who.kind === ClaimantKind.WORK) {
        if (!here.length) continue; // it is being cancelled
        // The edges of a railway that were moved together stay one line.
        const above = rows.at(-1);
        if (above?.who.kind === ClaimantKind.WORK) {
          const joined = this.jobs([...above.jobs.flatMap((j) => j.works), ...here]);
          if (joined.length === 1) {
            above.jobs = joined;
            continue;
          }
        }
      }
      rows.push({ who, jobs: this.jobs(here) });
    }
    return rows;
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
