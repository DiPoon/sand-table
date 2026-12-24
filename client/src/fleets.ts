// Fleets: warships that the player orders together. Only the staff knows of them (docs/operations.md
// section 5.8). Where a list of corps is asked for, a fleet stands among them by a number of its own.

import type { Division, Store } from "./store";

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
