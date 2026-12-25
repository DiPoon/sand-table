// What a corps or a field army is at, and what it waits for: the word on its card and the line of
// its orders. Knows the store, not the DOM.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind, Stance, Wait } from "./gen/sandtable/v1/staff_pb";
import { alarms, alarmText } from "./alarm";
import { placeName } from "./names";
import { independent } from "./ops";
import { doing } from "./roster";
import type { Army, Division, Store } from "./store";
import { S, waitLabel } from "./strings";

export interface Standing {
  /** A word or two for the card. */
  short: string;
  /** The same at length. */
  text: string;
  /** It does not do what it was told: it waits for the player, or for something to change. */
  waits: boolean;
}

/** The divisions that follow the orders of a corps or a field army, as far as they have no direct order. */
export function followers(store: Store, army: Army, plans: readonly Army[]): Division[] {
  const corps = army.field
    ? new Set(plans.filter((a) => a.parent === army.id && !independent(a)).map((a) => a.id))
    : new Set([army.id]);
  return store.divisions.filter((d) => d.own && corps.has(d.army));
}

/** The divisions of a corps, or of all the corps of a field army, that go by orders the player gave them directly. */
export function directlyLed(store: Store, army: Army, plans: readonly Army[]): number[] {
  const corps = army.field ? new Set(plans.filter((a) => a.parent === army.id).map((a) => a.id)) : new Set([army.id]);
  return store.divisions.filter((d) => d.own && corps.has(d.army) && !d.retreating && doing(store, d).direct).map((d) => d.id);
}

/** How many of them still recover before they can set out to attack. */
function recovering(store: Store, army: Army, plans: readonly Army[]): number {
  const st = store.static!;
  const ready = (d: Division) => {
    if (d.halt === Halt.ORGANIZATION) return false;
    if (army.destination !== undefined) return true; // on a march all go by the same
    const type = st.unitTypes[d.type];
    const stance = plans.find((a) => a.id === d.army)?.stance ?? Stance.BALANCED;
    const needs = st.thresholds[Math.max(0, stance - Stance.CAUTIOUS)];
    return !type || !needs || (d.org * 1000 >= needs.minOrg * type.maxOrg && d.strength * 1000 >= needs.minStrength * type.maxStrength);
  };
  return followers(store, army, plans).filter((d) => !d.retreating && !doing(store, d).direct && !ready(d)).length;
}

/** Whether some of what an operation is about lies on the same land as a division of it, whoever holds what is between. */
function overLand(store: Store, army: Army, plans: readonly Army[]): boolean {
  const st = store.static!;
  const mission = army.destination === undefined ? army.queue[0] : undefined;
  if (!mission) return false;
  const led = followers(store, army, plans).filter((d) => !d.retreating && !doing(store, d).direct);
  const goals = new Set([...mission.targets, ...mission.borders.map((b) => b.hostile), ...mission.ports, ...mission.coast]);
  const land = new Set(led.map((d) => d.province).filter((p) => st.passable(p)));
  for (const p of land) {
    if (goals.has(p)) return true;
    for (const q of st.neighbours[p]) if (st.passable(q)) land.add(q);
  }
  return false;
}

export function standing(store: Store, army: Army, plans: readonly Army[]): Standing {
  const { wait, destination } = army;
  const kind = destination === undefined ? army.queue[0]?.kind : undefined;
  if (wait === Wait.PAUSED && army.gathered && (army.queue.length || army.parent)) return { short: S.standing.gathered, text: army.queue.length ? S.standing.gatheredText : S.standing.stayedText, waits: true };
  if (wait !== Wait.UNSPECIFIED) {
    const n = wait === Wait.RECOVERING || (wait === Wait.PARTIAL && destination !== undefined) ? recovering(store, army, plans) : 0;
    const text = wait === Wait.NO_PATH && overLand(store, army, plans) ? S.noWayByLand(kind === MissionKind.OCCUPY) : waitLabel(wait, kind, n);
    let short = S.standing.short[wait];
    if (wait === Wait.RECOVERING && n) short = S.standing.recovering(n);
    else if (wait === Wait.PARTIAL && destination !== undefined) short = S.standing.gathering;
    else if (wait === Wait.NO_TARGETS && (kind === MissionKind.MAINLAND || kind === MissionKind.POCKET)) short = S.standing.leaving;
    return { short, text, waits: true };
  }
  if (destination !== undefined) return { short: S.standing.gathering, text: S.standing.gathering, waits: false };
  if (kind !== undefined) {
    const all = alarms(store, army, followers(store, army, plans));
    const nameOf = (p: number) => placeName(store.static, p);
    const goes = all.find((alarm) => alarm.coming);
    const short = goes ? S.alarm.short(goes.coming, nameOf(goes.at)) : S.mission[kind];
    return { short, text: alarmText(all, nameOf) || S.running, waits: false };
  }
  const parent = plans.find((a) => a.id === army.parent);
  const short = parent && independent(parent) ? S.followsField : S.holding;
  return { short, text: short, waits: false };
}
