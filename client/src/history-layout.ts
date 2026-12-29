// Where the names and the numbers of a day go on the map (history-draw.ts), at one zoom. In pixels from the
// corner of the map, so that they stay as they are while it is dragged. No DOM.

import type { Point } from "./geometry";

export interface Box {
  x: number; // the middle
  y: number;
  w: number;
  h: number;
}

/** What is on the map already, in squares, so that a new name is held against its neighbours only. */
export class Taken {
  private readonly squares = new Map<number, Box[]>();

  constructor(private readonly size = 64) {}

  private *over({ x, y, w, h }: Box): Generator<number> {
    const { size } = this;
    for (let r = Math.floor((y - h / 2) / size); r <= Math.floor((y + h / 2) / size); r++) {
      for (let c = Math.floor((x - w / 2) / size); c <= Math.floor((x + w / 2) / size); c++) yield r * 100_003 + c;
    }
  }

  add(box: Box) {
    for (const key of this.over(box)) {
      const list = this.squares.get(key);
      if (list) list.push(box);
      else this.squares.set(key, [box]);
    }
  }

  /** How many of those there share any of this box. One in two squares counts twice: it is a measure, not a count. */
  under(box: Box): number {
    let n = 0;
    for (const key of this.over(box)) {
      for (const o of this.squares.get(key) ?? []) {
        if (Math.abs(o.x - box.x) < (o.w + box.w) / 2 && Math.abs(o.y - box.y) < (o.h + box.h) / 2) n++;
      }
    }
    return n;
  }
}

/** Points along a line no further apart than `step`, for keeping names off it. */
export function* along(points: readonly Point[], step: number): Generator<Point> {
  for (let i = 0; i + 1 < points.length; i++) {
    const [a, b] = [points[i], points[i + 1]];
    const n = Math.max(1, Math.ceil(Math.hypot(b.x - a.x, b.y - a.y) / step));
    for (let k = 0; k < n; k++) yield { x: a.x + ((b.x - a.x) * k) / n, y: a.y + ((b.y - a.y) * k) / n };
  }
  if (points.length) yield points[points.length - 1];
}

/** How many pixels further away a name rather goes than over a piece of a line, than ahead of its unit, and than onto the land of the other side. */
const COST = { line: 40, ahead: 90, foreign: 90 };

/**
 * A place for a name near `at`: never over another name, and rather a little further away than over the
 * front or on the wrong side of it. `back` is the way from the front to its own side, -1 for west and 1 for
 * east. `foreign` is the land of the other side, where a name goes only if its own has no room near. Null where
 * everything within `reach` is taken.
 */
export function placeName(at: Point, w: number, h: number, back: -1 | 1, names: Taken, lines: Taken, reach: number, foreign = new Taken()): Box | null {
  let best: Box | null = null;
  let least = Infinity;
  const rows = Math.ceil(reach / (h * 0.6));
  for (let r = -rows; r <= rows; r++) {
    for (let dx = -reach; dx <= reach; dx += 12) {
      const box = { x: at.x + back * (w / 2 + 8) + dx, y: at.y + r * h * 0.6, w, h };
      const off = Math.abs(dx) + Math.abs(box.y - at.y) * 1.3 + (dx * back < 0 ? COST.ahead : 0);
      if (off >= least || names.under(box)) continue;
      const cost = off + COST.line * Math.min(8, lines.under(box)) + (foreign.under({ x: box.x, y: box.y, w: 1, h: 1 }) ? COST.foreign : 0);
      if (cost < least) [best, least] = [box, cost];
    }
  }
  if (best) names.add(best);
  return best;
}

/** A place for a number right beside its marker, on the first side that is free, or null. */
export function placeNumber(at: Point, marker: number, w: number, h: number, back: -1 | 1, names: Taken, markers: Taken): Box | null {
  const [side, up] = [(marker + w) / 2 + 1, (marker + h) / 2 + 1.5];
  for (const [dx, dy] of [[back * side, 0], [-back * side, 0], [0, -up], [0, up]]) {
    const box = { x: at.x + dx, y: at.y + dy, w, h };
    if (names.under(box) || markers.under(box)) continue;
    names.add(box);
    return box;
  }
  return null;
}

/** Whether a point is inside a closed line. */
export function inside({ x, y }: Point, ring: readonly Point[]): boolean {
  let is = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [a, b] = [ring[i], ring[j]];
    if (a.y > y !== b.y > y && x < ((b.x - a.x) * (y - a.y)) / (b.y - a.y) + a.x) is = !is;
  }
  return is;
}
