// Why a division does not get what it needs, and a factory stands still for want of room, in words.
// Knows the store, not the DOM.

import { Lack, ProductionKind } from "./gen/sandtable/v1/staff_pb";
import type { Division, Store } from "./store";
import { S } from "./strings";

/** Below this share of its strength a division that is not refilled needs the player. */
const WORN = 0.9;

const abroad = (store: Store, d: Division) => d.lack === Lack.FIGHTING && store.provinces[d.province]?.controller !== d.faction;

/** The reason in the words of the province it is in, or "". */
export function lackText(store: Store, d: Division): string {
  if (!abroad(store, d)) return S.lack[d.lack];
  return d.retreating ? S.lackLeaving : S.lackAbroad;
}

/** The same in a word or two, or "". */
export const lackWord = (store: Store, d: Division): string => (abroad(store, d) ? S.lackShortAbroad : S.lackShort[d.lack]);

/**
 * What frees a factory that stands still for want of room: to use more, to carry more away, to win
 * back a way, or to take back the order that has the province filled up. One of "queue" waits for a
 * send: the nation has as many under way as it may, and what is made at a hub needs none.
 */
export type Advice = "use" | "carry" | "cut" | "rally" | "queue";

export function adviceFor(store: Store, province: number): Advice {
  const { provinces, static: st, supply } = store;
  if (provinces[province].hub <= 0 && supply.rally.includes(province)) return "rally";
  if (supply.queued.includes(province)) return "queue";
  // Whether another hub can be reached at all. Products go through own land without a battle.
  const open = (p: number) => !!provinces[p]?.own && !provinces[p].inBattle && st!.passable(p);
  const seen = new Set([province]);
  let out = false;
  for (const here of seen) {
    if (here !== province && provinces[here].hub > 0) {
      out = true;
      break;
    }
    for (const next of st!.neighbours[here]) if (open(next)) seen.add(next);
  }
  // More factories use some of it now, and make more to use later.
  const spends = store.building.list().lines.some((l) => l.on && l.kind === ProductionKind.RAISE);
  // At the last hub of some land the list can still use up what lies there.
  if (!out) return provinces[province].hub > 0 && !spends ? "use" : "cut";
  return spends ? "carry" : "use";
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
