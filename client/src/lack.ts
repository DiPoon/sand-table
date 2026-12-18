// Why a division does not get what it needs, in words. Knows the store, not the DOM.

import { Lack } from "./gen/sandtable/v1/staff_pb";
import type { Division, Store } from "./store";
import { S } from "./strings";

/** Below this share of its strength a division that is not refilled needs the player. */
const WORN = 0.9;

/** The reason in the words of the province it is in, or "". */
export function lackText(store: Store, d: Division): string {
  const abroad = d.lack === Lack.FIGHTING && store.provinces[d.province]?.controller !== d.faction;
  return abroad ? S.lackAbroad : S.lack[d.lack];
}

/**
 * Whether there is something for the player to do about it: nothing can come, or it is worn and too
 * little comes. What is on its way, or a battle, passes.
 */
export function urgent(store: Store, d: Division): boolean {
  const worn = d.strength < WORN * (store.static?.unitTypes[d.type]?.maxStrength ?? 0);
  return d.lack === Lack.CUT || (worn && (d.lack === Lack.EMPTY || d.lack === Lack.NARROW));
}

/** Own divisions in a province by why they go short, the most first. */
export function shortIn(store: Store, province: number): { why: string; divisions: number; urgent: boolean }[] {
  const by = new Map<string, { why: string; divisions: number; urgent: boolean }>();
  for (const d of store.divisionsIn(province)) {
    if (!d.own || d.lack === Lack.UNSPECIFIED) continue;
    const why = lackText(store, d);
    const at = by.get(why) ?? { why, divisions: 0, urgent: false };
    by.set(why, { why, divisions: at.divisions + 1, urgent: at.urgent || urgent(store, d) });
  }
  return [...by.values()].sort((a, b) => b.divisions - a.divisions);
}
