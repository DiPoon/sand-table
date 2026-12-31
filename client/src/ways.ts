// The ways of many divisions at once. A corps may have thousands of them, most on the same roads: drawn one by one,
// over and over each other, a frame takes a second.

import { type Border, movementRoute, type Point, type Rect } from "./geometry";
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

/** So many ways are kept to look for the same one among; then they are gathered anew. */
const MANY = 4096;

/** Where a way runs on the map, whatever part of that the screen shows. */
export interface Route extends ReturnType<typeof movementRoute> {
  /** Around all of it, with the province it starts from. */
  box: Rect;
}

/**
 * The routes of the divisions, each kept until the division comes to the next province or has another way. A corps may
 * have thousands on the march, with a hundred provinces ahead of each, and they are drawn many times a second.
 *
 * They are known by the array of the way: a way that did not change is the same array from plan to plan
 * (plan-reader.ts), and nobody changes one, which is why it is readonly in the store.
 *
 * Divisions that go the same way from the same province share one route: thousands of a corps have but some hundred.
 */
export class Routes {
  private readonly known = new WeakMap<readonly number[], { from: number; route: Route }>();
  /** Those laid lately, by the province they start from. */
  private laid = new Map<number, { path: readonly number[]; route: Route }[]>();
  private count = 0; // of those

  constructor(
    private readonly sites: readonly Point[],
    private readonly segments?: ReadonlyMap<number, readonly Border[]>,
  ) {}

  /** None for a division that goes nowhere. */
  of({ province, path }: { province: number; path: readonly number[] }): Route | undefined {
    if (!path.length) return undefined;
    const known = this.known.get(path);
    if (known?.from === province) return known.route;
    let laid = this.laid.get(province);
    const same = laid?.find((l) => sameWay(l.path, path));
    if (same) {
      this.known.set(path, { from: province, route: same.route });
      return same.route;
    }
    const way = movementRoute(this.sites, province, path, this.segments);
    const { x, y } = this.sites[province];
    const box = { x0: x, y0: y, x1: x, y1: y };
    for (const point of way.points) {
      box.x0 = Math.min(box.x0, point.x);
      box.y0 = Math.min(box.y0, point.y);
      box.x1 = Math.max(box.x1, point.x);
      box.y1 = Math.max(box.y1, point.y);
    }
    const route = { ...way, box };
    this.known.set(path, { from: province, route });
    if (++this.count > MANY) {
      this.laid.clear();
      this.count = 1;
      laid = undefined;
    }
    if (laid) laid.push({ path, route });
    else this.laid.set(province, [{ path, route }]);
    return route;
  }
}

const sameWay = (a: readonly number[], b: readonly number[]): boolean => a.length === b.length && a.every((p, i) => p === b[i]);

/**
 * Whether any of a route comes within `pad` of the screen, from where its division is drawn. `beyond` keeps for the
 * same screen whether it does after the first point: that is the same for all that share the route.
 */
export function shows(from: Point, route: Route, toScreen: (p: Point) => Point, width: number, height: number, pad: number, beyond = new Map<Route, boolean>()): boolean {
  if (from.x >= -pad && from.y >= -pad && from.x <= width + pad && from.y <= height + pad) return true;
  // Most ways of a corps are far off when the map is seen from near: all of it beyond one side.
  const { x0, y0, x1, y1 } = route.box;
  const [a, z] = [toScreen({ x: x0, y: y0 }), toScreen({ x: x1, y: y1 })];
  if ((from.x < -pad && z.x < -pad) || (from.y < -pad && z.y < -pad)) return false;
  if ((from.x > width + pad && a.x > width + pad) || (from.y > height + pad && a.y > height + pad)) return false;
  if (!route.points.length) return false;
  let at = toScreen(route.points[0]);
  if (crosses(from, at, width, height, pad)) return true;
  let on = beyond.get(route);
  if (on === undefined) {
    on = route.points.slice(1).some((point) => {
      const to = toScreen(point);
      const crossed = crosses(at, to, width, height, pad);
      at = to;
      return crossed;
    });
    beyond.set(route, on);
  }
  return on;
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
