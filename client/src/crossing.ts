// The ways over the sea of divisions that are about to be sent somewhere: where each of them gets on and
// off a ship, and what the player can see on the way. Knows the store, not the DOM.

import type { Store } from "./store";

/** A way over the sea, from where it begins, and the shores where the divisions get on and off, or -1. */
export interface Crossing {
  from: number;
  path: readonly number[];
  boards: number;
  lands: number;
}

export interface Way extends Crossing {
  type: number;
  divisions: number[];
}

/**
 * The ways of those divisions that go over the sea to `dest`, the one that most of them take first. Those that start
 * at one place go together. `start` says where a division sets out from. Null if none can get there, and undefined
 * while nobody here can tell.
 */
export function waysOver(store: Store, ids: readonly number[], dest: number, start: (id: number) => number): Way[] | null | undefined {
  const st = store.static!;
  const groups = new Map<number, number[]>();
  for (const id of ids) {
    const from = start(id);
    if (from >= 0) groups.set(from, [...(groups.get(from) ?? []), id]);
  }
  const ways: Way[] = [];
  let any = false;
  for (const [from, divisions] of groups) {
    if (from === dest) {
      any = true;
      continue;
    }
    const { type } = store.division(divisions[0])!;
    const path = store.designator.route(store.provinces, store.factionId, type, from, dest);
    if (path === undefined) return undefined;
    if (!path) continue;
    any = true;
    const first = path.findIndex((p) => st.isSea(p));
    if (first < 0 && !st.isSea(from)) continue;
    const boards = st.isSea(from) ? -1 : path[first - 1] ?? from;
    const lands = path.find((p, i) => i >= Math.max(0, first) && !st.isSea(p)) ?? -1;
    ways.push({ from, path, boards, lands, type, divisions });
  }
  if (!any) return null;
  return ways.sort((a, b) => b.divisions.length - a.divisions.length || a.from - b.from);
}

/** The seas on these ways that are out of sight, and the enemy's warships in sight on them. What is out of sight may hold some or none. */
export function dangers(store: Store, ways: readonly Crossing[]): { unseen: number; ships: number } {
  const seas = new Set(ways.flatMap((w) => w.path).filter((p) => store.static!.isSea(p)));
  return {
    unseen: [...seas].filter((p) => !store.provinces[p].visible).length,
    ships: store.divisions.filter((d) => !d.own && store.isShip(d) && seas.has(d.province)).length,
  };
}

/** How many divisions land elsewhere than the first of these ways does, by where. */
export function elsewhere(ways: readonly Way[]): [province: number, divisions: number][] {
  const count = new Map<number, number>();
  for (const { lands, divisions } of ways.slice(1)) {
    if (lands >= 0 && lands !== ways[0].lands) count.set(lands, (count.get(lands) ?? 0) + divisions.length);
  }
  return [...count].sort((a, b) => b[1] - a[1] || a[0] - b[0]);
}
