// What a corps or a field army is at, and what it waits for: the word on its card and the line of
// its orders. Knows the store, not the DOM.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { Stance } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, MissionKind, Wait } from "./gen/sandtable/v1/staff_pb";
import { alarms, alarmText } from "./alarm";
import { convoyText, standsAtSea } from "./fleets";
import { placeName } from "./names";
import { remedyText } from "./lack";
import { independent } from "./ops";
import { doing, leftOut } from "./roster";
import type { Army, Division, Escort, Store } from "./store";
import { S, waitLabel } from "./strings";

export interface Standing {
  /** A word or two for the card. */
  short: string;
  /** The same at length. */
  text: string;
  /** It does not do what it was told: it waits for the player, or for something to change. */
  waits: boolean;
  /** How many of its divisions are cut off from supply, whatever it is at, if any. They are to be told of before a battle wears them. */
  cut?: number;
  /** What there is to do about those, at length. */
  cutText?: string;
}

/** The divisions that follow the orders of a corps or a field army, as far as they have no direct order. */
export function followers(store: Store, army: Army, plans: readonly Army[]): Division[] {
  const corps = army.field
    ? new Set(plans.filter((a) => a.parent === army.id && !independent(a)).map((a) => a.id))
    : new Set([army.id]);
  return store.divisions.filter((d) => d.own && corps.has(d.army));
}

/** Whether all that a corps or a field army leads stand at sea, where they can go on with no operation. */
export function isAtSea(store: Store, army: Army, plans: readonly Army[]): boolean {
  const led = followers(store, army, plans).filter((d) => !d.retreating && !leftOut(store, d));
  return led.length > 0 && led.every((d) => standsAtSea(store, d));
}

/** The divisions of a corps, or of all the corps of a field army, that go by orders the player gave them directly. */
export function directlyLed(store: Store, army: Army, plans: readonly Army[]): number[] {
  const corps = army.field ? new Set(plans.filter((a) => a.parent === army.id).map((a) => a.id)) : new Set([army.id]);
  return store.divisions.filter((d) => d.own && corps.has(d.army) && !d.retreating && doing(store, d).direct).map((d) => d.id);
}

/** The divisions of a corps, or of all the corps of a field army, that stand by themselves while the others gather. */
export function standApart(store: Store, army: Army, plans: readonly Army[]): number[] {
  const corps = army.field ? new Set(plans.filter((a) => a.parent === army.id).map((a) => a.id)) : new Set([army.id]);
  return store.divisions.filter((d) => corps.has(d.army) && leftOut(store, d)).map((d) => d.id);
}

/** How many of them still recover before they can set out to attack. Those that are cut off from supply do not. */
function recovering(store: Store, army: Army, plans: readonly Army[]): number {
  const st = store.static!;
  const ready = (d: Division) => {
    if (d.halt === Halt.ORGANIZATION) return false;
    if (army.destination !== undefined) return true; // on a march all go by the same
    const type = st.unitTypes[d.type];
    const stance = st.stance(plans.find((a) => a.id === d.army)?.commander ?? 0);
    const needs = st.thresholds[Math.max(0, stance - Stance.CAUTIOUS)];
    return !type || !needs || (d.org * 1000 >= needs.minOrg * type.maxOrg && d.strength * 1000 >= needs.minStrength * type.maxStrength);
  };
  return followers(store, army, plans).filter((d) => d.lack !== Lack.CUT && !d.retreating && !doing(store, d).direct && !ready(d)).length;
}

/** Whether some of what an operation is about lies on the same land as a division of it, whoever holds what is between. Undefined if it is about nothing, or has nobody. */
function overLand(store: Store, army: Army, plans: readonly Army[]): boolean | undefined {
  const st = store.static!;
  const mission = army.destination === undefined ? army.queue[0] : undefined;
  if (!mission) return undefined;
  const led = followers(store, army, plans).filter((d) => !d.retreating && !doing(store, d).direct);
  if (!led.length) return undefined;
  const goals = new Set([...mission.targets, ...mission.borders.map((b) => b.hostile), ...mission.ports, ...mission.coast]);
  if (!goals.size) return undefined;
  const land = new Set(led.map((d) => d.province).filter((p) => st.passable(p)));
  for (const p of land) {
    if (goals.has(p)) return true;
    for (const q of st.neighbours[p]) if (st.passable(q)) land.add(q);
  }
  return false;
}

/** What a corps is at some of whose divisions cross the sea along with warships, or null. */
function escorted(store: Store, army: Army): (Standing & { all: boolean }) | null {
  const all = army.field ? [] : store.divisions.filter((d) => d.own && d.army === army.id).map((d) => d.id);
  // Who was driven back does not cross any more.
  const crosses = (id: number) => all.includes(id) && !standsAtSea(store, store.division(id)!);
  const counted = store.escorts.map((e) => ({ e, n: e.troops.filter(crosses).length }));
  const { e, n } = counted.reduce((a, b) => (b.n > a.n ? b : a), { e: undefined as Escort | undefined, n: 0 });
  if (!e || !n) return null;
  const some = n < all.length ? n : 0;
  const text = S.standing.convoy(convoyText(store, { ...e, troops: e.troops.filter(crosses) }).text);
  return { short: e.sailing ? S.standing.escorted(some) : S.standing.assembling(some), text, waits: false, all: !some };
}

/** Whether divisions of a corps are on their way. Those whose warships were given away stand, though the server has yet to hear it. */
const walks = (store: Store, army: Army) => store.divisions.some((d) => d.own && d.army === army.id && !d.retreating && !d.unguarded && d.path.length > 0);

/** What is known of a corps that somebody else leads: their plan, and not what its divisions were told one by one. */
function ofOthers(store: Store, army: Army, plans: readonly Army[]): Standing {
  const { wait, destination } = army;
  if (army.unknown) return { short: "", text: "", waits: false };
  const kind = destination === undefined ? army.queue[0]?.kind : undefined;
  // At length it would say what to press, which is not for this player to do.
  if (wait !== Wait.UNSPECIFIED) return { short: S.standing.short[wait], text: S.standing.short[wait], waits: true };
  if (destination !== undefined) return { short: S.standing.gathering, text: S.standing.gathering, waits: false };
  if (kind !== undefined) return { short: S.mission[kind], text: S.running, waits: false };
  const parent = plans.find((a) => a.id === army.parent);
  const short = parent && independent(parent) ? S.followsField : walks(store, army) ? S.roster.doing.moving : S.holding;
  return { short, text: short, waits: false };
}

export function standing(store: Store, army: Army, plans: readonly Army[]): Standing {
  if (store.holderOf(army)) return ofOthers(store, army, plans);
  const { urgent, ...own } = withoutConvoy(store, army, plans);
  const convoy = escorted(store, army);
  if (!convoy) return own;
  const { all, ...crossing } = convoy;
  // Of a few that cross it is told at length only, if the others wait for something or an enemy comes at them.
  // That nobody is left to go may well be since they cross.
  const others = !all && (urgent || (own.waits && army.wait !== Wait.NO_DIVISIONS));
  return others ? { ...own, text: `${own.text} · ${convoy.short}` } : { ...crossing, ...(own.cut && { cut: own.cut, cutText: own.cutText }) };
}

/** Whether it waits for its divisions to recover: that they do not where no supply gets to is told of with it. */
const rests = ({ wait, destination }: Army): boolean => wait === Wait.RECOVERING || (wait === Wait.PARTIAL && destination !== undefined);

/** The divisions of a corps, or of all the corps of a field army, that are cut off from supply. */
function cutOffIn(store: Store, army: Army, plans: readonly Army[]): Division[] {
  const corps = new Set(army.field ? plans.filter((a) => a.parent === army.id).map((a) => a.id) : [army.id]);
  return store.divisions.filter((d) => d.lack === Lack.CUT && d.own && corps.has(d.army));
}

/** The same but for its convoys. The word for the card stays as it is where some are cut off: a card that grew would push the others from under the pointer. */
function withoutConvoy(store: Store, army: Army, plans: readonly Army[]): Standing & { urgent?: boolean } {
  const those = cutOffIn(store, army, plans);
  const cut = those.length;
  if (!cut) return atWork(store, army, plans);
  const remedy = remedyText(store, those);
  const told = atWork(store, army, plans, cut, remedy);
  const cutText = S.standing.cutText(cut, remedy);
  return {
    ...told,
    cut,
    cutText,
    text: rests(army) ? told.text : `${told.text} · ${cutText}`,
  };
}

/** The same but for its divisions that cross the sea along with warships. `urgent`: an enemy comes at it. */
function atWork(store: Store, army: Army, plans: readonly Army[], cut = 0, remedy = ""): Standing & { urgent?: boolean } {
  const { wait, destination } = army;
  const kind = destination === undefined ? army.queue[0]?.kind : undefined;
  // At sea it can go on with nothing, so to start its operations is no help.
  if (wait === Wait.PAUSED && isAtSea(store, army, plans) && (army.queue.length || army.parent)) return { short: S.roster.doing.adrift, text: S.standing.mooredText, waits: true };
  if (wait === Wait.PAUSED && army.gathered && (army.queue.length || army.parent)) return { short: S.standing.gathered, text: army.queue.length ? S.standing.gatheredText : S.standing.stayedText, waits: true };
  // Not some of them: all are at sea, where an operation calls nobody.
  if (wait === Wait.APART && isAtSea(store, army, plans)) {
    const led = followers(store, army, plans).filter((d) => !d.retreating);
    return { short: S.roster.doing.adrift, text: S.standing.adrift(led.length), waits: true };
  }
  if (wait !== Wait.UNSPECIFIED) {
    const n = rests(army) ? recovering(store, army, plans) : 0;
    const over = wait === Wait.NO_PATH ? overLand(store, army, plans) : undefined;
    const text = over ? S.noWayByLand(kind === MissionKind.OCCUPY) : over === false ? S.standing.overseasText : waitLabel(wait, kind, n, rests(army) ? cut : 0, remedy);
    let short = over === false ? S.standing.overseas : S.standing.short[wait];
    if (wait === Wait.RECOVERING && (n || cut)) short = S.standing.recovering(n, cut);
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
    return { short, text: alarmText(all, nameOf) || S.running, waits: false, ...(all.length && { urgent: true }) };
  }
  const parent = plans.find((a) => a.id === army.parent);
  const short = parent && independent(parent) ? S.followsField : S.holding;
  // A right click sends the divisions, not the corps: it has nothing to do, but it does not stand still.
  const sent = short === S.holding ? store.divisions.filter((d) => d.own && d.army === army.id && !d.retreating) : [];
  // Those that wait at sea for warships to go on with have their order: the convoy is told of.
  const awaited = new Set(store.escorts.filter((e) => !e.sailing).flatMap((e) => e.troops));
  const afloat = sent.filter((d) => store.afloat(d) && !awaited.has(d.id));
  const { sailing, adrift } = S.standing;
  const stops = afloat.filter((d) => d.halt !== Halt.UNSPECIFIED || (!d.path.length && !d.waypoints.length));
  if (stops.length) {
    const unfit = stops.every((d) => d.halt !== Halt.UNSPECIFIED);
    return { short: S.roster.doing[unfit ? "unfit" : "adrift"], text: adrift(stops.length), waits: true };
  }
  if (afloat.length) return { short: sailing, text: sailing, waits: false };
  if (sent.some((d) => store.attacks(d))) return { short: S.roster.doing.fighting, text: S.roster.doing.fighting, waits: false };
  // The card of a partner says the same of it.
  if (store.charge && short === S.holding && walks(store, army)) return { short: S.roster.doing.moving, text: S.roster.doing.moving, waits: false };
  return { short, text: short, waits: false };
}
