// The ways of many divisions at once. A corps may have thousands of them, most on the same roads: drawn one by one,
// over and over each other, a frame takes a second.

import { edgeKey } from "./store";

/** Up to this many divisions each have their way drawn in full: a broad line, its end, and the post beyond. */
export const IN_FULL = 40;
/** Once there were more, they are a crowd until so few are left: the look does not change to and fro. */
const FEW = 30;

export const isCrowd = (was: boolean, count: number): boolean => count > (was ? FEW : IN_FULL);

export interface Roads {
  /** The steps from a province to the next one that any of them takes, each once, whichever way they go. */
  steps: [from: number, to: number][];
  /** Where any of them ends, each once. */
  ends: number[];
}

/** What the ways of these divisions have in common. It is no longer than the map has borders. */
export function roads(divisions: Iterable<{ province: number; path: readonly number[] }>, provinces: number): Roads {
  const steps = new Map<number, [number, number]>();
  const ends = new Set<number>();
  for (const { province, path } of divisions) {
    let from = province;
    for (const to of path) {
      const key = edgeKey(from, to, provinces);
      if (!steps.has(key)) steps.set(key, [from, to]);
      from = to;
    }
    if (path.length) ends.add(from);
  }
  return { steps: [...steps.values()], ends: [...ends] };
}

/** The divisions of a crowd by their corps, in the order of the corps, whatever order the divisions come in. */
export function byCorps<T>(all: Iterable<T>, corps: (one: T) => number): [corps: number, some: T[]][] {
  const by = new Map<number, T[]>();
  for (const one of all) {
    const some = by.get(corps(one));
    if (some) some.push(one);
    else by.set(corps(one), [one]);
  }
  return [...by].sort(([a], [b]) => (a < b ? -1 : 1));
}
