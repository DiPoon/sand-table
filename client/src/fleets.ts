// Fleets: warships that the player orders together. Only the staff knows of them (docs/operations.md
// section 5.8). Where a list of corps is asked for, a fleet stands among them by a number of its own.

import { placeName } from "./names";
import type { Division, Fleet, Store } from "./store";
import { S } from "./strings";

/** As many as there are number keys. The staff has the same limit. */
export const MAX_FLEETS = 9;

/** Stands for the warships in no fleet where a list of corps is asked for. Fleet n is n above it. */
export const FLEET = Number.MIN_SAFE_INTEGER;

/** Whether this stands for a fleet, or for the warships in none, rather than for a corps. */
export const isFleet = (group: number) => group <= FLEET + MAX_FLEETS;

/** The number of the fleet that this stands for, 0 for the warships in none. */
export const fleetNumber = (group: number) => group - FLEET;

/** What stands for the fleet a warship is in. */
export function fleetOf(store: Store, ship: Division): number {
  return FLEET + (store.fleets.find((f) => f.ships.includes(ship.id))?.number ?? 0);
}

/** The numbers without a fleet, the lowest first. */
export function vacantFleets(store: Store): number[] {
  const numbers = Array.from({ length: MAX_FLEETS }, (_, i) => i + 1);
  return numbers.filter((n) => !store.fleets.some((f) => f.number === n));
}

/** Of these units, the fleets that are all among them, and the units that are in none of those. */
export function wholeFleets(store: Store, ids: Iterable<number>): { fleets: number[]; others: number[] } {
  const left = new Set(ids);
  const whole = store.fleets.filter((f) => f.ships.every((id) => left.has(id)));
  for (const id of whole.flatMap((f) => f.ships)) left.delete(id);
  return { fleets: whole.map((f) => f.number), others: [...left] };
}

/** Where it goes after an enemy, or -1. */
const chasing = (store: Store, { ships }: Fleet) => store.chases.find((c) => c.ships.some((id) => ships.includes(id)))?.at ?? -1;

/** Enemies at sea in a province, that warships can go after. Those that retreat are beaten already. */
export const preyAt = (store: Store, sea: number): number[] =>
  store.static!.isSea(sea) ? store.divisionsIn(sea).filter((d) => !d.own && !d.retreating).map((d) => d.id) : [];

/** What a fleet that crosses the sea with divisions, chases an enemy or keeps the sea lanes is doing, or "" for one that does none of it. `stuck`: it waits for the player. */
export function watchOf(store: Store, fleet: Fleet): { text: string; stuck: boolean } {
  const { watch } = fleet;
  const after = chasing(store, fleet);
  const convoy = store.escorts.find((e) => e.ships.some((id) => fleet.ships.includes(id)));
  if (convoy) {
    const n = convoy.troops.length;
    return { text: convoy.sailing ? S.lanes.escorting(n, placeName(store.static, convoy.to)) : S.lanes.gathering(n, placeName(store.static, convoy.gather)), stuck: false };
  }
  if (after >= 0) return { text: S.lanes.chasing(placeName(store.static, after)), stuck: false };
  if (!watch) return { text: "", stuck: false };
  if (watch.out >= 0) return { text: S.lanes.out(placeName(store.static, watch.out)), stuck: false };
  if (watch.barred) return { text: S.lanes.shutOut, stuck: true };
  if (spent(store, fleet)) return { text: S.lanes.spent, stuck: true };
  if (allRest(fleet) && fleet.ships.some((id) => store.division(id)?.province !== watch.home)) return { text: S.lanes.returning, stuck: false };
  if (allRest(fleet)) return { text: S.lanes.resting, stuck: false };
  if (watch.outmatched.length) {
    const names = [...new Set(watch.outmatched.map((sea) => placeName(store.static, sea)))]; // the open sea has but one
    return { text: S.lanes.outmatched(names[0], names.length - 1), stuck: true };
  }
  return { text: S.lanes.on, stuck: false };
}

/** How much organization these warships have of all they can have, in percent, and how many are too worn to strike what passes. */
export function organization(store: Store, ships: readonly Division[]): { org: number; weary: number } {
  const most = ships.reduce((n, d) => n + (store.static!.unitTypes[d.type]?.maxOrg ?? 0), 0);
  const org = most ? Math.floor((100 * ships.reduce((n, d) => n + d.org, 0)) / most) : 0;
  return { org, weary: ships.filter((d) => store.isWeary(d)).length };
}

const allRest = ({ ships, watch }: Fleet) => !!watch && ships.every((id) => watch.resting.includes(id));

/**
 * Whether all of it is worn out and its home is by no port, so that it will not come back on its own. A fight or an enemy
 * warship at the port holds up the mending only while it lasts.
 */
const spent = (store: Store, fleet: Fleet) => allRest(fleet) && !store.static!.lanes[fleet.watch!.home].some((p) => store.isPort(p));

/** How far a fleet goes out that is told to keep the lanes. The staff says so of one that does (crates/staff/src/watch.rs, `WATCH_REACH`). */
const REACH = 12;

/** The seas that the fleet goes out to, its own among them. */
export function watched(store: Store, { watch }: Fleet): number[] {
  return watch ? around(store, watch.home, watch.reach) : [];
}

/** The seas that it would go out to if it were told to keep the lanes now: from where its first warship lies, or is bound for. */
export function wouldWatch(store: Store, { ships }: Fleet): number[] {
  const lead = store.division(ships[0]);
  return lead ? around(store, lead.waypoints.at(-1) ?? lead.path.at(-1) ?? lead.province, REACH) : [];
}

function around(store: Store, home: number, reach: number): number[] {
  const st = store.static!;
  const far = new Map([[home, 0]]);
  for (const [at, steps] of far) {
    if (steps < reach) for (const next of st.lanes[at]) if (st.isSea(next) && !far.has(next)) far.set(next, steps + 1);
  }
  return [...far.keys()];
}

/**
 * How much of a lane that supplies of the player's go over now is among these seas: of the lanes to each port the longest, and of
 * those the one with the most of it there. `others`: to how many more ports some of the way is. Null if no supplies are at sea.
 */
export function laneWithin(store: Store, seas: ReadonlySet<number>): { port: number; all: number; within: number; others: number } | null {
  const st = store.static!;
  const lanes = new Map<number, { port: number; all: number; within: number }>();
  for (const { path } of store.sends) {
    const at = path.filter((p) => st.isSea(p));
    if (!at.length) continue;
    const port = store.landing(path);
    if (at.length > (lanes.get(port)?.all ?? 0)) lanes.set(port, { port, all: at.length, within: at.filter((p) => seas.has(p)).length });
  }
  const [best] = [...lanes.values()].sort((a, b) => b.within - a.within || b.all - a.all || a.port - b.port);
  return best ? { ...best, others: [...lanes.values()].filter((l) => l.within && l !== best).length } : null;
}

/** Ticks that a sortie is remembered for: as long as what was lost at sea. */
const DAY = 24;

/** Remembers which sorties of the fleets that keep the lanes met no enemy. It knows of those alone that it saw begin. */
export class Sorties {
  private readonly out = new Map<number, { met: boolean }>();
  private readonly vain = new Map<number, number[]>();

  /** Another match, or a connection anew. */
  reset() {
    this.out.clear();
    this.vain.clear();
  }

  observe(store: Store) {
    if (!store.hasPlan) return;
    const enemies = new Set(store.divisions.filter((d) => d.faction !== store.factionId).map((d) => d.province));
    for (const number of [...this.out.keys(), ...this.vain.keys()]) {
      if (store.fleets.some((f) => f.number === number && f.watch)) continue;
      this.out.delete(number);
      this.vain.delete(number);
    }
    for (const { number, ships, watch } of store.fleets) {
      if (!watch) continue;
      const sortie = this.out.get(number);
      if (watch.out >= 0) {
        const met = ships.some((id) => enemies.has(store.division(id)?.province ?? -1));
        this.out.set(number, { met: met || !!sortie?.met });
      } else if (sortie) {
        this.out.delete(number);
        if (!sortie.met) this.vain.set(number, [...(this.vain.get(number) ?? []), store.tick]);
      }
    }
  }

  /** How many times in the last day the fleet came back without having met an enemy. */
  inVain(store: Store, fleet: number): number {
    return (this.vain.get(fleet) ?? []).filter((tick) => store.tick - tick < DAY).length;
  }
}

/** What the watch of a fleet came to in the last day, in lines of text. */
export function watchFacts(store: Store, fleet: Fleet, sorties: Sorties): string[] {
  if (!fleet.watch) return [];
  const near = new Set(watched(store, fleet));
  const lost = { near: 0, beyond: 0 };
  for (const sea of store.lostSeas()) lost[near.has(sea) ? "near" : "beyond"] += store.lostAt(sea);
  const vain = sorties.inVain(store, fleet.number);
  return [S.lanes.lost(lost.near, lost.beyond), ...(vain ? [S.lanes.vain(vain)] : [])];
}

/** Something the player has to see to: a fleet that waits, and the sea it is about. */
export interface WatchNews {
  text: string;
  fleet: number;
  sea: number;
}

/** Ticks for which nothing of the kind is told of the same fleet again: a match in strength tips back and forth, enemies move. */
const TOLD = 24;

/** Tells what keeps a fleet from its watch, once for each time it does. */
export class FleetWatch {
  private before: Set<string> | null = null;
  private readonly told = new Map<string, number>();

  /** Another match, or a connection anew: what it finds there is not news. */
  reset() {
    this.before = null;
    this.told.clear();
  }

  observe(store: Store): WatchNews[] {
    if (!store.hasPlan) return [];
    const now = new Map<string, WatchNews & { kind: string }>();
    for (const fleet of store.fleets) {
      const { number, watch } = fleet;
      if (!watch) continue;
      const name = S.fleet(number);
      for (const sea of watch.outmatched) {
        now.set(`${number} ${sea}`, { text: S.lanes.toldOutmatched(name, placeName(store.static, sea)), fleet: number, sea, kind: "out" });
      }
      if (watch.barred) now.set(`${number} home`, { text: S.lanes.toldShutOut(name), fleet: number, sea: watch.home, kind: "home" });
      if (spent(store, fleet)) now.set(`${number} spent`, { text: S.lanes.toldSpent(name), fleet: number, sea: watch.home, kind: "spent" });
    }
    const { before, told } = this;
    this.before = new Set(now.keys());
    if (!before) return [];
    return [...now].flatMap(([key, { kind, ...news }]) => {
      if (before.has(key)) return [];
      const last = told.get(`${news.fleet} ${kind}`);
      if (last !== undefined && store.tick < last + TOLD) {
        this.before!.delete(key); // to be told later, if it lasts
        return [];
      }
      told.set(`${news.fleet} ${kind}`, store.tick);
      return [news];
    });
  }
}
