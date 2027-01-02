// The divisions of a corps in the order the list at the side shows them, what
// each is doing, and what a click on a row selects. The list itself is ui/roster.ts.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { Lack } from "./gen/sandtable/v1/staff_pb";
import { FLEET, fleetOf, isFleet } from "./fleets";
import { stopsOf } from "./ops";
import type { Army, Division, Store } from "./store";
import { S } from "./strings";

/** The corps a unit is listed under, 0 for a division in none, or what stands for the fleet of a warship. */
export const groupOf = (store: Store, d: Division) => (store.isShip(d) ? fleetOf(store, d) : store.plans.corpsOf(d));

/** The same, or null for one of somebody else who leads the nation that is in no corps or fleet: the player's own are listed without it. */
export function listedIn(store: Store, d: Division): number | null {
  const group = groupOf(store, d);
  return (group === 0 || group === FLEET) && !store.isMine(d) ? null : group;
}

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
  for (const d of store.divisions) {
    const group = d.own ? listedIn(store, d) : null;
    if (group !== null) by.get(group)?.push(d);
  }
  const kind = (d: Division) => kindOrder(store, d.type);
  for (const list of by.values()) list.sort((a, b) => kind(a) - kind(b) || numberIn(a.name) - numberIn(b.name) || a.id - b.id);
  for (const other of [0, ...fleets]) if (!by.get(other)?.length) by.delete(other);
  return [...by].map(([corps, divisions]) => ({ corps, divisions }));
}

export type Doing = "retreating" | "fighting" | "moving" | "blocked" | "recovering" | "stranded" | "sailing" | "unfit" | "adrift" | "waiting" | "others" | "unguarded" | "damaged" | "apart" | "holding";

/** Where an organization gathers, or lies at sea since all are there: that ends the order, but not the wait for the next. */
export function gathersAt(army: Army): number | undefined {
  return army.destination ?? army.liesAt;
}

/** What gathers its divisions somewhere, of the corps of a division and the field army that has it, and where. */
export function gatheredBy(store: Store, d: Division): { army: Army; at: number } | undefined {
  const own = store.army(d.army);
  const army = [own, own && store.army(own.parent)].find((a) => a && gathersAt(a) !== undefined);
  return army && { army, at: gathersAt(army)! };
}

/** Whether a division stands by itself while what it follows gathers at sea, or lies there since, and does not call it ({@link Division.uncalled}). */
export function leftOut(store: Store, d: Division): boolean {
  if (!d.uncalled || d.retreating || d.enteredFrom >= 0 || d.path.length || d.waypoints.length) return false;
  const by = gatheredBy(store, d);
  return by !== undefined && by.at !== d.province && !store.escorts.some((e) => e.troops.includes(d.id));
}

/** What a division is doing, and whether the player ordered it directly rather than its corps. */
export function doing(store: Store, d: Division): { what: Doing; direct: boolean } {
  // Where they gather to cross the sea with warships, or on the shore if that is at sea, it stands still by the order of the player.
  const convoy = store.escorts.find((e) => !e.sailing && (e.gather === d.province || (e.gather === e.waters && !store.static!.isSea(d.province))) && e.troops.includes(d.id));
  if (convoy && !d.retreating && !d.path.length && !store.provinces[d.province]?.inBattle) {
    // With the warships there already it waits for the divisions that are still on their way.
    const guarded = convoy.ships.every((id) => (store.division(id)?.province ?? convoy.waters) === convoy.waters);
    return { what: guarded ? "others" : "waiting", direct: d.army !== 0 };
  }
  // So it does where it was to go with them and somebody else has them now.
  if (d.unguarded && !d.retreating && !d.path.length && !store.provinces[d.province]?.inBattle) return { what: "unguarded", direct: true };
  const type = store.static?.unitTypes[d.type];
  const attacks = store.attacks(d);
  const next = d.path.at(0);
  // On its way out of a battle, which it also takes when the operations of its corps are stopped.
  const leaving = attacks && next !== undefined && store.provinces[next]?.controller === d.faction;
  // Of a division that somebody else leads nobody here knows who sent it.
  const direct = d.army !== 0 && !leaving && stopsOf(store, d).length > 0 && !store.holderOf(d);
  const worn = !!type && (d.org < type.maxOrg || d.strength < type.maxStrength);
  // Troops on the water do not fight, whoever is there with them: a province at sea is in battle for the warships.
  if (store.afloat(d) && !d.retreating && !(store.isShip(d) && store.provinces[d.province]?.inBattle)) return { what: atSea(store, d, worn), direct };
  const what = d.retreating ? "retreating"
    : attacks || store.provinces[d.province]?.inBattle ? "fighting"
    : next !== undefined && d.halt === Halt.UNSPECIFIED ? "moving" // a reason to wait is no march, whatever it is
    : next !== undefined && d.halt === Halt.OPPOSED ? "blocked"
    : d.lack === Lack.CUT ? "stranded" // also while it is whole: what it loses from now on stays lost
    : leftOut(store, d) ? "apart" // a new one recovers as well, but that it is left behind is what to know
    : worn ? "recovering" : "holding";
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
