// The ways of many divisions at once. A corps may have thousands of them, most on the same roads: drawn one by one,
// over and over each other, a frame takes a second.

import type { Point } from "./geometry";
import { edgeKey } from "./store";

/** Up to this many divisions each have their way drawn in full: a broad line, its end, and the post beyond. */
export const IN_FULL = 40;
/** Once there were more, they are a crowd until so few are left: the look does not change to and fro. */
const FEW = 30;

export const isCrowd = (was: boolean, count: number): boolean => count > (was ? FEW : IN_FULL);

/** Whether a line comes within `pad` of a screen of this size. One from beyond a side to beyond the next may pass its corner. */
export function crosses(a: Point, z: Point, width: number, height: number, pad: number): boolean {
  // The part of the line, from 0 at `a` to 1 at `z`, that lies between both pairs of sides.
  let [from, to] = [0, 1];
  for (const [start, step, size] of [[a.x, z.x - a.x, width], [a.y, z.y - a.y, height]]) {
    const [near, far] = [-pad - start, size + pad - start];
    if (step === 0) {
      if (near > 0 || far < 0) return false;
      continue;
    }
    from = Math.max(from, Math.min(near / step, far / step));
    to = Math.min(to, Math.max(near / step, far / step));
  }
  return from <= to;
}

export interface Roads {
  /** The steps from a province to the next one that any of them takes, each once, whichever way they go. */
  steps: [from: number, to: number][];
  /** The last steps of their ways, each once: where they end, and from which side they come. */
  arrivals: [from: number, to: number][];
}

/** What the ways of these divisions have in common. It is no longer than the map has borders. */
export function roads(divisions: Iterable<{ province: number; path: readonly number[] }>, provinces: number): Roads {
  const steps = new Map<number, [number, number]>();
  const arrivals = new Map<number, [number, number]>();
  for (const { province, path } of divisions) {
    let from = province;
    let before = from;
    for (const to of path) {
      const key = edgeKey(from, to, provinces);
      if (!steps.has(key)) steps.set(key, [from, to]);
      [before, from] = [from, to];
    }
    if (path.length) arrivals.set(before * provinces + from, [before, from]);
  }
  return { steps: [...steps.values()], arrivals: [...arrivals.values()] };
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
