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
  const name = (sea: number) => placeName(store.static, sea);
  if (watch.out >= 0) return { text: S.lanes.out(name(watch.out)), stuck: false };
  if (spent(store, fleet)) return { text: S.lanes.spent, stuck: true };
  if (watch.resting.length === fleet.ships.length) return { text: S.lanes.resting, stuck: false };
  if (watch.outmatched.length) return { text: S.lanes.outmatched(watch.outmatched.map(name).join(", ")), stuck: true };
  return { text: S.lanes.on, stuck: false };
}

/** Whether all of it is worn out, and nothing mends it where it goes to rest. */
const spent = (store: Store, { ships, watch }: Fleet) => !!watch && watch.resting.length === ships.length && !store.havens().includes(watch.home);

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

/** Tells what keeps a fleet from its watch, once for each time it does. */
export class FleetWatch {
  private before: Map<number, { spent: boolean; outmatched: readonly number[] }> | null = null;

  /** Another match, or a connection anew: what it finds there is not news. */
  reset() {
    this.before = null;
  }

  observe(store: Store): WatchNews[] {
    const { before } = this;
    this.before = new Map(store.fleets.map((f) => [f.number, { spent: spent(store, f), outmatched: f.watch?.outmatched ?? [] }]));
    if (!before) return [];
    return store.fleets.flatMap(({ number, watch }) => {
      if (!watch) return [];
      const [was, is] = [before.get(number), this.before!.get(number)!];
      const news = is.outmatched.filter((sea) => !was?.outmatched.includes(sea))
        .map((sea) => ({ text: S.lanes.toldOutmatched(S.fleet(number), placeName(store.static, sea)), fleet: number, sea }));
      if (is.spent && !was?.spent) news.push({ text: S.lanes.toldSpent(S.fleet(number)), fleet: number, sea: watch.home });
      return news;
    });
  }
}
