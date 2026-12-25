// The seas that the player closes to supplies: what the brush paints on, and the ports that no ship would get
// to any more. Knows the store, not the DOM.

import type { StaticInfo, Store } from "./store";

/** How many provinces across each size of the brush goes, as a number of steps from the pointer plus one. An ocean is wide. */
export const WATER_LAYERS = [1, 2, 3, 5, 8];

/** What the brush paints on, and goes on to from there. */
export const water = (st: StaticInfo) => ({ holds: (p: number) => st.isSea(p), next: (p: number) => st.lanes[p] });

/** The seas right off a port: with these closed no ship goes there, or leaves from there. */
export const offPort = (st: StaticInfo, port: number): number[] => st.lanes[port].filter((p) => st.isSea(p));

/** Whether the player has closed all of them. */
export function isPortClosed(store: Store, port: number): boolean {
  const off = offPort(store.static!, port);
  return off.length > 0 && off.every((sea) => store.supply.forbidden.includes(sea));
}

/** The ports that supplies are on their way to now over seas that are about to be closed. */
export const boundThrough = (store: Store, closed: ReadonlySet<number>): number[] =>
  [...new Set(store.sends.filter((s) => s.path.some((p) => closed.has(p))).map((s) => store.landing(s.path)))];

/** The provinces of the player's that divisions walk to from this one without leaving their own land. */
function landOf(store: Store, from: number): Set<number> {
  const land = new Set([from]);
  for (const here of land) for (const next of store.static!.neighbours[here]) if (store.provinces[next]?.own) land.add(next);
  return land;
}

/** Whether a ship can get here from a port that sends supplies (`sends`) and stay out of the seas that are `closed`. */
function reached(store: Store, port: number, sends: (from: number) => boolean, closed: ReadonlySet<number>): boolean {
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
        else if (store.isPort(p) && sends(p)) return true;
      }
    }
    edge = next;
  }
  return false;
}

/**
 * The ports that no ship could get to with these seas closed, by their numbers: those that supplies go to now, and all that lie
 * over the sea from the land where the player makes the most, if ships get there otherwise.
 *
 * Supplies come from that land, and from where some are on their way now. That another land over the sea can be reached is no
 * way: it waits for supplies itself. What goes to that land comes from any other where something is made.
 */
export function severedBy(store: Store, closed: ReadonlySet<number>): number[] {
  const st = store.static!;
  const afloat = store.sends.filter((s) => s.path.some((p) => st.isSea(p)));
  const over = afloat.map((s) => store.landing(s.path));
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
  const loading = new Set(afloat.map((s) => landAt(s.path[0])));
  return store.provinces.flatMap((_, p) => {
    if (!live.has(p) && (!store.isPort(p) || landAt(p) === home)) return [];
    const land = landAt(p);
    const sends = (from: number) => {
      const there = landAt(from);
      return there !== land && (there === home || loading.has(there) || !home || (land === home && makes.has(there)));
    };
    if (reached(store, p, sends, closed)) return [];
    return live.has(p) || reached(store, p, sends, new Set()) ? [p] : [];
  });
}

/** Whether the player closed the seas right off this port, and opening them is all it takes for ships to get there. */
export function opensAgain(store: Store, port: number): boolean {
  if (!isPortClosed(store, port)) return false;
  const off = new Set(offPort(store.static!, port));
  return !severedBy(store, new Set(store.supply.forbidden.filter((sea) => !off.has(sea)))).includes(port);
}

/** The other ports the player closed that ships get to again as well once the seas right off this one are open. */
export function openedWith(store: Store, port: number): number[] {
  const off = new Set(offPort(store.static!, port));
  const still = severedBy(store, new Set(store.supply.forbidden.filter((sea) => !off.has(sea))));
  return store.provinces.flatMap((_, p) => (
    p !== port && store.isPort(p) && isPortClosed(store, p) && !still.includes(p) && offPort(store.static!, p).some((sea) => off.has(sea)) ? [p] : []
  ));
}

/** The other ports that no ship could get to any more with the seas right off this one closed as well. */
export function behindPort(store: Store, port: number): number[] {
  const { forbidden } = store.supply;
  const already = new Set(severedBy(store, new Set(forbidden)));
  return severedBy(store, new Set([...forbidden, ...offPort(store.static!, port)])).filter((p) => p !== port && !already.has(p));
}
