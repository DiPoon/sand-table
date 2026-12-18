// The divisions of a corps in the order the list at the side shows them, what
// each is doing, and what a click on a row selects. The list itself is ui/roster.ts.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { Lack } from "./gen/sandtable/v1/staff_pb";
import { stopsOf } from "./ops";
import type { Division, Store } from "./store";

/** A corps and its divisions. Corps 0 stands for the divisions in none. */
export interface Section {
  corps: number;
  divisions: Division[];
}

/** Types in the order they are listed. One that is not here comes after them. */
const KINDS = ["infantry", "breakthrough", "armor"];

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
 */
export function sections(store: Store, chosen: readonly number[]): Section[] {
  if (!chosen.length) return [];
  const armies = store.armies.map((a) => store.plans.orders(a)).filter((a) => !a.dissolved);
  const by = new Map<number, Division[]>();
  if (chosen.includes(0)) by.set(0, []);
  for (const a of armies) if (!a.field && (chosen.includes(a.id) || (a.parent && chosen.includes(a.parent)))) by.set(a.id, []);
  for (const d of store.divisions) if (d.own) by.get(store.plans.corpsOf(d))?.push(d);
  const kind = (d: Division) => kindOrder(store, d.type);
  for (const list of by.values()) list.sort((a, b) => kind(a) - kind(b) || numberIn(a.name) - numberIn(b.name) || a.id - b.id);
  if (!by.get(0)?.length) by.delete(0);
  return [...by].map(([corps, divisions]) => ({ corps, divisions }));
}

export type Doing = "retreating" | "fighting" | "moving" | "blocked" | "recovering" | "stranded" | "holding";

/** What a division is doing, and whether the player ordered it directly rather than its corps. */
export function doing(store: Store, d: Division): { what: Doing; direct: boolean } {
  const type = store.static?.unitTypes[d.type];
  const attacks = store.attacks(d);
  const next = d.path.at(0);
  // On its way out of a battle, which it also takes when the operations of its corps are stopped.
  const leaving = attacks && next !== undefined && store.provinces[next]?.controller === d.faction;
  const direct = d.army !== 0 && !leaving && stopsOf(store, d).length > 0;
  const worn = !!type && (d.org < type.maxOrg || d.strength < type.maxStrength);
  const what = d.retreating ? "retreating"
    : attacks || store.provinces[d.province]?.inBattle ? "fighting"
    : next !== undefined && d.halt === Halt.UNSPECIFIED ? "moving" // a reason to wait is no march, whatever it is
    : next !== undefined && d.halt === Halt.OPPOSED ? "blocked"
    : !worn ? "holding"
    : d.lack === Lack.CUT ? "stranded" : "recovering";
  return { what, direct };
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
