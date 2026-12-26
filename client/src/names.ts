// What a province is called. Land has a name of its own, or its key. A lake goes by its terrain. The
// sea has no names in the data: it goes by the shore beside it, and out on the open sea by the land nearest to it.

import type { StaticInfo } from "./store";
import { S } from "./strings";

/** The shore a sea province is called after: the nearest one, one with a name before others. -1 out on the open sea. */
export function shoreOf(st: StaticInfo, sea: number): number {
  let best = -1;
  let least = Infinity;
  for (const p of st.lanes[sea] ?? []) {
    if (st.isSea(p)) continue;
    const far = (st.laneLength(sea, p) ?? 0) + (st.provinces[p].name ? 0 : 1e9);
    if (far < least) [best, least] = [p, far];
  }
  return best;
}

const shores = new WeakMap<StaticInfo, Map<number, number>>();

/** For each province of the sea the land with a name that is the fewest provinces of the sea away, of several the nearest. */
function named(st: StaticInfo): Map<number, number> {
  let of = shores.get(st);
  if (of) return of;
  shores.set(st, (of = new Map()));
  let edge = new Map(st.provinces.filter((p) => p.name && !st.isSea(p.id)).map((p) => [p.id, { land: p.id, far: 0 }]));
  while (edge.size) {
    const next = new Map<number, { land: number; far: number }>();
    for (const [at, { land, far }] of edge) {
      for (const sea of st.lanes[at]) {
        if (!st.isSea(sea) || of.has(sea)) continue;
        const there = far + (st.laneLength(at, sea) ?? 0);
        if (there < (next.get(sea)?.far ?? Infinity)) next.set(sea, { land, far: there });
      }
    }
    for (const [sea, { land }] of next) of.set(sea, land);
    edge = next;
  }
  return of;
}

export function placeName(st: StaticInfo | null | undefined, id: number): string {
  const p = st?.provinces[id];
  if (!st || !p) return `#${id}`;
  if (p.name) return p.name;
  if (st.isSea(id)) {
    const shore = shoreOf(st, id);
    if (shore >= 0) return S.offshore(placeName(st, shore));
    const land = named(st).get(id);
    return land === undefined ? S.openSea : S.farOff(placeName(st, land));
  }
  const terrain = st.terrains[p.terrain];
  return terrain?.passable === false ? terrain.name || terrain.key : p.key;
}
