// The seas that the player closes to supplies: what the brush paints on, and the ports that no ship would get
// to any more. Knows the store, not the DOM.

import type { StaticInfo, Store } from "./store";

/** How many provinces across each size of the brush goes, as a number of steps from the pointer plus one. An ocean is wide. */
export const WATER_LAYERS = [1, 2, 3, 5, 8];

/** What the brush paints on, and goes on to from there. */
export const water = (st: StaticInfo) => ({ holds: (p: number) => st.isSea(p), next: (p: number) => st.lanes[p] });

/** The provinces of the player's that divisions walk to from this one without leaving their own land. */
function landOf(store: Store, from: number): Set<number> {
  const land = new Set([from]);
  for (const here of land) for (const next of store.static!.neighbours[here]) if (store.provinces[next]?.own) land.add(next);
  return land;
}

/** Whether a ship can get here from another land of the player's and stay out of the seas that are `closed`. */
function reached(store: Store, port: number, land: ReadonlySet<number>, closed: ReadonlySet<number>): boolean {
  const st = store.static!;
  const seen = new Set([port]);
  let edge = [port];
  // The server takes no way of more provinces than this, both ends counted.
  for (let steps = 1; edge.length && steps < st.economy.maxRoute; steps++) {
    const next: number[] = [];
    for (const here of edge) {
      for (const p of st.lanes[here]) {
        if (seen.has(p) || closed.has(p)) continue;
        seen.add(p);
        if (st.isSea(p)) next.push(p);
        else if (store.isPort(p) && !land.has(p)) return true;
      }
    }
    edge = next;
  }
  return false;
}

/**
 * The ports that no ship could get to with these seas closed, by their numbers: those that supplies go to now, and all that lie
 * over the sea from the land where the player makes the most, if ships get there otherwise.
 */
export function severedBy(store: Store, closed: ReadonlySet<number>): number[] {
  const st = store.static!;
  const over = store.sends.filter((s) => s.path.some((p) => st.isSea(p))).map((s) => store.landing(s.path));
  const live = new Set([...over, ...store.supply.shut, ...store.supply.severed]);
  const lands: Set<number>[] = [];
  const landAt = (p: number) => {
    let land = lands.find((l) => l.has(p));
    if (!land) lands.push((land = landOf(store, p)));
    return land;
  };
  const makes = new Map<Set<number>, number>();
  for (const [p, { own, factory }] of store.provinces.entries()) {
    if (own && factory > 0) makes.set(landAt(p), (makes.get(landAt(p)) ?? 0) + factory);
  }
  const home = [...makes].sort((a, b) => b[1] - a[1])[0]?.[0];
  return store.provinces.flatMap((_, p) => {
    if (!live.has(p) && (!store.isPort(p) || landAt(p) === home)) return [];
    const land = landAt(p);
    if (reached(store, p, land, closed)) return [];
    return live.has(p) || reached(store, p, land, new Set()) ? [p] : [];
  });
}
