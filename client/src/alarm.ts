// What a front with a coast does about enemies that come over the sea, as the player is told: how many of its
// divisions the staff has sent to the shore they are off, and what they left behind when they are gone. The staff
// decides who goes (docs/operations.md section 5.2); this only counts. Knows the store, not the DOM.

import { MissionKind, TaskKind } from "./gen/sandtable/v1/staff_pb";
import { borderCells } from "./ops";
import type { Army, Division, Mission, Store } from "./store";
import { S } from "./strings";

export interface Alarm {
  /** Where they are met: the shore they are off, or a place of the land they hold or fight on. */
  at: number;
  ashore: boolean;
  /** How many enemies in sight. */
  foes: number;
  /** Divisions of the army that stand there (around those ashore), and that are on their way. */
  there: number;
  coming: number;
  /** How many it takes yet to be one more than the enemies, with those that fight on the shore itself. */
  lacks: number;
  /** Valuable ports elsewhere that have a division: the staff calls one in each not away. */
  ports: number;
}

/** A front that takes more than so many provinces back is a war of its own, not what a landing left. */
const LANDING = 20;

const coastOf = (front: Mission) => new Set([...front.ports, ...front.coast, ...borderCells(front)]);

/**
 * The enemies that a front with a coast meets, in the order in which the staff sends divisions: those who have landed,
 * then those off each shore, the most first. One at sea may be off several: it counts for the one where most of the
 * army's divisions are told to stand, as nobody else says which one the staff has them wait at.
 */
export function alarms(store: Store, army: Army, troops: readonly Division[]): Alarm[] {
  const st = store.static;
  const front = army.queue[0];
  if (!st || !army.running || army.destination !== undefined || front?.kind !== MissionKind.FRONT) return [];
  if (!front.ports.length && !front.coast.length) return [];
  const coast = coastOf(front);
  const sent = troops.filter((d) => d.post >= 0 && !d.retreating);
  const count = (p: number) => sent.filter((d) => d.post === p).length;
  // Of shores that are alike it is the one with a hub, as for the staff.
  const hub = (p: number) => Number(store.provinces[p].hub > 0);
  const lost = new Set(foothold(store, front));
  // Who is in a province of ours came by sea, unless land of others that they may have walked from is next to it.
  const walks = (p: number) => st.neighbours[p].some((q) => st.passable(q) && !lost.has(q) && store.provinces[q].controller !== store.factionId);
  const [landed, afloat] = [new Map<number, number>(), new Map<number, number>()];
  const add = (to: Map<number, number>, p: number) => to.set(p, (to.get(p) ?? 0) + 1);
  for (const d of store.divisions) {
    // One that retreats from our land is on its way out.
    if (d.own || store.isShip(d) || (d.retreating && !lost.has(d.province))) continue;
    if (lost.has(d.province) || (store.provinces[d.province].controller === store.factionId && !walks(d.province))) add(landed, d.province);
    const off = st.isSea(d.province) ? st.lanes[d.province].filter((p) => coast.has(p)) : [];
    if (off.length) add(afloat, off.reduce((a, b) => ((count(b) - count(a) || hub(b) - hub(a)) > 0 ? b : a)));
  }
  const meet = (at: number, ashore: boolean, foes: number, cells: Set<number>, more = 0): Alarm => {
    const met = sent.filter((d) => cells.has(d.post));
    const there = met.filter((d) => d.province === d.post).length;
    const ports = army.due.filter((p) => !cells.has(p) && count(p) > 0).length;
    return { at, ashore, foes, there, coming: met.length - there, lacks: Math.max(0, foes + more + 1 - met.length), ports };
  };
  // Each piece of land that they hold or fight on is met by itself.
  const theirs = new Set([...lost, ...landed.keys()]);
  const fighting = new Map(landed);
  const out: Alarm[] = [];
  while (landed.size) {
    const piece = new Set([landed.keys().next().value!]);
    for (const p of piece) for (const q of st.neighbours[p]) if (theirs.has(q)) piece.add(q);
    const here = [...piece].filter((p) => landed.has(p));
    const at = here.reduce((a, b) => (landed.get(b)! - landed.get(a)! || a - b) > 0 ? b : a);
    const foes = here.reduce((n, p) => n + landed.get(p)!, 0);
    const around = [...piece].filter((p) => lost.has(p)).flatMap((p) => st.neighbours[p]);
    const cells = new Set([...around, ...here].filter((p) => store.provinces[p].controller === store.factionId));
    out.push(meet(at, true, foes, cells));
    for (const p of here) landed.delete(p);
  }
  out.sort((a, b) => b.foes - a.foes || a.at - b.at);
  const shores = [...afloat].map(([shore, foes]) => meet(shore, false, foes, new Set([shore]), fighting.get(shore)));
  return [...out, ...shores.sort((a, b) => b.foes - a.foes || a.at - b.at)];
}

/**
 * The two largest landings and the most of those at sea in words; empty without any. The staff sends one more than the enemies in
 * sight, if it has them: if not, it says who keeps the ports meanwhile.
 */
export function alarmText(all: readonly Alarm[], nameOf: (province: number) => string): string {
  const told = [...all.filter((a) => a.ashore).slice(0, 2), ...all.filter((a) => !a.ashore).slice(0, 1)];
  const lines = told.map((a) => S.alarm.text(a.ashore, a.foes, nameOf(a.at), a.there, a.coming, a.lacks));
  const short = told.filter((a) => a.lacks);
  const ports = short.length ? Math.min(...short.map((a) => a.ports)) : 0;
  return lines.join(" / ") + (ports ? S.alarm.ports(ports) : "");
}

/**
 * The enemy's land that a front with a coast has a border with, if it is no more than a landing may have taken, and
 * not on land that is another nation's: half of all it has is there, or it has more there than we do, in provinces and
 * as a share of all it has. Then it is we who landed.
 */
export function foothold(store: Store, front: Mission | undefined): number[] {
  const st = store.static;
  if (!st || front?.kind !== MissionKind.FRONT || (!front.ports.length && !front.coast.length)) return [];
  const found = new Set(front.borders.map((b) => b.hostile));
  for (const p of found) {
    if (found.size > LANDING) return [];
    for (const q of st.neighbours[p]) if (st.passable(q) && store.provinces[q].controller !== store.factionId) found.add(q);
  }
  if (!found.size || found.size > LANDING) return [];
  const mass = new Set(found);
  for (const p of mass) for (const q of st.neighbours[p]) if (st.passable(q)) mass.add(q);
  const of = (nation: number, cells: Iterable<number>) => [...cells].filter((p) => store.provinces[p].controller === nation).length;
  const all = (nation: number) => of(nation, store.provinces.keys());
  const [ours, ourAll] = [of(store.factionId, mass), all(store.factionId)];
  for (const nation of new Set([...found].map((p) => store.provinces[p].controller))) {
    if (!nation) continue;
    const here = of(nation, mass);
    if (here * 2 >= all(nation) || (here > ours && here * ourAll > ours * all(nation))) return [];
  }
  return [...found].sort((a, b) => a - b);
}

/** A piece of the enemy's land that a front only stands around: it holds its line, and takes nothing back. */
export interface Held {
  /** The province in it that is worth the most. */
  province: number;
  cells: number[];
  /** Another corps is at it already. */
  under: boolean;
  /** A sweep of our land takes it: not so if it is the mainland of its nation, or not shut in. */
  sweeps: boolean;
}

/** The pieces of it, the one worth the most first. */
export function heldLands(store: Store, front: Mission | undefined): Held[] {
  const st = store.static;
  const left = new Set(foothold(store, front).filter((p) => store.provinces[p].controller));
  if (!st || !left.size) return [];
  const worth = (p: number) => 10 * store.provinces[p].factory + store.provinces[p].hub;
  const better = (a: number, b: number) => worth(b) - worth(a) || Number(!!st.provinces[b].name) - Number(!!st.provinces[a].name) || a - b;
  const at = new Set(store.armies.filter((a) => a.running && a.destination === undefined && a.queue[0]?.kind !== MissionKind.FRONT).flatMap((a) => a.queue[0]?.targets ?? []));
  const out: Held[] = [];
  for (const first of left) {
    const piece = new Set([first]);
    for (const p of piece) for (const q of st.neighbours[p]) if (left.has(q)) piece.add(q);
    for (const p of piece) left.delete(p);
    const cells = [...piece].sort((a, b) => a - b);
    const ours = cells.flatMap((p) => st.neighbours[p]).find((p) => store.provinces[p].controller === store.factionId);
    const swept = ours === undefined ? null : sweepFrom(store, ours);
    out.push({
      province: [...cells].sort(better)[0], cells,
      under: cells.every((p) => at.has(p)), sweeps: !!swept && cells.every((p) => swept.has(p)),
    });
  }
  return out.sort((a, b) => better(a.province, b.province));
}

/** What a sweep from here would go for, as the staff says. Asked anew only when land has changed hands. */
function sweepFrom(store: Store, from: number): ReadonlySet<number> {
  let last = sweeps.get(store);
  if (!last || last.control.length !== store.provinces.length || store.provinces.some((p, i) => p.controller !== last!.control[i])) {
    last = { control: store.provinces.map((p) => p.controller), from: new Map() };
    sweeps.set(store, last);
  }
  let targets = last.from.get(from);
  if (!targets) {
    const mission = store.designate({ kind: TaskKind.DESTROY, provinces: [from] });
    targets = new Set(mission?.kind === MissionKind.SWEEP ? mission.targets : []);
    if (mission !== undefined) last.from.set(from, targets); // the staff may not be there yet
  }
  return targets;
}
const sweeps = new WeakMap<Store, { control: number[]; from: Map<number, ReadonlySet<number>> }>();
