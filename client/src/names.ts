// What a province is called. Land has a name of its own, or its key. A lake goes by its terrain. The
// sea has no names in the data: it goes by the shore beside it.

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

export function placeName(st: StaticInfo | null | undefined, id: number): string {
  const p = st?.provinces[id];
  if (!st || !p) return `#${id}`;
  if (p.name) return p.name;
  if (st.isSea(id)) {
    const shore = shoreOf(st, id);
    return shore < 0 ? S.openSea : S.offshore(placeName(st, shore));
  }
  const terrain = st.terrains[p.terrain];
  return terrain?.passable === false ? terrain.name || terrain.key : p.key;
}
