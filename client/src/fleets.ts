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

/** What a fleet that keeps the sea lanes is doing, or "" for one that does not. `stuck`: it waits for the player. */
export function watchOf(store: Store, fleet: Fleet): { text: string; stuck: boolean } {
  const { watch } = fleet;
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

/** The seas that the fleet goes out to, its own among them. */
export function watched(store: Store, { watch }: Fleet): number[] {
  if (!watch) return [];
  const st = store.static!;
  const far = new Map([[watch.home, 0]]);
  for (const [at, steps] of far) {
    if (steps < watch.reach) for (const next of st.lanes[at]) if (st.isSea(next) && !far.has(next)) far.set(next, steps + 1);
  }
  return [...far.keys()];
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
