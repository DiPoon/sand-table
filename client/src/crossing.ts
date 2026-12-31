// The ways over the sea of divisions that are about to be sent somewhere: where each of them gets on and
// off a ship, and what the player can see on the way. Knows the store, not the DOM.

import { isSource, walkable } from "./lack";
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
 * If some are at sea already they all gather there, or in the waters where most of the others take the ship. So they do if most
 * would take it from a province that they fight for: there is no waiting in there. `back`: those
 * that are at sea and turn round for that.
 */
export function together(store: Store, ways: readonly Way[]): { gather: number; waters: number; ways: Way[]; apart: number; back: number[] } {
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
  const gather = ways.some((w) => st.isSea(w.from)) || !store.provinces[at].own ? waters(lead) : at;
  const land = walkable(store);
  const comes = (w: Way) => st.isSea(gather) || board(w) === gather || (land.get(w.from) !== undefined && land.get(w.from) === land.get(gather));
  const alone = ways.filter((w) => !comes(w));
  const back = ways.filter((w) => st.isSea(w.from) && w.from !== gather && !w.path.includes(gather));
  return { gather, waters: waters(lead), ways: [{ ...lead, divisions: ways.filter(comes).flatMap((w) => w.divisions) }, ...alone], apart: count(alone), back: back.flatMap((w) => w.divisions) };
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
  const come = arrivals(store, gather, troops, ms, later);
  const sail = come && arrivals(store, waters, ships, ms, later);
  if (!sail) return undefined;
  if (sail.length && sail.every((t) => t === null)) return null;
  return Math.max(0, ...[...come, ...sail].flatMap((t) => t ?? []));
}

/** How long each of these takes to `to`, null for one with no way there. Those that retreat are left behind. Undefined while nobody here can tell. */
function arrivals(store: Store, to: number, ids: readonly number[], ms: number, later?: (left: "old" | "missing") => void): (number | null)[] | undefined {
  const st = store.static!;
  const all = ids.flatMap((id) => store.division(id) ?? []).filter((d) => !d.retreating);
  const key = (d: { type: number; province: number }) => `${d.type} ${d.province}`;
  const units = [...new Map(all.filter((d) => d.province !== to).map((d) => [key(d), { type: d.type, from: d.province }]))];
  const { paths, left } = store.designator.routes(store.provinces, store.factionId, units.map(([, unit]) => unit), to, ms);
  if (left) later?.(left);
  if (paths.includes(undefined)) return undefined;
  const ticks = new Map(units.map(([k, { type, from }], i) => [k, paths[i] ? st.ticks(type, from, paths[i]!) : null]));
  return all.map((d) => (d.province === to ? 0 : ticks.get(key(d))!));
}

/** The nearest shore of the player's over the sea from here that `fits`, of two alike one with no enemy beside it and then the first in number, or -1. */
function nearestShore(store: Store, from: number, fits: (province: number) => boolean): number {
  const st = store.static!;
  const foe = (p: number) => store.provinces[p].controller > 0 && store.provinces[p].controller !== store.factionId;
  const rank = (p: number) => (st.isSea(p) ? 0 : 1 + Number(st.neighbours[p].some(foe)));
  const far = new Map([[from, 0]]);
  const done = new Set<number>();
  for (;;) {
    let at = -1;
    for (const [p, cost] of far) if (!done.has(p) && (at < 0 || cost < far.get(at)! || (cost === far.get(at)! && (rank(p) - rank(at) || p - at) < 0))) at = p;
    if (at < 0) return at;
    done.add(at);
    if (!st.isSea(at)) {
      if (fits(at)) return at;
      continue;
    }
    for (const to of st.lanes[at]) {
      const cost = st.stepCost(at, to);
      if (cost === undefined || !(st.isSea(to) || store.provinces[to].own)) continue;
      far.set(to, Math.min(far.get(to) ?? Infinity, far.get(at)! + cost));
    }
  }
}

/**
 * What those of a convoy that gathers at sea do that are on the water when the last of it is far, as the staff has it: they
 * land on the nearest shore of the player's that supply gets to, or else on the nearest, if they are longer on it than it takes there and back out. `ashore` wait there,
 * and `onward` walk on from it to `dest`, by these ways, if they are there no later than with the others, and leave the convoy. The others wait at sea.
 */
export function restAshore(
  store: Store, gather: number, dest: number, troops: readonly number[], ships: readonly number[], ms = Infinity, later?: (left: "old" | "missing") => void,
): { ashore: number[]; onward: Way[] } {
  const st = store.static!;
  const out = { ashore: [] as number[], onward: [] as Way[] };
  const afloat = troops.filter((id) => st.isSea(store.division(id)?.province ?? -1));
  if (!st.isSea(gather) || !afloat.length) return out;
  // Until the last of them all is there, be it a warship or a division that walks from afar.
  const due = gathersIn(store, { gather, waters: gather }, troops, ships, ms, later) ?? 0;
  const land = walkable(store);
  const fed = new Set([...land].filter(([p]) => isSource(store.provinces[p])).map(([, l]) => l));
  const route = (type: number, from: number, to: number) => (from === to ? [] : store.designator.routes(store.provinces, store.factionId, [{ type, from }], to, ms).paths[0]);
  const takes = (type: number, from: number, to: number) => {
    const path = route(type, from, to);
    return path ? st.ticks(type, from, path) : Infinity;
  };
  const does = new Map<string, "ashore" | Way | undefined>();
  for (const id of afloat) {
    const { type, province } = store.division(id)!;
    const key = `${type} ${province}`;
    if (!does.has(key)) {
      const shores = [nearestShore(store, province, (p) => fed.has(land.get(p)!)), nearestShore(store, province, () => true)];
      const shore = shores.find((p) => p >= 0 && due > 2 * (takes(type, province, p) + takes(type, p, gather)));
      // Not the fastest way there, which may go on over the sea past that shore.
      const path = shore === undefined ? [] : [...(route(type, province, shore) ?? []), ...(route(type, shore, dest) ?? [])];
      const walks = land.get(shore ?? -1) === land.get(dest) && st.ticks(type, province, path) <= due + takes(type, gather, dest);
      does.set(key, shore === undefined ? undefined : !walks ? "ashore" : { type, from: province, path, boards: -1, lands: shore, divisions: [] });
    }
    const what = does.get(key);
    if (what === "ashore") out.ashore.push(id);
    else what?.divisions.push(id);
  }
  out.onward = [...does.values()].filter((w) => typeof w === "object");
  return out;
}

/**
 * Of a convoy that gathers at sea: how many of those that are on the water already are there before any warship that can guard
 * them, and how long until the first of these is. Those on land wait for the warships ashore. Null if nobody waits like that,
 * or nobody here can tell yet.
 */
export function waitBare(
  store: Store, gather: number, troops: readonly number[], ships: readonly number[], ms = Infinity, later?: (left: "old" | "missing") => void,
): { divisions: number; ticks: number } | null {
  const st = store.static!;
  if (!st.isSea(gather)) return null;
  const come = arrivals(store, gather, troops.filter((id) => st.isSea(store.division(id)?.province ?? -1)), ms, later);
  const guards = arrivals(store, gather, ships.filter((id) => !store.isWeary(store.division(id)!)), ms, later)?.flatMap((t) => t ?? []);
  if (!come || !guards?.length) return null;
  const ticks = Math.min(...guards);
  const divisions = come.filter((t) => t !== null && t < ticks).length;
  return divisions ? { divisions, ticks } : null;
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
