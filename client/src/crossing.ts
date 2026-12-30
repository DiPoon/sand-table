// The ways over the sea of divisions that are about to be sent somewhere: where each of them gets on and
// off a ship, and what the player can see on the way. Knows the store, not the DOM.

import { walkable } from "./lack";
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

/** Those that do not cross the sea: so many walk, the last of them in so many `ticks`, and so many have no way there. */
export interface Rest {
  walk: number;
  ticks: number;
  stay: number;
}

/**
 * The same ways when warships go with them: all gather where most of them take the ship and go over by the way from there.
 * Those that cannot walk there over the player's land go on their own, `apart`. `waters`: the sea off it, where the warships wait.
 * If some are at sea already they all gather there, or in the waters where most of the others take the ship. `back`: how many
 * are at sea and turn round for that.
 */
export function together(store: Store, ways: readonly Way[]): { gather: number; waters: number; ways: Way[]; apart: number; back: number } {
  const st = store.static!;
  const board = (w: Way) => (w.boards < 0 ? w.from : w.boards);
  // The staff counts them by the water they go out to as well: that is where the warships stand.
  const waters = (w: Way) => (st.isSea(board(w)) ? board(w) : w.path.find((p) => st.isSea(p)) ?? -1);
  const groups = new Map<string, { at: number; count: number; first: number }>();
  for (const w of ways) {
    const key = `${board(w)} ${waters(w)}`;
    const of = groups.get(key) ?? { at: board(w), count: 0, first: Infinity };
    groups.set(key, { at: of.at, count: of.count + w.divisions.length, first: Math.min(of.first, ...w.divisions) });
  }
  const [{ at }] = [...groups.values()].sort((a, b) => b.count - a.count || a.first - b.first);
  const lead = ways.find((w) => board(w) === at)!;
  const gather = ways.some((w) => st.isSea(w.from)) ? waters(lead) : at;
  const land = walkable(store);
  const comes = (w: Way) => st.isSea(gather) || board(w) === gather || (land.get(w.from) !== undefined && land.get(w.from) === land.get(gather));
  const alone = ways.filter((w) => !comes(w));
  const back = ways.filter((w) => st.isSea(w.from) && w.from !== gather && !w.path.includes(gather));
  return { gather, waters: waters(lead), ways: [{ ...lead, divisions: ways.filter(comes).flatMap((w) => w.divisions) }, ...alone], apart: count(alone), back: count(back) };
}

const count = (ways: readonly Way[]) => ways.reduce((n, w) => n + w.divisions.length, 0);

/**
 * The ways of those that come to a convoy that gathers at sea over other waters, where no warship is with them. `later` as for
 * {@link waysOver}: the ways that nobody here can tell yet are left out.
 */
export function comeAlone(store: Store, gather: number, troops: readonly number[], ms = Infinity, later?: (left: "old" | "missing") => void): Way[] {
  const st = store.static!;
  if (!st.isSea(gather)) return [];
  const ways = waysOver(store, troops, gather, (id) => store.division(id)?.province ?? -1, ms, later) ?? [];
  return ways.filter((w) => [w.from, ...w.path].some((p) => p !== gather && st.isSea(p)));
}

/** The part of this way that begins at `gather`, for those that walk there first. */
export function onwardFrom({ from, path }: Crossing, gather: number): { from: number; path: readonly number[] } {
  const at = path.indexOf(gather);
  return at < 0 ? { from, path } : { from: gather, path: path.slice(at + 1) };
}

/**
 * How long until those of a convoy stand where they gather, the divisions at `gather` and the warships in the `waters` off
 * it. Undefined while nobody here can tell, and null if none of the warships can get there. `later` as for {@link waysOver}.
 */
export function gathersIn(
  store: Store, { gather, waters }: { gather: number; waters: number }, troops: readonly number[], ships: readonly number[], ms = Infinity, later?: (left: "old" | "missing") => void,
): number | null | undefined {
  const st = store.static!;
  let ticks = 0;
  for (const [ids, to] of [[troops, gather], [ships, waters]] as const) {
    const all = ids.flatMap((id) => store.division(id) ?? []).filter((d) => d.province !== to && !d.retreating);
    const units = [...new Map(all.map(({ type, province: from }) => [`${type} ${from}`, { type, from }])).values()];
    const { paths, left } = store.designator.routes(store.provinces, store.factionId, units, to, ms);
    if (left) later?.(left);
    if (paths.includes(undefined)) return undefined;
    const fit = ids.filter((id) => !store.division(id)?.retreating).length; // those that retreat are left behind
    if (ids === ships && all.length && all.length === fit && paths.every((path) => !path)) return null;
    for (const [i, path] of paths.entries()) if (path) ticks = Math.max(ticks, st.ticks(units[i].type, units[i].from, path));
  }
  return ticks;
}

/**
 * The ways of those divisions that go over the sea to `dest`, the one that most of them take first. Those that start
 * at one place go together, by the way of the first of them. `start` says where a division sets out from. Null if none
 * can get there, and undefined while nobody here can tell. In a large nation that is many ways: they are asked for in
 * about so many `ms`, and `later` is called if some are left for the next time, those of the most divisions first.
 * `rest` is filled with what the others do.
 */
export function waysOver(
  store: Store, ids: readonly number[], dest: number, start: (id: number) => number, ms = Infinity, later?: (left: "old" | "missing") => void, rest?: Rest,
): Way[] | null | undefined {
  const st = store.static!;
  const groups = new Map<number, number[]>();
  for (const id of ids) {
    const from = start(id);
    if (from >= 0) groups.set(from, [...(groups.get(from) ?? []), id]);
  }
  const ways: Way[] = [];
  let any = groups.delete(dest);
  const starts = [...groups].sort((a, b) => b[1].length - a[1].length || a[0] - b[0])
    .map(([from, divisions]) => ({ from, divisions, type: store.division(divisions[0])!.type }));
  if (!starts.length) return ways;
  const { paths, left } = store.designator.routes(store.provinces, store.factionId, starts, dest, ms);
  if (left) later?.(left);
  if (paths.every((p) => p === undefined)) return undefined;
  for (const [i, { from, divisions, type }] of starts.entries()) {
    const path = paths[i];
    if (path === null && rest) rest.stay += divisions.length;
    if (!path) continue;
    any = true;
    const first = path.findIndex((p) => st.isSea(p));
    if (first < 0 && !st.isSea(from)) {
      if (rest) [rest.walk, rest.ticks] = [rest.walk + divisions.length, Math.max(rest.ticks, st.ticks(type, from, path))];
      continue;
    }
    const boards = st.isSea(from) ? -1 : path[first - 1] ?? from;
    const lands = path.find((p, i) => i >= Math.max(0, first) && !st.isSea(p)) ?? -1;
    ways.push({ from, path, boards, lands, type, divisions });
  }
  return any || left === "missing" ? ways : null;
}

/**
 * The seas on these ways that are out of sight, the enemy's warships in sight on them, and the seas where supplies of the
 * player's were sunk in the last day. What is out of sight may hold some or none.
 */
export function dangers(store: Store, ways: readonly Crossing[]): { unseen: number; ships: number; lost: number[] } {
  const seas = new Set(ways.flatMap((w) => w.path).filter((p) => store.static!.isSea(p)));
  return {
    unseen: [...seas].filter((p) => !store.provinces[p].visible).length,
    ships: store.divisions.filter((d) => !d.own && store.isShip(d) && seas.has(d.province)).length,
    lost: [...seas].filter((p) => store.lostAt(p) > 0),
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
