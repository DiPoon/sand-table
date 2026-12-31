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
  const by = new Map<number, Stack<M>[]>(); // of each place: there are few, and a text for each division takes longer
  for (const d of divisions) {
    const own = apart(d);
    const at = place[d.province];
    let here = by.get(at);
    if (!here) by.set(at, (here = []));
    let s = here.find((s) => s.faction === d.faction && s.apart === own);
    if (!s) here.push((s = { key: `${at} ${d.faction}${own ? " apart" : ""}`, faction: d.faction, members: [], apart: own, at: { x: 0, y: 0 } }));
    s.members.push(d);
    s.at.x += sites[d.province].x;
    s.at.y += sites[d.province].y;
  }
  const out = [...by.values()].flat().sort((a, b) => (a.key < b.key ? -1 : 1));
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

/** How far past its longest way, in pixels, a box may be pushed before it is compared with all the others again. */
const STRAY = 20;

/** For each box the indices of those of the others that it can touch while neither goes further than `way` in all. */
function near(boxes: readonly Box[], others: readonly Box[], way: number): number[][] {
  // From left to right, so that each is compared with those of about its column only: seen from near, there are a
  // thousand over the whole land, and most are far from each other.
  const across = others.map((_, k) => k).sort((a, b) => others[a].x - others[b].x);
  const widest = others.reduce((most, b) => Math.max(most, b.w), 0);
  return boxes.map((a) => {
    const out: number[] = [];
    const reach = (a.w + widest) / 2 + way + 1; // one more, for what rounding takes
    let [low, high] = [0, across.length];
    while (low < high) {
      const middle = (low + high) >> 1;
      if (others[across[middle]].x <= a.x - reach) low = middle + 1;
      else high = middle;
    }
    for (; low < across.length; low++) {
      const b = others[across[low]];
      if (b.x >= a.x + reach) break;
      if (b !== a && Math.abs(a.x - b.x) < (a.w + b.w) / 2 + way && Math.abs(a.y - b.y) < (a.h + b.h) / 2 + way) out.push(across[low]);
    }
    return out.sort((a, b) => a - b);
  });
}

/**
 * Moves boxes off each other and off the `fixed` ones, each way out the shortest, a few times over:
 * where there is no room for all, some still touch. None goes further than `most` from where it was.
 * One caught between others looks around itself for the nearest place that is free. `slid` says how far each was moved in the last frame: it stays there, so that
 * markers do not hop about with every tick, until it has room where it belongs.
 *
 * Only what stands close is compared: over a whole continent there are hundreds of boxes, and this runs on every frame.
 * That gives the same places as comparing all, which an endless `stray` does.
 */
export function separate(boxes: Box[], fixed: readonly Box[], most: number, slid: readonly (Point | undefined)[] = [], gap = 2, stray = STRAY) {
  const home = boxes.map(({ x, y }) => ({ x, y }));
  // While no box is further than `far` from where it belongs, it touches none but these.
  const far = slid.reduce((most, s) => (s ? Math.max(most, Math.abs(s.x), Math.abs(s.y)) : most), most) + stray;
  const around = near(boxes, boxes, 2 * far + gap);
  const after = around.map((list, i) => list.filter((k) => k > i));
  const names = near(boxes, fixed, far + gap);
  const strayed = (i: number) => Math.abs(boxes[i].x - home[i].x) > far || Math.abs(boxes[i].y - home[i].y) > far;
  boxes.forEach((box, i) => {
    box.x += slid[i]?.x ?? 0;
    box.y += slid[i]?.y ?? 0;
  });
  boxes.forEach((box, i) => {
    if (!slid[i]) return;
    const back = { ...box, ...home[i], w: box.w + 2 * gap, h: box.h + 2 * gap };
    if (!names[i].some((k) => overlap(back, fixed[k])) && !around[i].some((k) => overlap(back, boxes[k]))) [box.x, box.y] = [home[i].x, home[i].y];
  });
  /** With a share of 1 `a` goes all the way, and `b` is not touched: it may be one of the fixed ones. */
  const push = (a: Box, b: Box, share: number) => {
    const ox = (a.w + b.w) / 2 + gap - Math.abs(a.x - b.x);
    if (ox <= 0) return false;
    const oy = (a.h + b.h) / 2 + gap - Math.abs(a.y - b.y);
    if (oy <= 0) return false;
    if (ox < oy) {
      const d = a.x < b.x ? -ox : ox;
      a.x += d * share;
      if (share < 1) b.x -= d * (1 - share);
    } else {
      const d = a.y < b.y ? -oy : oy;
      a.y += d * share;
      if (share < 1) b.y -= d * (1 - share);
    }
    return true;
  };
  for (let round = 0; round < 12; round++) {
    let moved = false;
    // In a crowd a box can be pushed out of its surroundings, until it is brought back below. From there on all count.
    let all = false;
    for (let i = 0; i < boxes.length; i++) {
      let n = 0;
      let k: number = all ? i + 1 : after[i][0] ?? boxes.length;
      while (k < boxes.length) {
        if (push(boxes[i], boxes[k], 0.5)) {
          moved = true;
          all ||= strayed(i) || strayed(k);
        }
        k = all ? k + 1 : after[i][++n] ?? boxes.length;
      }
    }
    boxes.forEach((box, i) => {
      let out = strayed(i);
      let n = 0;
      let k: number = out ? 0 : names[i][0] ?? fixed.length;
      while (k < fixed.length) {
        if (push(box, fixed[k], 1)) {
          moved = true;
          out ||= strayed(i);
        }
        k = out ? k + 1 : names[i][++n] ?? fixed.length;
      }
      box.x = Math.max(home[i].x - most, Math.min(home[i].x + most, box.x));
      box.y = Math.max(home[i].y - most, Math.min(home[i].y + most, box.y));
    });
    if (!moved) return;
  }
  // What is still in the way of something looks around where it belongs: for a place that is free of
  // everything, or at least of the fixed ones.
  const clear = (b: Box, of: readonly Box[]) => !of.some((f) => overlap(b, f));
  boxes.forEach((box, i) => {
    // Only what one of the places could touch: most of the map is out of reach.
    const reach = (b: Box) =>
      Math.abs(b.x - home[i].x) < most + 1 + (b.w + box.w) / 2 && Math.abs(b.y - home[i].y) < most + 1 + (b.h + box.h) / 2;
    const still = names[i].map((k) => fixed[k]).filter(reach);
    const others = around[i].map((k) => boxes[k]).filter(reach);
    const off = clear(box, still);
    if (off && clear(box, others)) return;
    let best: Point | null = null;
    for (let r = 3; r <= most; r += 3) {
      const free: Box[] = [];
      let alone: Box | undefined;
      for (let k = 0; k < 16 && !alone; k++) {
        const place = { x: home[i].x + r * Math.cos(k * Math.PI / 8), y: home[i].y + r * Math.sin(k * Math.PI / 8), w: box.w, h: box.h };
        if (!clear(place, still)) continue;
        if (clear(place, others)) alone = place;
        else free.push(place);
      }
      if (alone) {
        best = alone;
        break;
      }
      if (!best && !off && free.length) best = freePlace(free, others);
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
