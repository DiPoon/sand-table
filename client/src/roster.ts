// The divisions of a corps in the order the list at the side shows them, what
// each is doing, and what a click on a row selects. The list itself is ui/roster.ts.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, Wait } from "./gen/sandtable/v1/staff_pb";
import { FLEET, fleetOf, isFleet } from "./fleets";
import { independent, stopsOf } from "./ops";
import type { Army, Division, Store } from "./store";
import { S } from "./strings";

/** The corps a unit is listed under, 0 for a division in none, or what stands for the fleet of a warship. */
export const groupOf = (store: Store, d: Division) => (store.isShip(d) ? fleetOf(store, d) : store.plans.corpsOf(d));

/** A corps and its divisions. Corps 0 stands for the divisions in none. */
export interface Section {
  corps: number;
  divisions: Division[];
}

/** Types in the order they are listed. One that is not here comes after them. */
const KINDS = ["infantry", "breakthrough", "armor", "warship"];

/** The place of a type in the list. */
export function kindOrder(store: Store, type: number): number {
  const at = KINDS.indexOf(store.static?.unitTypes[type]?.key ?? "");
  return at >= 0 ? at : KINDS.length + type;
}

/** The number in a name. One without a number comes after the others. */
const numberIn = (name: string) => Number(/\d+/.exec(name)?.[0] ?? Number.MAX_SAFE_INTEGER);

/**
 * The corps chosen, each with its divisions by type and then by number. A field
 * army stands for its corps, and 0 for the divisions in no corps, if there are any.
 * The warships in no fleet come after the fleets.
 */
export function sections(store: Store, chosen: readonly number[]): Section[] {
  if (!chosen.length) return [];
  const armies = store.armies.map((a) => store.plans.orders(a)).filter((a) => !a.dissolved);
  const by = new Map<number, Division[]>();
  if (chosen.includes(0)) by.set(0, []);
  const fleets = chosen.filter(isFleet).sort((a, b) => (a === FLEET ? 1 : b === FLEET ? -1 : a - b));
  for (const fleet of fleets) by.set(fleet, []);
  for (const a of armies) if (!a.field && (chosen.includes(a.id) || (a.parent && chosen.includes(a.parent)))) by.set(a.id, []);
  for (const d of store.divisions) if (d.own) by.get(groupOf(store, d))?.push(d);
  const kind = (d: Division) => kindOrder(store, d.type);
  for (const list of by.values()) list.sort((a, b) => kind(a) - kind(b) || numberIn(a.name) - numberIn(b.name) || a.id - b.id);
  for (const other of [0, ...fleets]) if (!by.get(other)?.length) by.delete(other);
  return [...by].map(([corps, divisions]) => ({ corps, divisions }));
}

export type Doing = "retreating" | "fighting" | "moving" | "blocked" | "recovering" | "stranded" | "sailing" | "unfit" | "adrift" | "waiting" | "damaged" | "apart" | "holding";

/** Where most of the divisions of an organization lie at sea without an order. Found once for a view. */
const lying = new WeakMap<readonly Division[], Map<number, number | undefined>>();
function liesAt(store: Store, army: Army): number | undefined {
  const known = lying.get(store.divisions) ?? new Map<number, number | undefined>();
  lying.set(store.divisions, known);
  if (!known.has(army.id)) {
    const counts = new Map<number, number>();
    for (const d of store.divisions) {
      if (!d.own || store.isShip(d) || !store.afloat(d) || d.retreating || d.path.length || organizationOf(store, d)?.id !== army.id) continue;
      counts.set(d.province, (counts.get(d.province) ?? 0) + 1);
    }
    known.set(army.id, [...counts].sort((a, b) => b[1] - a[1])[0]?.[0]);
  }
  return known.get(army.id);
}

/** Its corps, or the field army that has it. */
function organizationOf(store: Store, d: Division): Army | undefined {
  const own = store.army(d.army);
  return own && !independent(own) ? store.army(own.parent) ?? own : own;
}

/** Where an organization gathers, or lies at sea since it has: that it is all there ends the order, but not the wait for the next. */
export function gathersAt(store: Store, army: Army): number | undefined {
  return army.destination ?? (army.gathered && !army.running ? liesAt(store, army) : undefined);
}

/** What gathers its divisions somewhere, of the corps of a division and the field army that has it, and where. */
export function gatheredBy(store: Store, d: Division): { army: Army; at: number } | undefined {
  const army = organizationOf(store, d);
  const at = army && gathersAt(store, army);
  return at === undefined ? undefined : { army: army!, at };
}

/**
 * Whether a division stands by itself while its corps, or the field army that has it, gathers somewhere else. A corps
 * that gathers at sea calls neither those that were sent off directly nor those that were raised since.
 */
export function leftOut(store: Store, d: Division): boolean {
  const by = d.own ? gatheredBy(store, d) : undefined;
  if (!by || by.at === d.province) return false;
  if (d.retreating || d.enteredFrom >= 0 || d.path.length || d.waypoints.length) return false;
  // One that is called has its place there, be it on its way or resting.
  if (d.post >= 0 || store.escorts.some((e) => e.troops.includes(d.id))) return false;
  // On land they are called all. But it may have come by sea, and be bound for a shore by now.
  return !!store.static?.isSea(by.at) || by.army.wait === Wait.UNSPECIFIED;
}

/** What a division is doing, and whether the player ordered it directly rather than its corps. */
export function doing(store: Store, d: Division): { what: Doing; direct: boolean } {
  // Where they gather to cross the sea with warships it stands still by the order of the player.
  if (!d.retreating && !d.path.length && !store.provinces[d.province]?.inBattle && store.escorts.some((e) => !e.sailing && e.gather === d.province && e.troops.includes(d.id))) return { what: "waiting", direct: d.army !== 0 };
  const type = store.static?.unitTypes[d.type];
  const attacks = store.attacks(d);
  const next = d.path.at(0);
  // On its way out of a battle, which it also takes when the operations of its corps are stopped.
  const leaving = attacks && next !== undefined && store.provinces[next]?.controller === d.faction;
  const direct = d.army !== 0 && !leaving && stopsOf(store, d).length > 0;
  const worn = !!type && (d.org < type.maxOrg || d.strength < type.maxStrength);
  // Troops on the water do not fight, whoever is there with them: a province at sea is in battle for the warships.
  if (store.afloat(d) && !d.retreating && !(store.isShip(d) && store.provinces[d.province]?.inBattle)) return { what: atSea(store, d, worn), direct };
  const what = d.retreating ? "retreating"
    : attacks || store.provinces[d.province]?.inBattle ? "fighting"
    : next !== undefined && d.halt === Halt.UNSPECIFIED ? "moving" // a reason to wait is no march, whatever it is
    : next !== undefined && d.halt === Halt.OPPOSED ? "blocked"
    : leftOut(store, d) ? "apart" // a new one recovers as well, but that it is left behind is what to know
    : !worn ? "holding"
    : d.lack === Lack.CUT ? "stranded" : "recovering";
  return { what, direct };
}

/** On the water nothing recovers but a warship off a port of its own. */
function atSea(store: Store, d: Division, worn: boolean): Doing {
  const ship = store.isShip(d);
  if (d.path.length) return ship ? "moving" : d.halt === Halt.UNSPECIFIED ? "sailing" : "unfit";
  if (!ship) return "adrift";
  return !worn ? "holding" : portOf(store, d) < 0 ? "damaged" : "recovering";
}

/** How many units there are, called what they are: divisions, warships, or both. */
export function countOf(store: Store, units: readonly Division[]): string {
  const ships = units.filter((d) => store.isShip(d)).length;
  return !ships ? S.armyDivisions(units.length) : ships === units.length ? S.shipCount(ships) : S.unitCount(units.length);
}

/** A port of the player's that a warship of theirs lies off, where it is mended, or -1. */
export function portOf(store: Store, d: Division): number {
  const open = (p: number) => store.isPort(p) && !store.provinces[p].inBattle;
  // The server takes the one with the most in stock.
  const ports = (store.static?.lanes[d.province] ?? []).filter(open);
  return ports.reduce((a, b) => (a >= 0 && store.provinces[a].own!.stock >= store.provinces[b].own!.stock ? a : b), -1);
}

/**
 * What is selected after a click on the row of a division: that one alone, with
 * Ctrl (`add`) one more or one less, with Shift (`range`) all from the last one
 * clicked (`anchor`) to here, and with both those on top of the others.
 */
export function choose(
  order: readonly number[],
  selected: ReadonlySet<number>,
  anchor: number,
  id: number,
  { add, range }: { add: boolean; range: boolean },
): number[] {
  if (!range) return !add ? [id] : selected.has(id) ? [...selected].filter((s) => s !== id) : [...selected, id];
  const from = order.indexOf(anchor);
  const to = order.indexOf(id);
  const ids = from < 0 ? [id] : order.slice(Math.min(from, to), Math.max(from, to) + 1);
  return add ? [...new Set([...selected, ...ids])] : ids;
}
