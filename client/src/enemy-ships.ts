// The enemies on the water that are in sight, those near each other together: where they are, not where they go.
// Those that go out of sight are remembered for a day where they were last seen. Knows the store, not the DOM.

import { reach, shoreNear } from "./sea-news";
import { RAIL_DAY, type StaticInfo, type Store } from "./store";

/** Warships and divisions of one nation, within so many provinces of the sea from the one where most of them are. */
const TOGETHER = 3;
/** Out of sight for longer than this, a unit may be anywhere. */
const REMEMBERED = RAIL_DAY;
/** The player's land is looked for within so many provinces of the sea. */
const FAR = 6;

interface Unit {
  id: number;
  faction: number;
  ship: boolean;
  province: number;
  /** When it was last in sight. */
  at: number;
}

export interface EnemyGroup {
  /** Stays the same while they move, and as some of them come and go. */
  id: number;
  faction: number;
  /** In sight. */
  ships: number;
  divisions: number;
  /** Out of sight now. */
  hidden: number;
  /** Where most of those in sight are, or else where most were last seen. */
  province: number;
  units: readonly Unit[];
}

export interface Danger {
  /** The player's land nearest to them, and how many provinces of the sea off it they are: 1 right off it. */
  near: { land: number; steps: number } | null;
  /** Warships in sight are where the player's supplies go through, or a province of the sea from there. */
  supply: boolean;
}

/** Those of these units that warships can go after now, and the sea where most of them are, the first of those with as many. */
export function huntable(store: Store, ids: readonly number[]): { prey: number[]; sea: number } {
  const found = ids.flatMap((id) => store.division(id) ?? []).filter((d) => !d.own && !d.retreating && store.static!.isSea(d.province));
  const seas = new Map<number, number>();
  for (const { province } of found) seas.set(province, (seas.get(province) ?? 0) + 1);
  const [most] = [...seas].sort(([a, n], [b, m]) => m - n || a - b);
  return { prey: found.map((d) => d.id), sea: most?.[0] ?? -1 };
}

export class EnemyShips {
  groups: EnemyGroup[] = [];
  private units = new Map<number, Unit>();
  private last = 0;

  /** Forgets all, for a view that is not the next one. */
  reset() {
    this.groups = [];
    this.units.clear();
  }

  observe(store: Store): readonly EnemyGroup[] {
    const st = store.static;
    if (!st || store.whole) { // of the whole map nobody is an enemy
      this.reset();
      return this.groups;
    }
    const { tick } = store;
    for (const d of store.divisions) {
      if (d.own) continue;
      if (st.isSea(d.province)) this.units.set(d.id, { id: d.id, faction: d.faction, ship: store.isShip(d), province: d.province, at: tick });
      else this.units.delete(d.id); // ashore
    }
    for (const u of this.units.values()) if (tick - u.at > REMEMBERED) this.units.delete(u.id);

    // Those seen before keep theirs as long as they are near it, the oldest first, and take in who comes near.
    const free = new Map(this.units);
    const groups: EnemyGroup[] = [];
    const gather = (id: number, of: readonly Unit[]) => {
      const { faction } = of[0];
      const around = reach(st, centre(of, tick), TOGETHER);
      const units = [...free.values()].filter((u) => u.faction === faction && around.has(u.province));
      for (const u of units) free.delete(u.id);
      const seen = units.filter((u) => u.at === tick);
      const ships = seen.filter((u) => u.ship).length;
      groups.push({ id, faction, ships, divisions: seen.length - ships, hidden: units.length - seen.length, province: centre(units, tick), units });
    };
    for (const g of this.groups) {
      const still = g.units.flatMap((u) => free.get(u.id) ?? []);
      if (still.length) gather(g.id, still);
    }
    for (let first = next(free); first; first = next(free)) gather(++this.last, [...free.values()].filter((u) => u.faction === first!.faction));
    return this.groups = groups;
  }
}

const next = (units: ReadonlyMap<number, Unit>): Unit | undefined => units.values().next().value;

/** The province with the most of those in sight, or with the most of all if none is. Of two alike the first in number. */
function centre(units: readonly Unit[], tick: number): number {
  const seen = units.filter((u) => u.at === tick);
  const count = new Map<number, number>();
  for (const { province } of seen.length ? seen : units) count.set(province, (count.get(province) ?? 0) + 1);
  return [...count].sort((a, b) => b[1] - a[1] || a[0] - b[0])[0][0];
}

/** The seas that supplies of the player's are on their way over. */
export function supplied(store: Store): ReadonlySet<number> {
  const st = store.static!;
  return new Set(store.sends.filter((s) => s.left > 0).flatMap((s) => s.path.filter((p) => st.isSea(p))));
}

export function danger(store: Store, st: StaticInfo, g: EnemyGroup, over: ReadonlySet<number>): Danger {
  let near: Danger["near"] = null;
  for (let steps = 1; steps <= FAR && !near; steps++) {
    const land = shoreNear(store, st, g.province, steps);
    if (land >= 0) near = { land, steps };
  }
  const supply = over.size > 0 && g.units.some((u) => u.ship && u.at === store.tick && [...reach(st, u.province, 1)].some((p) => over.has(p)));
  return { near, supply };
}

/** Those in sight first, of them those on the way of supplies, and then by how near they are. */
export function byDanger(a: readonly [EnemyGroup, Danger], b: readonly [EnemyGroup, Danger]): number {
  const lost = ([g]: readonly [EnemyGroup, Danger]) => Number(!(g.ships + g.divisions));
  const steps = ([, d]: readonly [EnemyGroup, Danger]) => d.near?.steps ?? Infinity;
  const [x, y] = [steps(a), steps(b)];
  return lost(a) - lost(b) || Number(b[1].supply) - Number(a[1].supply) || (x === y ? 0 : x - y) || a[0].id - b[0].id;
}
