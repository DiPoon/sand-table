// What a front with a coast does about enemies that come over the sea, as the player is told: how many of its
// divisions the staff has sent to the shore they are off, and what they left behind when they are gone. The staff
// decides who goes (docs/operations.md section 5.2); this only counts. Knows the store, not the DOM.

import { MissionKind } from "./gen/sandtable/v1/staff_pb";
import { borderCells } from "./ops";
import type { Army, Division, Mission, Store } from "./store";
import { S } from "./strings";

export interface Alarm {
  /** The shore they are met on, and how many enemies in sight are off it or fight on it. */
  shore: number;
  foes: number;
  /** Divisions of the army that stand there, and that are on their way. */
  there: number;
  coming: number;
  /** Divisions that stand around enemies who have landed, whom the staff does not call away, and where those are. */
  busy: number;
  landed: number;
}

/** A front that takes more than so many provinces back is a war of its own, not what a landing left. */
const LANDING = 20;

const coastOf = (front: Mission) => new Set([...front.ports, ...front.coast, ...borderCells(front)]);

/**
 * The enemies off each shore that a front guards, the most first. One at sea may be off several: it counts for the one
 * where most of the army's divisions are told to stand, as nobody else says which one the staff has them wait at.
 */
export function alarms(store: Store, army: Army, troops: readonly Division[]): Alarm[] {
  const st = store.static;
  const front = army.queue[0];
  if (!st || !army.running || army.destination !== undefined || front?.kind !== MissionKind.FRONT) return [];
  if (!front.ports.length && !front.coast.length) return [];
  const coast = coastOf(front);
  const held = new Map<number, Division[]>();
  for (const d of troops) if (d.post >= 0 && !d.retreating) held.set(d.post, [...(held.get(d.post) ?? []), d]);
  // Of shores that are alike it is the one with a hub, as for the staff.
  const hub = (p: number) => Number(store.provinces[p].hub > 0);
  const count = (p: number) => held.get(p)?.length ?? 0;
  const foes = new Map<number, number>();
  for (const d of store.divisions) {
    if (d.own || d.retreating || store.isShip(d)) continue;
    const off = st.isSea(d.province) ? st.lanes[d.province].filter((p) => coast.has(p)) : front.borders.length || !coast.has(d.province) ? [] : [d.province];
    if (!off.length) continue;
    const shore = off.reduce((a, b) => ((count(b) - count(a) || hub(b) - hub(a)) > 0 ? b : a));
    foes.set(shore, (foes.get(shore) ?? 0) + 1);
  }
  const land = new Set(foothold(store, front));
  const ashore = [...land].filter((p) => store.divisionsIn(p).some((d) => !d.own));
  const landed = ashore.length ? ashore.reduce((a, b) => (st.provinces[b].name && !st.provinces[a].name ? b : a)) : -1;
  const ring = troops.filter((d) => !d.retreating && ashore.some((p) => st.neighbours[p].includes(d.post)));
  return [...foes].map(([shore, foes]) => {
    const there = (held.get(shore) ?? []).filter((d) => d.province === shore).length;
    return { shore, foes, there, coming: count(shore) - there, busy: ring.filter((d) => d.post !== shore).length, landed };
  }).sort((a, b) => b.foes - a.foes || a.shore - b.shore);
}

/** The same in words; empty without any. The staff sends one more than the enemies in sight, if it has them. */
export function alarmText(alarm: Alarm | undefined, nameOf: (province: number) => string): string {
  if (!alarm) return "";
  const { shore, foes, there, coming, busy, landed } = alarm;
  const lacks = Math.max(0, foes + 1 - there - coming);
  return S.alarm.text(foes, nameOf(shore), there, coming, lacks) + (lacks && busy ? S.alarm.busy(busy, nameOf(landed)) : "");
}

/** The enemy's land that a front with a coast has a border with, if it is no more than a landing may have taken. */
export function foothold(store: Store, front: Mission | undefined): number[] {
  const st = store.static;
  if (!st || front?.kind !== MissionKind.FRONT || (!front.ports.length && !front.coast.length)) return [];
  const found = new Set(front.borders.map((b) => b.hostile));
  for (const p of found) {
    if (found.size > LANDING) return [];
    for (const q of st.neighbours[p]) if (st.passable(q) && store.provinces[q].controller !== store.factionId) found.add(q);
  }
  return found.size > LANDING ? [] : [...found].sort((a, b) => a - b);
}
