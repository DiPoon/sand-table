// Fleets: warships that the player orders together. Only the staff knows of them (docs/operations.md
// section 5.8). Where a list of corps is asked for, a fleet stands among them by a number of its own.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { placeName } from "./names";
import type { Division, Escort, Fleet, Store } from "./store";
import { S } from "./strings";

/** As many as there are number keys. The staff has the same limit. */
export const MAX_FLEETS = 9;

/** Stands for the warships in no fleet where a list of corps is asked for. Fleet n is n above it. */
export const FLEET = Number.MIN_SAFE_INTEGER;

/** Whether this stands for a fleet, or for the warships in none, rather than for a corps. */
export const isFleet = (group: number) => group < FLEET + 2 ** 20; // those who lead the nation too have theirs above nine

/** The number of the fleet that this stands for, 0 for the warships in none. */
export const fleetNumber = (group: number) => group - FLEET;

/** What stands for the fleet a warship is in. */
export function fleetOf(store: Store, ship: Division): number {
  return FLEET + ([...store.fleets, ...store.othersFleets].find((f) => f.ships.includes(ship.id))?.number ?? 0);
}

/** The numbers without a fleet, the lowest first. */
export function vacantFleets(store: Store): number[] {
  const numbers = Array.from({ length: MAX_FLEETS }, (_, i) => i + 1);
  return numbers.filter((n) => !store.fleets.some((f) => f.number === n));
}

/** Of these units, the fleets that are all among them, and the units that are in none of those. */
export function wholeFleets(store: Store, ids: Iterable<number>): { fleets: number[]; others: number[] } {
  const left = new Set(ids);
  const whole = store.fleets.filter((f) => f.ships.every((id) => left.has(id)));
  for (const id of whole.flatMap((f) => f.ships)) left.delete(id);
  return { fleets: whole.map((f) => f.number), others: [...left] };
}

/** How long the last of these still marches. */
const left = (store: Store, ids: readonly number[]) =>
  Math.max(0, ...ids.flatMap((id) => store.division(id) ?? []).map((d) => store.static!.ticks(d.type, d.province, d.path, d.progress)));

/**
 * Whether a division stands at sea and waits for nobody: it was sent no further, or driven back from the shore that it was to
 * land on, and goes on only when it is sent again. One that is too worn to land keeps its way, and one that was driven back is
 * still counted among those that its corps gathers or that warships went with: neither will bring it ashore.
 */
export function standsAtSea(store: Store, d: Division): boolean {
  const stands = (!d.path.length || d.halt !== Halt.UNSPECIFIED) && !d.waypoints.length;
  if (!d.own || d.retreating || !stands || !store.afloat(d) || store.isShip(d)) return false;
  // There the rest of its corps comes, or of its convoy.
  const corps = store.army(d.army);
  const gathers = [corps, corps && store.army(corps.parent)].some((a) => a?.destination === d.province);
  return !gathers && !store.escorts.some((e) => !e.sailing && e.troops.includes(d.id));
}

/** What a convoy is at, `short` for a card. */
export function convoyText(store: Store, { ships, troops, gather, to, sailing }: Escort): { short: string; text: string; stuck: boolean } {
  // Those that were driven back to the sea stay there until they are sent again, and the warships with them.
  const waiting = troops.flatMap((id) => store.division(id) ?? []);
  if (sailing && waiting.length && waiting.every((d) => standsAtSea(store, d))) {
    return { short: S.lanes.drivenBack(0), text: S.lanes.drivenBack(waiting.length), stuck: true };
  }
  const ticks = left(store, sailing ? troops : [...troops, ...ships]);
  const at = placeName(store.static, sailing ? to : gather);
  // The last of them are on the shore already, but it is not theirs yet: nobody knows how long that takes, whether or not they go on from there.
  const storms = sailing && !waiting.some((d) => store.afloat(d) && d.path.length) && waiting.find((d) => store.attacks(d));
  if (storms) {
    const shore = placeName(store.static, storms.province);
    return { short: S.lanes.storming(0, shore), text: S.lanes.storming(troops.length, shore), stuck: false };
  }
  const { escorting, gathering } = S.lanes;
  return { short: (sailing ? escorting : gathering)(0, at, ticks), text: (sailing ? escorting : gathering)(troops.length, at, ticks), stuck: false };
}

/** What those of a fleet that go after an enemy are doing, or "". */
function chasing(store: Store, { ships }: Fleet): string {
  const chase = store.chases.find((c) => c.ships.some((id) => ships.includes(id)));
  if (!chase) return "";
  const gone = chase.ships.filter((id) => ships.includes(id));
  return S.lanes.chasing(placeName(store.static, chase.at), left(store, gone), gone.length < ships.length ? gone.length : 0, chase.wait && { beaten: chase.wait.beaten, ticks: Math.max(0, chase.wait.until - store.tick) });
}

/** Whether warships of the fleet go after an enemy or along with divisions: until that is over it keeps no watch. */
export const isLed = (store: Store, { ships }: Fleet) =>
  [...store.chases, ...store.escorts].some((order) => order.ships.some((id) => ships.includes(id)));

/**
 * What an `X` for these whole `fleets` and `others`, warships on their own among them, comes to. One press takes back a
 * chase or an escort and the next one the watch (docs/operations.md section 5.10): of a watching fleet some of whose
 * picked warships are out so, the rest waits for the next press. `called`: those of the others to call off now; `led`: the
 * fleets that go home to their watch; `dropped`: those that keep it no more, as warships were picked out of them.
 */
export function calledOff(store: Store, fleets: readonly number[], others: readonly number[]): { called: number[]; led: number[]; dropped: number[] } {
  const out = new Set([...store.chases, ...store.escorts].flatMap((order) => order.ships));
  const watching = store.fleets.filter((f) => f.watch);
  const partly = watching.filter((f) => f.ships.some((id) => others.includes(id) && out.has(id)));
  const called = others.filter((id) => out.has(id) || !partly.some((f) => f.ships.includes(id)));
  const led = watching.filter((f) => partly.includes(f) || (fleets.includes(f.number) && isLed(store, f)));
  const dropped = watching.filter((f) => !partly.includes(f) && f.ships.some((id) => called.includes(id) && !store.division(id)?.retreating));
  return { called, led: led.map((f) => f.number), dropped: dropped.map((f) => f.number) };
}

/** How many divisions that gather to cross the sea with warships would stay without them, if all that `goes` went to somebody else and the rest did not. */
export function splitOff(store: Store, goes: (d: Division) => boolean): number {
  let stay = 0;
  for (const { ships, troops, sailing } of store.escorts) {
    if (sailing) continue;
    // Those given and those kept each go on with the warships on their side, if there are any.
    for (const given of [true, false]) {
      const here = (id: number) => !!store.division(id) && goes(store.division(id)!) === given;
      if (!ships.some(here)) stay += troops.filter(here).length;
    }
  }
  return stay;
}

/** For how long after an enemy sailed on, in milliseconds, a click on the sea where it was is still meant for it. */
const SLIP = 1000;

/** The enemies at sea that can be gone after, and where they were a moment ago: a click comes later than the eye. */
export class Prey {
  private seen = new Map<number, number>();
  /** Those that sailed on, or out of sight: from where, and when. At high speed one passes several seas in that time. */
  private slipped = new Map<number, { from: number; at: number }[]>();

  reset() {
    this.seen.clear();
    this.slipped.clear();
  }

  /** After each view. `now`: the time on the wall. */
  observe(store: Store, now: number) {
    const st = store.static!;
    const before = this.seen;
    this.seen = new Map(store.divisions.filter((d) => !d.own && !d.retreating && st.isSea(d.province)).map((d) => [d.id, d.province]));
    const down = new Set(store.lastRemoved.filter((r) => r.destroyed).map((r) => r.id));
    for (const [id, from] of before) {
      if (this.seen.get(id) === from) continue;
      if (this.seen.has(id) || !(store.division(id) || down.has(id))) this.slipped.set(id, [...(this.slipped.get(id) ?? []), { from, at: now }]); // else it is beaten, or ashore
      else this.slipped.delete(id);
    }
    for (const [id, all] of this.slipped) {
      const late = all.filter(({ at }) => now - at <= SLIP);
      if (late.length) this.slipped.set(id, late);
      else this.slipped.delete(id);
    }
  }

  /** Those that an order to this sea is about, and where most of them are. */
  at(store: Store, sea: number, now: number): { ids: number[]; sea: number } {
    if (!store.static!.isSea(sea)) return { ids: [], sea };
    const there = store.divisionsIn(sea).filter((d) => !d.own && !d.retreating).map((d) => d.id);
    if (there.length) return { ids: there, sea };
    const ids = [...this.slipped].filter(([, all]) => all.some((s) => s.from === sea && now - s.at <= SLIP)).map(([id]) => id).sort((a, b) => a - b);
    const inSight = ids.filter((id) => this.seen.has(id));
    const seas = new Map<number, number>();
    for (const id of inSight.length ? inSight : ids) {
      const at = this.seen.get(id) ?? this.slipped.get(id)!.at(-1)!.from; // out of sight, where it was last
      seas.set(at, (seas.get(at) ?? 0) + 1);
    }
    return { ids, sea: [...seas].sort((a, b) => b[1] - a[1] || a[0] - b[0])[0]?.[0] ?? sea };
  }
}

/** What a fleet that crosses the sea with divisions, chases an enemy or keeps the sea lanes is doing, or "" for one that does none of it. `short`: the same for its card. `stuck`: it waits for the player. */
export function watchOf(store: Store, fleet: Fleet): { text: string; short?: string; stuck: boolean } {
  const { watch } = fleet;
  const after = chasing(store, fleet);
  const convoy = store.escorts.find((e) => e.ships.some((id) => fleet.ships.includes(id)));
  if (convoy) return convoyText(store, convoy);
  if (after) return { text: after, stuck: false };
  if (!watch) return { text: "", stuck: false };
  if (watch.out >= 0) return { text: S.lanes.out(placeName(store.static, watch.out)), stuck: false };
  if (outside(store, fleet).length) return { text: outsideText(store, fleet, S.lanes.outside), short: S.lanes.outsideShort, stuck: true };
  const berth = stranded(store, fleet).length ? "" : berthText(store, fleet);
  if (berth) return { text: berth, stuck: false };
  if (watch.barred) return { text: S.lanes.shutOut, stuck: true };
  if (spent(store, fleet)) return { text: S.lanes.spent, stuck: true };
  if (stranded(store, fleet).length) return { text: strandedText(store, fleet, S.lanes.stranded), short: S.lanes.strandedShort, stuck: true };
  if (apart(store, fleet).length) return { text: about(store, apart(store, fleet), S.lanes.apart), short: S.lanes.apartShort, stuck: true };
  if (watch.outmatched.length) {
    const names = [...new Set(watch.outmatched.map((sea) => placeName(store.static, sea)))]; // the open sea has but one
    return { text: S.lanes.outmatched(names[0], names.length - 1), stuck: true };
  }
  const home = placeName(store.static, watch.home);
  const bound = fleet.ships.some((id) => !watch.resting.includes(id) && store.division(id)?.path.length);
  return { text: bound ? S.lanes.bound(home) : S.lanes.on(home), stuck: false };
}

/** How much organization these warships have of all they can have, in percent, and how many are too worn to strike what passes. */
export function organization(store: Store, ships: readonly Division[]): { org: number; weary: number } {
  const most = ships.reduce((n, d) => n + (store.static!.unitTypes[d.type]?.maxOrg ?? 0), 0);
  const org = most ? Math.floor((100 * ships.reduce((n, d) => n + d.org, 0)) / most) : 0;
  return { org, weary: ships.filter((d) => store.isWeary(d)).length };
}

const allRest = ({ ships, watch }: Fleet) => !!watch && ships.every((id) => watch.resting.includes(id));

/**
 * Whether all of it is worn out and its home is by no port, nor does any of it rest off another or go anywhere, so that it will
 * not come back on its own. One that was beaten a moment ago is on no way yet. A fight or an enemy warship at the port holds
 * up the mending only while it lasts.
 */
const spent = (store: Store, fleet: Fleet) =>
  allRest(fleet) && !mends(store, fleet.watch!.home)
  && fleet.ships.flatMap((id) => store.division(id) ?? []).every((d) => !d.retreating && !d.path.length && !mends(store, d.province));

/** Whether this sea is by a port of the player's. */
const mends = (store: Store, sea: number) => store.static!.lanes[sea].some((p) => store.isPort(p));

/** What a fleet that is all worn does about it, or "" if some of it is fit, or if it does nothing and the player has to see to it. */
function berthText(store: Store, fleet: Fleet): string {
  if (!allRest(fleet) || spent(store, fleet)) return "";
  const says = new Set(fleet.ships.flatMap((id) => store.division(id) ?? []).map(({ path, province, retreating }) => {
    const [sea, moves, home] = [path.at(-1) ?? province, path.length > 0, fleet.watch!.home];
    const name = placeName(store.static, sea);
    if (retreating || (moves && sea === home)) return S.lanes.returning;
    if (!mends(store, sea)) return moves ? S.lanes.aside : "";
    return moves ? S.lanes.toRest(name) : sea === home ? S.lanes.resting : S.lanes.restingAt(name);
  }));
  return says.size > 1 ? S.lanes.scattered : [...says][0] ?? "";
}

/** Its worn warships that wait away from home for an enemy to leave the way there (crates/staff/src/watch.rs, `berth`). */
const outside = (store: Store, { ships, watch }: Fleet): Division[] =>
  !watch ? [] : ships.filter((id) => watch.resting.includes(id)).flatMap((id) => store.division(id) ?? [])
    .filter((d) => d.province !== watch.home && !d.retreating && !d.path.length && !mends(store, d.province));

/** Its worn warships that are home, where they do not mend, while the rest of it is fit or mends off a port. */
const stranded = (store: Store, fleet: Fleet): Division[] => {
  const { ships, watch } = fleet;
  if (!watch || mends(store, watch.home) || spent(store, fleet)) return [];
  return ships.filter((id) => watch.resting.includes(id)).flatMap((id) => store.division(id) ?? [])
    .filter((d) => d.province === watch.home && !d.retreating && !d.path.length);
};

/**
 * Its fit warships that wait away from home, while others of them are there or on the way: the staff sends them home only
 * with those that they can beat the enemy with. When all wait it says so itself. One that has just turned back from where it
 * went out is on no way yet either, but then none of them is.
 */
const apart = (store: Store, { ships, watch }: Fleet): Division[] => {
  if (!watch || watch.out >= 0 || watch.barred) return [];
  const fit = ships.filter((id) => !watch.resting.includes(id)).flatMap((id) => store.division(id) ?? []).filter((d) => !d.retreating);
  const waits = fit.filter((d) => !d.path.length && d.province !== watch.home);
  return waits.length < fit.length ? waits : [];
};

type Say = (name: string, others: number, at: string) => string;
const outsideText = (store: Store, fleet: Fleet, say: Say) => about(store, outside(store, fleet), say);
const strandedText = (store: Store, fleet: Fleet, say: Say) => about(store, stranded(store, fleet), say);
const about = (store: Store, [first, ...others]: Division[], say: Say) => {
  return say(first.name, others.length, placeName(store.static, first.province));
};

/** How far a fleet goes out that is told to keep the lanes. The staff says so of one that does (crates/staff/src/watch.rs, `WATCH_REACH`). */
const REACH = 12;

/** The seas that the fleet goes out to, its own among them. */
export function watched(store: Store, { watch }: Fleet): number[] {
  return watch ? around(store, watch.home, watch.reach) : [];
}

/** The seas that it would go out to if it were told to keep the lanes now: from where its first warship lies, or is bound for. */
export function wouldWatch(store: Store, { ships }: Fleet): number[] {
  const lead = store.division(ships[0]);
  return lead ? around(store, lead.waypoints.at(-1) ?? lead.path.at(-1) ?? lead.province, REACH) : [];
}

function around(store: Store, home: number, reach: number): number[] {
  const st = store.static!;
  const far = new Map([[home, 0]]);
  for (const [at, steps] of far) {
    if (steps < reach) for (const next of st.lanes[at]) if (st.isSea(next) && !far.has(next)) far.set(next, steps + 1);
  }
  return [...far.keys()];
}

/**
 * How much of a lane that supplies of the player's go over now is among these seas: of the lanes to each port the longest, and of
 * those the one with the most of it there. `others`: to how many more ports some of the way is. Null if no supplies are at sea.
 */
export function laneWithin(store: Store, seas: ReadonlySet<number>): { port: number; all: number; within: number; others: number } | null {
  const st = store.static!;
  const lanes = new Map<number, { port: number; all: number; within: number }>();
  for (const { path } of store.sends) {
    const at = path.filter((p) => st.isSea(p));
    if (!at.length) continue;
    const port = store.landing(path);
    if (at.length > (lanes.get(port)?.all ?? 0)) lanes.set(port, { port, all: at.length, within: at.filter((p) => seas.has(p)).length });
  }
  const [best] = [...lanes.values()].sort((a, b) => b.within - a.within || b.all - a.all || a.port - b.port);
  return best ? { ...best, others: [...lanes.values()].filter((l) => l.within && l !== best).length } : null;
}

/** Ticks that a sortie is remembered for: as long as what was lost at sea. */
const DAY = 24;

/** Remembers which sorties of the fleets that keep the lanes met no enemy. It knows of those alone that it saw begin. */
export class Sorties {
  private readonly out = new Map<number, { met: boolean }>();
  private readonly vain = new Map<number, number[]>();

  /** Another match, or a connection anew. */
  reset() {
    this.out.clear();
    this.vain.clear();
  }

  observe(store: Store) {
    if (!store.hasPlan) return;
    const enemies = new Set(store.divisions.filter((d) => d.faction !== store.factionId).map((d) => d.province));
    for (const number of [...this.out.keys(), ...this.vain.keys()]) {
      if (store.fleets.some((f) => f.number === number && f.watch)) continue;
      this.out.delete(number);
      this.vain.delete(number);
    }
    for (const { number, ships, watch } of store.fleets) {
      if (!watch) continue;
      const sortie = this.out.get(number);
      if (watch.out >= 0) {
        const met = ships.some((id) => enemies.has(store.division(id)?.province ?? -1));
        this.out.set(number, { met: met || !!sortie?.met });
      } else if (sortie) {
        this.out.delete(number);
        if (!sortie.met) this.vain.set(number, [...(this.vain.get(number) ?? []), store.tick]);
      }
    }
  }

  /** How many times in the last day the fleet came back without having met an enemy. */
  inVain(store: Store, fleet: number): number {
    return (this.vain.get(fleet) ?? []).filter((tick) => store.tick - tick < DAY).length;
  }
}

/** What the watch of a fleet came to in the last day, in lines of text. */
export function watchFacts(store: Store, fleet: Fleet, sorties: Sorties): string[] {
  const led = isLed(store, fleet) ? [watchOf(store, fleet).text] : [];
  if (!fleet.watch) return led;
  const { home } = fleet.watch;
  if (led.length && fleet.ships.every((id) => store.division(id)?.province !== home)) led.push(S.lanes.empty(placeName(store.static, home)));
  const near = new Set(watched(store, fleet));
  const lost = { near: 0, beyond: 0 };
  for (const sea of store.lostSeas()) lost[near.has(sea) ? "near" : "beyond"] += store.lostAt(sea);
  const vain = sorties.inVain(store, fleet.number);
  if (!led.length && outside(store, fleet).length) led.push(outsideText(store, fleet, S.lanes.outside));
  else if (!led.length && stranded(store, fleet).length) led.push(strandedText(store, fleet, S.lanes.stranded));
  else if (!led.length && apart(store, fleet).length) led.push(about(store, apart(store, fleet), S.lanes.apart));
  return [...led, S.lanes.lost(lost.near, lost.beyond), ...(vain ? [S.lanes.vain(vain)] : [])];
}

/** Something the player has to see to: a fleet that waits, and the sea it is about. */
export interface WatchNews {
  text: string;
  /** What keeps it, in a word: the same again is no other news. */
  kind: string;
  fleet: number;
  sea: number;
}

/** Ticks for which nothing of the kind is told of the same fleet again: a match in strength tips back and forth, enemies move. */
const TOLD = 24;

/** News of warships that lie still. */
const STILL = new Set(["outside", "stranded", "apart", "spent"]);

/** Tells what keeps a fleet from its watch, once for each time it does. */
export class FleetWatch {
  private before: Set<string> | null = null;
  private readonly told = new Map<string, number>();
  /** The fleets that lay still in the last view, each with how. */
  private waited = new Set<string>();
  /** What was told of warships that wait for an enemy to leave, until these get to where they wait to go: while it comes and goes they start and stop. */
  private readonly hushed = new Map<string, Set<number>>();

  /** Another match, or a connection anew: what it finds there is not news. */
  reset() {
    this.before = null;
    this.told.clear();
    this.hushed.clear();
  }

  observe(store: Store): WatchNews[] {
    if (!store.hasPlan) return [];
    const now = new Map<string, WatchNews>();
    this.unhush(store);
    for (const fleet of store.fleets) {
      const { number, watch } = fleet;
      if (!watch) continue;
      const name = S.fleet(number);
      for (const sea of watch.outmatched) {
        now.set(`${number} ${sea}`, { text: S.lanes.toldOutmatched(name, placeName(store.static, sea)), fleet: number, sea, kind: "out" });
      }
      const waits = !isLed(store, fleet) && outside(store, fleet)[0];
      if (waits) now.set(`${number} outside`, { text: outsideText(store, fleet, S.lanes.toldOutside), fleet: number, sea: waits.province, kind: "outside" });
      else if (watch.barred && !allRest(fleet)) now.set( // one that waits worn has news of its own, and was only just beaten if it does not wait yet
        `${number} home`, { text: S.lanes.toldShutOut(name), fleet: number, sea: watch.home, kind: "home" });
      else if (!isLed(store, fleet) && watch.out < 0 && stranded(store, fleet).length) now.set(
        `${number} stranded`, { text: strandedText(store, fleet, S.lanes.toldStranded), fleet: number, sea: watch.home, kind: "stranded" });
      else if (!isLed(store, fleet) && apart(store, fleet).length) now.set(
        `${number} apart`, { text: about(store, apart(store, fleet), S.lanes.toldApart), fleet: number, sea: apart(store, fleet)[0].province, kind: "apart" });
      else if (spent(store, fleet)) now.set(`${number} spent`, { text: S.lanes.toldSpent(name), fleet: number, sea: watch.home, kind: "spent" });
    }
    const { before, told } = this;
    this.before = new Set(now.keys());
    const waits = new Set([...now.values()].filter((news) => STILL.has(news.kind)).map((news) => `${news.fleet} ${news.kind}`));
    if (!before) {
      this.waited = waits;
      return [];
    }
    const news = [...now].flatMap(([key, news]) => {
      const { kind } = news;
      if (before.has(key)) return [];
      // One that was beaten a moment ago is on no way either, until the staff has it go somewhere.
      if (STILL.has(kind) && !this.waited.has(`${news.fleet} ${kind}`)) {
        this.before!.delete(key);
        return [];
      }
      const waiting = this.waiting(store, news.fleet, kind);
      const heard = this.hushed.get(`${news.fleet} ${kind}`);
      if (heard && waiting.every((id) => heard.has(id))) return [];
      const last = told.get(`${news.fleet} ${kind}`);
      if (last !== undefined && store.tick < last + TOLD) {
        this.before!.delete(key); // to be told later, if it lasts
        return [];
      }
      told.set(`${news.fleet} ${kind}`, store.tick);
      if (waiting.length) this.hushed.set(`${news.fleet} ${kind}`, new Set(waiting));
      return [news];
    });
    this.waited = waits;
    return news;
  }

  /** The warships that such news is about, if it is that they wait for an enemy to leave. */
  private waiting(store: Store, number: number, kind: string): number[] {
    const fleet = store.fleets.find((f) => f.number === number)!;
    if (kind === "outside") return outside(store, fleet).map((d) => d.id);
    if (kind === "apart") return apart(store, fleet).map((d) => d.id);
    return kind === "home" ? fleet.ships.filter((id) => !fleet.watch!.resting.includes(id)) : [];
  }

  /** Forgets those that got home, or that need not go there as they did: the worn that mend, and the fit that are worn now. */
  private unhush(store: Store) {
    for (const [key, ships] of this.hushed) {
      const [number, kind] = key.split(" ");
      const watch = store.fleets.find((f) => f.number === Number(number))?.watch;
      for (const id of ships) {
        const d = store.division(id);
        const worn = !!watch?.resting.includes(id);
        const waits = !!d && !!watch && d.province !== watch.home && (kind === "outside" ? worn && (d.path.length > 0 || !mends(store, d.province)) : !worn);
        if (!waits) ships.delete(id);
      }
      if (!ships.size) this.hushed.delete(key);
    }
  }
}
