// Divisions seen from far: those of one faction that stand close together are one marker with their
// number, so that a border does not disappear under its counters. Pure arithmetic, no DOM.

import { overlap, type Point } from "./geometry";

export interface Box {
  x: number; // the middle
  y: number;
  w: number;
  h: number;
}

export interface Member {
  id: number;
  faction: number;
  province: number;
}

/** Divisions of one faction that are drawn as one. */
export interface Stack<M extends Member = Member> {
  /** The same from one view to the next, while the zoom stays within a step. */
  key: string;
  faction: number;
  members: M[];
  /** Of a kind that is not drawn together with the others. */
  apart: boolean;
  /** The middle of where they stand, on the map. */
  at: Point;
}

/**
 * Which place each province belongs to. The places lie in staggered rows over the map and depend on
 * the zoom alone, in steps: while the map is dragged, or divisions walk within one, nothing regroups.
 */
export class Places {
  private step = NaN;
  private place: Int32Array = new Int32Array(0);

  constructor(private readonly sites: readonly Point[]) {}

  /** With the places at least `apart` from each other on the map, and at most 1.4 times as far. */
  at(apart: number): Int32Array {
    const step = Math.ceil(Math.log2(apart) * 2) / 2;
    if (step === this.step) return this.place;
    this.step = step;
    const across = 2 ** step;
    const down = across * 0.866;
    this.place = Int32Array.from(this.sites, ({ x, y }) => {
      let best = 0;
      let least = Infinity;
      const row = Math.floor(y / down);
      for (const r of [row, row + 1]) {
        const shift = (r & 1) * across / 2;
        const col = Math.round((x - shift) / across);
        const d = Math.hypot(x - shift - col * across, y - r * down);
        if (d < least) [least, best] = [d, (r + 512) * 4096 + col + 2048];
      }
      return best;
    });
    return this.place;
  }
}

/** Gathers divisions by place and faction, in an order that does not depend on theirs. Those that are `apart` keep to themselves. */
export function stacks<M extends Member>(
  divisions: readonly M[], place: Int32Array, sites: readonly Point[], apart: (d: M) => boolean = () => false,
): Stack<M>[] {
  const by = new Map<string, Stack<M>>();
  for (const d of divisions) {
    const own = apart(d);
    const key = `${place[d.province]} ${d.faction}${own ? " apart" : ""}`;
    let s = by.get(key);
    if (!s) by.set(key, (s = { key, faction: d.faction, members: [], apart: own, at: { x: 0, y: 0 } }));
    s.members.push(d);
    s.at.x += sites[d.province].x;
    s.at.y += sites[d.province].y;
  }
  const out = [...by].sort(([a], [b]) => (a < b ? -1 : 1)).map(([, s]) => s);
  for (const s of out) s.at = { x: s.at.x / s.members.length, y: s.at.y / s.members.length };
  return out;
}

/**
 * The size of a marker, in pixels: larger for more divisions, so that the weight of a front shows at
 * a glance. `font` is the size of its number.
 */
export function stackSize(count: number, textWidth: number, font: number): { w: number; h: number } {
  const h = Math.round(font * (1.33 + Math.min(0.83, 0.13 * Math.sqrt(count - 1))));
  return { w: Math.round(Math.max(h * 1.25, textWidth + font * 0.8)), h };
}

/**
 * Moves boxes off each other and off the `fixed` ones, each way out the shortest, a few times over:
 * where there is no room for all, some still touch. None goes further than `most` from where it was.
 * One caught between others looks around itself for the nearest place that is free. `slid` says how far each was moved in the last frame: it stays there, so that
 * markers do not hop about with every tick, until it has room where it belongs.
 */
export function separate(boxes: Box[], fixed: readonly Box[], most: number, slid: readonly (Point | undefined)[] = [], gap = 2) {
  const home = boxes.map(({ x, y }) => ({ x, y }));
  boxes.forEach((box, i) => {
    box.x += slid[i]?.x ?? 0;
    box.y += slid[i]?.y ?? 0;
  });
  boxes.forEach((box, i) => {
    if (!slid[i]) return;
    const back = { ...box, ...home[i], w: box.w + 2 * gap, h: box.h + 2 * gap };
    if (![...fixed, ...boxes].some((b) => b !== box && overlap(back, b))) [box.x, box.y] = [home[i].x, home[i].y];
  });
  const push = (a: Box, b: Box, share: number) => {
    const ox = (a.w + b.w) / 2 + gap - Math.abs(a.x - b.x);
    const oy = (a.h + b.h) / 2 + gap - Math.abs(a.y - b.y);
    if (ox <= 0 || oy <= 0) return false;
    if (ox < oy) {
      const d = a.x < b.x ? -ox : ox;
      a.x += d * share;
      b.x -= d * (1 - share);
    } else {
      const d = a.y < b.y ? -oy : oy;
      a.y += d * share;
      b.y -= d * (1 - share);
    }
    return true;
  };
  for (let round = 0; round < 12; round++) {
    let moved = false;
    for (let i = 0; i < boxes.length; i++) for (let k = i + 1; k < boxes.length; k++) moved = push(boxes[i], boxes[k], 0.5) || moved;
    boxes.forEach((box, i) => {
      for (const f of fixed) if (push(box, { ...f }, 1)) moved = true;
      box.x = Math.max(home[i].x - most, Math.min(home[i].x + most, box.x));
      box.y = Math.max(home[i].y - most, Math.min(home[i].y + most, box.y));
    });
    if (!moved) return;
  }
  // What is still in the way of something looks around where it belongs: for a place that is free of
  // everything, or at least of the fixed ones.
  const clear = (b: Box, of: readonly Box[]) => !of.some((f) => overlap(b, f));
  boxes.forEach((box, i) => {
    const others = boxes.filter((b) => b !== box);
    const off = clear(box, fixed);
    if (off && clear(box, others)) return;
    let best: Point | null = null;
    for (let r = 3; r <= most; r += 3) {
      const ring = Array.from({ length: 16 }, (_, k) => ({ ...box, x: home[i].x + r * Math.cos(k * Math.PI / 8), y: home[i].y + r * Math.sin(k * Math.PI / 8) }));
      const free = ring.filter((b) => clear(b, fixed));
      const alone = free.find((b) => clear(b, others));
      if (!best && !off && free.length) best = freePlace(free, others);
      if (!alone) continue;
      best = alone;
      break;
    }
    if (best) [box.x, box.y] = [best.x, best.y];
  });
}

/** The first of the places that is free of the boxes, or the one that covers the least of them. */
export function freePlace<P extends Box>(places: readonly P[], boxes: readonly Box[]): P {
  let best = places[0];
  let least = Infinity;
  for (const place of places) {
    let covered = 0;
    for (const b of boxes) {
      if (!overlap(place, b)) continue;
      covered += ((place.w + b.w) / 2 - Math.abs(place.x - b.x)) * ((place.h + b.h) / 2 - Math.abs(place.y - b.y));
    }
    if (covered < least) [least, best] = [covered, place];
    if (!covered) break;
  }
  return best;
}
