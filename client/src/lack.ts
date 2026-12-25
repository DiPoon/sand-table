// Why a division does not get what it needs, and a factory stands still for want of room, in words.
// Knows the store, not the DOM.

import { WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, ProductionKind } from "./gen/sandtable/v1/staff_pb";
import type { Division, ProvinceState, Store } from "./store";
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
 * Why a factory stands still for want of room, with what frees it (`S.advice`):
 * - rally: the player has the province filled up
 * - queue: the nation has as much on its way as it may at a time
 * - cut: no other hub can be reached
 * - carry, widen, unpaid, walled: there is a hub with room, but the ways there have all they can
 *   carry. The list does not widen railways, looks for one to widen, has no products for the one it
 *   found, or found no way that could carry more
 * - saving: the products are kept for what is done in the province, or for the front
 * - soon: it filled up since the staff last looked, and there is a hub with room
 * - noCorps: divisions are raised, but for no corps that stands in this land. Of a hub that reaches no other one too: it needs no way out then
 * - use, full: no hub that it reaches has room, with the raising of divisions off and on
 */
export type Advice = "use" | "full" | "carry" | "widen" | "unpaid" | "walled" | "cut" | "rally" | "queue" | "saving" | "soon" | "noCorps";

/** A hub takes what another one or a factory cannot hold while it holds less than this: the staff sends there (`ROOMY`). */
const ROOMY = 0.75;

/** Whether a province reaches another hub of which this is so. Products go through own land without a battle. */
function reaches(store: Store, province: number, hub: (p: ProvinceState) => boolean): boolean {
  const { provinces, static: st } = store;
  const seen = new Set([province]);
  for (const here of seen) {
    if (here !== province && provinces[here].hub > 0 && hub(provinces[here])) return true;
    for (const next of st!.neighbours[here]) {
      const p = provinces[next];
      if (p?.own && !p.inBattle && st!.passable(next)) seen.add(next);
    }
  }
  return false;
}

/** Whether a factory that stands still has no way out at all, and nothing else holds it up. */
const isCutOff = (store: Store, province: number): boolean =>
  !filledUp(store, province) && !store.supply.queued.includes(province) && !reaches(store, province, () => true)
  && (store.provinces[province].hub <= 0 || raises(store));

/**
 * Those of these provinces that are. A large nation may have a thousand factories that stand still,
 * and this is asked with every view: its land is gone over once, not from each of them.
 */
export function cutOff(store: Store, stopped: readonly number[]): number[] {
  if (!stopped.length) return [];
  const { provinces, static: st } = store;
  const open = (id: number) => !!provinces[id]?.own && !provinces[id].inBattle && st!.passable(id);
  const land = new Map<number, { hubs: number }>(); // by province: what it is connected to
  const landOf = (from: number) => {
    const known = land.get(from);
    if (known) return known;
    const mine = { hubs: 0 };
    const seen = [from];
    land.set(from, mine);
    for (const here of seen) {
      if (provinces[here].hub > 0) mine.hubs++;
      for (const next of st!.neighbours[here]) {
        if (land.has(next) || !open(next)) continue;
        land.set(next, mine);
        seen.push(next);
      }
    }
    return mine;
  };
  const queued = new Set(store.supply.queued);
  const use = raises(store);
  return stopped.filter((p) => {
    const hub = provinces[p].hub > 0;
    if (filledUp(store, p) || queued.has(p) || (hub && !use)) return false;
    // Its own hub is no way out.
    if (open(p)) return landOf(p).hubs === (hub ? 1 : 0);
    return st!.neighbours[p].every((next) => !open(next) || landOf(next).hubs === 0);
  });
}

const filledUp = (store: Store, province: number) => store.provinces[province].hub <= 0 && store.supply.rally.includes(province);
const on = (store: Store, kind: ProductionKind) => store.building.list().lines.some((l) => l.on && l.kind === kind);
// More factories use some of it now, and make more to use later.
const raises = (store: Store) => on(store, ProductionKind.RAISE);

/**
 * Whether divisions are raised, but not in the land of this province: there is a hub, and no corps that receives them stands there.
 * The staff raises where a corps can walk from. Of a corps without divisions the screen does not know where that is.
 */
function noCorpsHere(store: Store, province: number): boolean {
  const { provinces, static: st, production: { receivers } } = store;
  if (!raises(store) || !receivers.length) return false;
  const seen = new Set([province]);
  for (const here of seen) for (const next of st!.neighbours[here]) if (provinces[next]?.own && st!.passable(next)) seen.add(next);
  if (![...seen].some((p) => provinces[p].hub > 0)) return false;
  if (store.works.some((w) => w.kind === WorkKind.RAISE && seen.has(w.province))) return false;
  // Who fights in enemy land walks back to the land next to it.
  const stands = (d: Division) => seen.has(d.province) || (!provinces[d.province]?.own && st!.neighbours[d.province].some((n) => seen.has(n)));
  return receivers.every(({ army }) => {
    const troops = store.divisions.filter((d) => d.own && d.army === army);
    return troops.length > 0 && !troops.some(stands);
  });
}

export function adviceFor(store: Store, province: number): Advice {
  const { supply } = store;
  if (filledUp(store, province)) return "rally";
  if (supply.queued.includes(province)) return "queue";
  if (isCutOff(store, province)) return store.provinces[province].hub > 0 && noCorpsHere(store, province) ? "noCorps" : "cut";
  // The staff knows what holds it up: it looked for a way out.
  if (supply.pent.includes(province)) {
    if (!on(store, ProductionKind.RAILS)) return "carry";
    return supply.walled.includes(province) ? "walled" : supply.unpaid.includes(province) ? "unpaid" : "widen";
  }
  if (supply.saving.includes(province)) return "saving";
  if (reaches(store, province, (p) => !!p.own && p.own.stock < ROOMY * store.storage(p))) return "soon";
  if (!raises(store)) return "use";
  return noCorpsHere(store, province) ? "noCorps" : "full";
}

/** What the panel of a province says when its factory stands still for want of room, or "". */
export function fullText(store: Store, province: number): string {
  const view = store.provinces[province];
  if (!view || view.factory <= 0 || view.inBattle || !store.isFull(view)) return "";
  return S.fullHere(S.advice[adviceFor(store, province)]);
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
