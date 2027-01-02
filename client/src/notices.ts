// What happens on its own and the player should hear of: a division is ready
// or destroyed, a facility is built or taken, the stocks have run dry, a factory stands still for
// want of room. Compares each view with the one before. Knows the store, not the DOM.

import { DefeatCause, RejectReason, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, MissionKind, ProductionProgress, Wait } from "./gen/sandtable/v1/staff_pb";
import { type Advice, adviceFor, cutOff, Survey } from "./lack";
import { standings } from "./outcome";
import { MAX_WAYPOINTS } from "./ops";
import { RAIL_DAY } from "./store";
import { gatheredBy, gathersAt, leftOut } from "./roster";
import type { Army, Division, Rail, Status, Store } from "./store";
import { S } from "./strings";

export type Happening =
  | { kind: "lost"; name: string; province: number; ship: boolean }
  // `big`: how much it weighs, for the few whose loss is told apart from the rest.
  | { kind: "taken"; factory: boolean; hub: boolean; province: number; big?: number }
  // `waits`: its corps gathers at sea and does not call it.
  | { kind: "raised"; name: string; province: number; ship: boolean; waits?: boolean }
  // Such as were there when the player came in: `count` of one corps, the first of them at `province`.
  | { kind: "waiting"; count: number; province: number }
  // No corps that takes new divisions can get any: the first of them, and how many there are.
  | { kind: "unmade"; name: string; count: number; barren: boolean; province?: number }
  | { kind: "built"; facility: WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL; level: number; province: number }
  | { kind: "empty" }
  | { kind: "stopped"; province: number; advice: Advice };

/** Stocks at or below this share of what the hubs hold count as run dry. */
export const DRY = 0.01;
/** They have to come back to this share before running dry is news again. */
export const REFILLED = 0.1;

/**
 * Factories that stand still are news once the nation loses this share of what it could make,
 * averaged over some days: the same share at which the staff builds no more factories. One factory
 * that goes on and off again loses next to nothing, and a few that fill up together run again within
 * a day.
 */
export const LOSS = 0.05;
/** It is over once next to nothing was lost for so many ticks on end. Only then does it start over. */
export const OVER_FOR = 120;
const NOTHING = 0.01;
/** Told again at about twice the loss: the average only nears what is lost. */
const WORSE = 1.75;
/** The average moves this much with each tick. */
const PER_TICK = 1 / 72;
/** For so many ticks it has to be so: a battle or a send that is late passes. */
export const STOPPED_FOR = 6;
/** A hub of this level is that of a capital. */
const CAPITAL = 3;
/** One city with this share of the factory levels the nation started with is a great loss. Of these a nation of Europe has two to six. */
const GREAT = 0.1;
/** Fought over, a city is lost again and again: that is a great loss once in so many ticks. */
export const LOST_AGAIN = 240;

export function runDry(store: Store): boolean {
  const { stock, storage } = store.stockpile();
  return storage > 0 && stock <= storage * DRY;
}

const OUT_OF_REACH: ReadonlySet<ProductionProgress> = new Set([ProductionProgress.NO_HUB, ProductionProgress.BARREN]);

interface Seen {
  divisions: Map<number, { name: string; province: number; ship: boolean }>;
  /** The other divisions of the nation: one of them may be given to the player. */
  others: ReadonlySet<number>;
  /** Of each province three numbers in a row: whether it is the player's, and the levels of its factory and its hub. */
  facilities: Int16Array;
  /** Those the player sees the work on, in the order of the store, and the level of each. */
  rails: { of: Rail[]; levels: Int16Array };
  /** What the production list was building and raising: that it is done is no news. */
  auto: { sites: Set<string>; raised: string[] };
}

/** Late in a match there are thousands of each, and at every tick they are held against those of the last. */
function facilitiesOf(store: Store): Int16Array {
  const all = new Int16Array(3 * store.provinces.length);
  store.provinces.forEach((p, i) => {
    all[3 * i] = Number(!!p.own);
    all[3 * i + 1] = p.factory;
    all[3 * i + 2] = p.hub;
  });
  return all;
}

const railsOf = (store: Store): Seen["rails"] => {
  const of = store.rails.filter((r) => r.work !== undefined);
  const levels = new Int16Array(of.length);
  of.forEach((r, i) => (levels[i] = r.level));
  return { of, levels };
};

const site = (kind: WorkKind, a: number, b: number) => `${kind}:${a}:${b}`;
const recruit = (province: number, type: number, army: number) => `${province}:${type}:${army}`;

export class Watch {
  private seen: Seen | null = null;
  /** When the great losses were last told, by province. */
  private readonly great = new Map<number, number>();
  /** The corps that gather at sea of whose new divisions was told that they wait. */
  private waiting = new Set<number>();
  private dry = true;
  /** For how many views on end the factory of a province stands still for want of room. */
  private stopped = new Map<number, number>();
  /** Those without a way out that were told, and for how many views they have run since. */
  private cutOff = new Map<number, number>();
  /** The share of what could be made that is lost, averaged over some days, and what it was when it was last told. */
  private lost = 0;
  private told = 0;
  /** For how many views on end the loss was news, and for how many it was next to nothing. */
  private heavy = 0;
  private calm = 0;

  /** Since when no corps can get new divisions, and whether that was told. */
  private unmade: { since: number; told: boolean } | null = null;

  /** Starts over from a view that is not the next one: what it shows is no news. What was told in this match stays told. */
  reset() {
    this.seen = null;
  }

  /** Another match. */
  startOver() {
    this.reset();
    this.great.clear();
    this.waiting.clear();
    this.unmade = null;
  }

  /** Those that wait for their corps when the player comes in, of the corps of which it was not told yet. */
  private waitingAlready(store: Store): Happening[] {
    const waiting = new Map<number, Division[]>();
    for (const d of store.divisions) {
      const by = leftOut(store, d) ? gatheredBy(store, d)!.army.id : undefined;
      if (by !== undefined && !this.waiting.has(by)) waiting.set(by, [...(waiting.get(by) ?? []), d]);
    }
    return [...waiting].map(([army, divisions]) => {
      this.waiting.add(army);
      return { kind: "waiting", count: divisions.length, province: divisions[0].province };
    });
  }

  observe(store: Store): Happening[] {
    const last = this.seen;
    const auto = store.works.filter((w) => store.building.byList(w));
    const { stock, storage } = store.stockpile();
    const supplies = !store.worksHolder();
    this.seen = {
      divisions: new Map(store.divisions.filter((d) => store.isMine(d)).map((d) => [d.id, { name: d.name, province: d.province, ship: store.isShip(d) }])),
      others: new Set(store.charge ? store.divisions.filter((d) => d.own && !store.isMine(d)).map((d) => d.id) : []),
      facilities: facilitiesOf(store),
      rails: railsOf(store),
      auto: {
        sites: new Set(auto.filter((w) => w.kind !== WorkKind.RAISE).map((w) => site(w.kind, w.province, w.other))),
        raised: auto.filter((w) => w.kind === WorkKind.RAISE).map((w) => recruit(w.province, w.unitType, w.army)),
      },
    };
    const survey = new Survey(store);
    const full = supplies ? this.watchRoom(store, !last, survey) : [];
    if (!last) {
      this.dry = stock < storage * REFILLED;
      return this.waitingAlready(store);
    }
    const news: Happening[] = [];
    // Each work of the list that is gone accounts for one new division.
    const raised = [...last.auto.raised];
    for (const one of this.seen.auto.raised) {
      const at = raised.indexOf(one);
      if (at >= 0) raised.splice(at, 1);
    }
    const ordered = (d: Division) => {
      const at = raised.indexOf(recruit(d.province, d.type, d.army));
      if (at >= 0) raised.splice(at, 1);
      return at >= 0;
    };
    const built = (facility: WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL, level: number, province: number, other = 0) => {
      if (supplies && !last.auto.sites.has(site(facility, province, other))) news.push({ kind: "built", facility, level, province });
    };
    for (const [id, d] of last.divisions) {
      if (!this.seen.divisions.has(id) && !store.division(id)) news.push({ kind: "lost", ...d }); // not one that somebody else leads now
    }
    const whose = (d: Division) => (leftOut(store, d) ? gatheredBy(store, d) : undefined);
    for (const id of this.waiting) {
      const army = store.army(id);
      if (!army || gathersAt(army) === undefined) this.waiting.delete(id);
    }
    for (const d of store.divisions) {
      if (!store.isMine(d) || last.divisions.has(d.id) || last.others.has(d.id)) continue;
      const [byList, by] = [ordered(d) || !supplies, whose(d)]; // what somebody else raises is no news either
      const waits = by !== undefined && !!store.static?.isSea(by.at);
      // What the list raises is no news, but that it has to be fetched is, once for as long as they gather.
      if (byList && (!waits || this.waiting.has(by.army.id))) continue;
      if (waits) this.waiting.add(by.army.id);
      news.push({ kind: "raised", name: d.name, province: d.province, ship: store.isShip(d), ...(waits && { waits }) });
    }
    const { facilities, rails } = this.seen;
    for (let i = 0; i < facilities.length; i += 3) {
      if (!last.facilities[i]) continue; // a captured facility is no new one
      const province = i / 3;
      const before = { factory: last.facilities[i + 1], hub: last.facilities[i + 2] };
      if (!facilities[i]) {
        if (!before.factory && !before.hub) continue;
        const big = this.weigh(store, province, before);
        news.push({ kind: "taken", factory: before.factory > 0, hub: before.hub > 0, province, ...(big && { big }) });
        continue;
      }
      if (facilities[i + 1] > before.factory) built(WorkKind.FACTORY, facilities[i + 1], province);
      if (facilities[i + 2] > before.hub) built(WorkKind.HUB, facilities[i + 2], province);
    }
    // Both are in the same order: the one before is found on the way.
    let at = 0;
    rails.of.forEach((r, i) => {
      const { of, levels } = last.rails;
      while (at < of.length && (of[at].a < r.a || (of[at].a === r.a && of[at].b < r.b))) at++;
      // A first level shows as 0 while it is under construction.
      if (of[at]?.a === r.a && of[at].b === r.b && rails.levels[i] > levels[at]) built(WorkKind.RAIL, r.level, r.a, r.b);
    });
    news.push(...this.watchReceivers(store));
    if (supplies && !this.dry && runDry(store)) {
      this.dry = true;
      // A list that spends all there is does what it was asked to.
      if (!auto.length) news.push({ kind: "empty" });
    } else if (stock >= storage * REFILLED) this.dry = false;
    news.push(...full.map((province): Happening => ({ kind: "stopped", province, advice: adviceFor(store, province, survey) })));
    return news;
  }

  /** How great a loss this place is, or 0 for one as any other, or that was told not long ago. */
  private weigh(store: Store, province: number, { factory, hub }: { factory: number; hub: number }): number {
    const start = store.static?.faction(store.factionId)?.start.factoryLevels ?? 0;
    const capital = hub >= CAPITAL;
    if (!capital && !(start > 0 && factory >= start * GREAT)) return 0;
    const told = this.great.get(province);
    if (told !== undefined && store.tick >= told && store.tick < told + LOST_AGAIN) return 0;
    this.great.set(province, store.tick);
    return factory + (capital ? 1000 : 0);
  }

  /**
   * That the list makes no divisions since all the corps that take them are out of reach. It is so for as long as a corps
   * crosses the sea, so it is told after a day. What the player called off is no news.
   */
  private watchReceivers(store: Store): Happening[] {
    const { receivers } = store.production;
    const out = receivers.filter((r) => OUT_OF_REACH.has(r.progress));
    if (!out.length || receivers.some((r) => !OUT_OF_REACH.has(r.progress) && r.progress !== ProductionProgress.GIVEN_UP)) {
      this.unmade = null;
      return [];
    }
    this.unmade ??= { since: store.tick, told: false };
    if (this.unmade.told || store.tick - this.unmade.since < RAIL_DAY) return [];
    this.unmade.told = true;
    const [first] = out;
    const province = store.divisions.find((d) => d.own && d.army === first.army)?.province;
    return [{ kind: "unmade", name: store.army(first.army)?.name ?? "", count: out.length, barren: out.every((r) => r.progress === ProductionProgress.BARREN), province }];
  }

  /**
   * The factories that stand still, when that is news, the latest first. Told once much is lost,
   * again when twice as much is, and from the start when it was over for some days. One that has no
   * way out is told at any loss, once: the player has to win the way back. What the first view
   * shows is no news.
   */
  private watchRoom(store: Store, first: boolean, survey: Survey): number[] {
    const full = store.stopped();
    this.stopped = new Map(full.map((p) => [p, (this.stopped.get(p) ?? 0) + 1]));
    const { wasted, potential } = store.books;
    const share = potential > 0 ? wasted / potential : 0;
    const cut = cutOff(store, full, survey);
    for (const [p, ran] of this.cutOff) {
      if (this.stopped.has(p)) this.cutOff.set(p, 0);
      else if (ran + 1 < OVER_FOR) this.cutOff.set(p, ran + 1);
      else this.cutOff.delete(p);
    }
    if (first) {
      this.lost = this.told = share;
      this.cutOff = new Map(cut.map((p) => [p, 0]));
      return [];
    }
    this.lost += (share - this.lost) * PER_TICK;
    this.calm = this.lost < NOTHING ? this.calm + 1 : 0;
    if (this.calm >= OVER_FOR) this.told = 0;
    this.heavy = this.lost >= Math.max(LOSS, WORSE * this.told) ? this.heavy + 1 : 0;
    const latest = () => [...full].sort((a, b) => this.stopped.get(a)! - this.stopped.get(b)! || a - b);
    if (this.heavy >= STOPPED_FOR && full.length) {
      // The average follows the loss only slowly: what it is on its way to is told now.
      this.told = Math.max(this.lost, share);
      this.heavy = 0;
      for (const p of cut) this.cutOff.set(p, 0);
      return latest();
    }
    const news = cut.filter((p) => !this.cutOff.has(p) && this.stopped.get(p)! >= STOPPED_FOR);
    for (const p of news) this.cutOff.set(p, 0);
    // It is told with what it loses, so that the loss is not told once more.
    if (news.length) this.told = Math.max(this.told, share);
    return news;
  }
}

/** The great losses among it in a line of their own, which leads to the greatest; and all the rest. */
export function greatLosses(news: readonly Happening[], nameOf: (province: number) => string): { text: string; province: number; rest: Happening[] } | null {
  const big = news.flatMap((n) => (n.kind === "taken" && n.big ? [{ ...n, big: n.big }] : [])).sort((a, b) => b.big - a.big);
  if (!big.length) return null;
  return { text: S.notice.takenBig(facilities(big[0]), nameOf(big[0].province), big.length - 1), province: big[0].province, rest: news.filter((n) => n.kind !== "taken" || !n.big) };
}

const facilities = ({ factory, hub }: { factory: boolean; hub: boolean }) =>
  factory && hub ? S.notice.both(S.factory, S.supplyHub) : factory ? S.factory : S.supplyHub;

/** The nation is on its way to surrender for want of factories. */
export interface Brink {
  /** What it has left, in permille, and how many more levels it can lose, the last one included. */
  share: number;
  left: number;
  /** 1 to 3: which of the three notices it is. */
  step: 1 | 2 | 3;
}

/**
 * Tells three times that the nation loses its factories: halfway from what it started with to where it surrenders, close to
 * that, and when a single level more is the end. Again only once it was back above the line before that, as in the next match:
 * it starts with all of its factories.
 */
export class BrinkWatch {
  /** Which of them was told last, 0 for none, or undefined before the first view: what that shows is no news. */
  private told: 0 | 1 | 2 | 3 | undefined;

  observe(store: Pick<Store, "static" | "provinces" | "status" | "factionId">): Brink | null {
    const limit = store.static?.surrenderBelow ?? 0;
    const mine = standings(store).find((s) => s.id === store.factionId);
    if (!mine || mine.fallen) return null;
    const { share, left } = mine;
    const [half, close] = [(1000 + limit) / 2, 1.5 * limit];
    const now = left === 1 ? 3 : share < close ? 2 : share < half ? 1 : 0;
    if (this.told === undefined) this.told = now;
    if (this.told === 3 && left > 1 && share >= close) this.told = 2;
    if (this.told === 2 && left > 1 && share >= half) this.told = 1;
    if (this.told === 1 && share >= 1000) this.told = 0;
    if (now === 0 || now <= this.told) return null;
    this.told = now;
    return { share, left, step: now };
  }
}

/** An enemy division that the player saw destroyed. */
export interface Kill {
  faction: number;
  province: number;
  /** No land of its nation is left: it may have gone with the nation, not in a fight. */
  landless: boolean;
}

/**
 * The enemy divisions that the last view shows as destroyed. The server says so only where the player can see: one that went
 * out of sight is none. Nor is one that others fought with none of the player's there. What is at sea is told with the fights
 * of the warships.
 */
export function killsOf(store: Store): Kill[] {
  if (store.whole) return [];
  return store.lastFallen.flatMap((d): Kill[] => {
    if (store.isShip(d) || store.static?.isSea(d.province)) return [];
    const there = store.divisionsIn(d.province);
    if (!there.some((o) => o.own) && there.some((o) => o.faction !== d.faction)) return [];
    return [{ faction: d.faction, province: d.province, landless: !store.provinces.some((p) => p.controller === d.faction) }];
  });
}

/** For so many ticks after the first of them more are told in the same notice, or for as long as that is up: a pocket falls bit by bit. */
export const SAME_FIGHT = RAIL_DAY;

/** Puts the kills of a day, which is soon over at high speed, into one notice, and counts those of the match. */
export class KillStory {
  /** The number of the last notice. */
  story = 0;
  private since = -Infinity;
  private places = new Map<number, number>();
  private total = 0;
  /** This page has seen the match from its start without a break. Otherwise there is no telling how many it missed. */
  private unbroken = true;

  startOver() {
    this.since = -Infinity;
    this.places = new Map();
    this.total = 0;
    this.unbroken = true;
  }

  /** A view that does not follow on the last one. */
  joined(tick: number) {
    if (tick > 0) this.unbroken = false;
  }

  /**
   * What to say of these, null for nothing. A nation that surrenders takes its divisions with it, which is no kill. One that
   * falls since it has nothing left on land lost the last of it in fights. `up`: the last notice can still be read.
   */
  tell(kills: readonly Kill[], defeats: Status["defeats"], tick: number, up: boolean, nameOf: (province: number) => string): { story: number; text: string; short: string; province: number } | null {
    const gone = new Set(defeats.filter((d) => d.cause !== DefeatCause.DESTROYED).map((d) => d.factionId));
    const fought = kills.filter((k) => !(k.landless && gone.has(k.faction)));
    if (!fought.length) return null;
    if (tick - this.since >= SAME_FIGHT && !(up && this.places.size)) {
      this.story++;
      this.since = tick;
      this.places = new Map();
    }
    for (const { province } of fought) this.places.set(province, (this.places.get(province) ?? 0) + 1);
    this.total += fought.length;
    const count = [...this.places.values()].reduce((a, b) => a + b, 0);
    const [province] = [...this.places].reduce((a, b) => (b[1] > a[1] ? b : a));
    const short = S.notice.destroyed(count, nameOf(province), this.places.size - 1);
    return { story: this.story, short, text: this.unbroken && this.total > count ? S.notice.destroyedSoFar(short, this.total) : short, province };
  }
}

/** One line for everything that came together, and where it leads: the first place. `short` is for the map, where the list says more. */
export function bundle(news: readonly Happening[], nameOf: (province: number) => string): { text: string; short?: string; province?: number } {
  const gone = news.filter((n) => n.kind === "lost");
  const [lost, sunk] = [gone.filter((n) => !n.ship), gone.filter((n) => n.ship)];
  const taken = news.filter((n) => n.kind === "taken");
  const made = news.filter((n) => n.kind === "raised");
  const [raised, ships] = [made.filter((n) => !n.ship), made.filter((n) => n.ship)];
  const built = news.filter((n) => n.kind === "built");
  const rails = built.filter((b) => b.facility === WorkKind.RAIL);
  const sites = built.filter((b) => b.facility !== WorkKind.RAIL);
  const parts: string[] = [];
  const shorter = new Map<string, string>();
  const long = (text: string, short: string) => {
    parts.push(text);
    shorter.set(text, short);
  };
  if (lost.length) parts.push(lost.length === 1 ? S.notice.lost(lost[0].name) : S.notice.lostMany(lost.length));
  if (sunk.length) parts.push(sunk.length === 1 ? S.notice.lostShip(sunk[0].name) : S.notice.lostShips(sunk.length));
  if (taken.length === 1) {
    parts.push(S.notice.taken(facilities(taken[0]), nameOf(taken[0].province)));
  } else if (taken.length) parts.push(S.notice.takenMany(taken.length));
  if (raised.length) parts.push(raised.length === 1 ? S.notice.raised(raised[0].name) : S.notice.raisedMany(raised.length));
  const waiting = raised.filter((n) => n.waits).length;
  const some = waiting < raised.length ? waiting : 0;
  if (waiting) long(S.notice.raisedWait(some), S.notice.raisedWaitShort(some));
  const already = news.filter((n) => n.kind === "waiting");
  const all = already.reduce((n, { count }) => n + count, 0);
  if (all) long(S.notice.waiting(all), S.notice.waitingShort(all));
  if (ships.length) parts.push(ships.length === 1 ? S.notice.ship(ships[0].name) : S.notice.ships(ships.length));
  const unmade = news.find((n) => n.kind === "unmade");
  if (unmade) {
    const who = unmade.count > 1 ? S.organizations(unmade.count, 0) : unmade.name;
    long(S.notice.unmade(who, unmade.barren), S.notice.unmadeShort(who, unmade.barren));
  }
  if (sites.length === 1) {
    const [{ facility, province, level }] = sites;
    parts.push(S.notice.built(facility === WorkKind.HUB ? S.supplyHub : S.factory, nameOf(province), level));
  } else if (sites.length) parts.push(S.notice.builtMany(sites.length));
  if (rails.length) parts.push(S.notice.builtRails(rails.length));
  if (news.some((n) => n.kind === "empty")) parts.push(S.notice.empty);
  // Told twice within one line, it names the same ones again.
  const stopped = news.filter((n) => n.kind === "stopped").filter((n, i, all) => all.findIndex((o) => o.province === n.province) === i);
  if (stopped.length) {
    parts.push(stopped.length === 1 ? S.notice.stopped(nameOf(stopped[0].province)) : S.notice.stoppedMany(stopped.length));
    // What helps the most of them.
    const helps = (advice: Advice) => stopped.filter((n) => n.advice === advice).length;
    parts.push(S.advice[stopped.map((n) => n.advice).reduce((a, b) => (helps(b) > helps(a) ? b : a))]);
  }
  const short = shorter.size ? parts.map((p) => shorter.get(p) ?? p).join(" · ") : undefined;
  return { text: parts.join(" · "), ...(short && { short }), province: (gone[0] ?? taken[0] ?? made[0] ?? sites[0] ?? rails[0] ?? stopped[0] ?? unmade ?? already[0])?.province };
}

/** What became of the operations of a corps or a field army without the player's doing. */
export type ArmyEventKind =
  | "front" | "destroy" // the operation is over
  // All are where the player sent them: they go on with their operations, with those of their field
  // army, or stay there.
  | "resumed" | "rejoined" | "gathered" | "stayed"
  | "moored" // all are at the sea where they were to gather, and what they have to go on with is on land
  | "apart" // some are at sea or over it, and wait to be fetched
  | "adrift" // the same of all of them, none is left that the others wait for
  | "cutOff" | "repelled" | "nobody" // they do not get there: no way, worn out, or none left to send
  | "secured" // an occupation holds all it was to take, and goes on holding it
  | "breach" | "sweep"; // it failed, or lost what it was about

export interface ArmyEvent {
  kind: ArmyEventKind;
  army: number;
  /** When it was founded: a later corps can have the ID of this one. */
  founded: number;
  name: string;
  field: boolean;
  /** Orders are left that the player has to start again. */
  more: boolean;
}

interface ArmySeen {
  founded: number;
  failed: boolean;
  lost: boolean;
  gathered: boolean;
  /** Where it was to gather when last seen on its way. */
  goal?: number;
  ended: string;
  /** Where it was going or the operation it was at, with what was told of it since. */
  stuck: string[];
  /** The occupation that had something left to take when last seen, and the last one that had nothing. */
  open: string;
  secured: string;
}

const ENDINGS: Record<Ending, ArmyEventKind | null> = {
  [Ending.UNSPECIFIED]: null,
  [Ending.FRONT]: "front",
  [Ending.DESTROY]: "destroy",
};

const HINDRANCES: Partial<Record<Wait, ArmyEventKind>> = {
  [Wait.NO_PATH]: "cutOff",
  [Wait.RECOVERING]: "repelled",
  [Wait.NO_DIVISIONS]: "nobody",
  [Wait.APART]: "apart",
};

/** Compares the plan of the staff with the one before. */
export class ArmyWatch {
  private readonly seen = new Map<number, ArmySeen>();

  /** Another match. */
  reset() {
    this.seen.clear();
  }

  /** `atSea`: whether all of an organization stand at sea. */
  observe({ armies, provinces, factionId, static: world }: Pick<Store, "armies" | "provinces" | "factionId" | "static">, atSea: (army: Army) => boolean = () => false): ArmyEvent[] {
    const out: ArmyEvent[] = [];
    for (const id of this.seen.keys()) if (!armies.some((a) => a.id === id)) this.seen.delete(id);
    for (const a of armies) {
      const before = this.seen.get(a.id);
      const last = before?.founded === a.founded ? before : undefined; // the ID of a dissolved corps is used again
      let moored = false;
      const tell = (kind: ArmyEventKind) =>
        out.push({ kind, army: a.id, founded: a.founded, name: a.name, field: a.field, more: a.queue.length > 0 });
      const failed = a.wait === Wait.FAILED;
      if (failed && !last?.failed) tell("breach");
      if (a.sweepLost && !last?.lost) tell("sweep");
      // Each operation that ends on its own is told once, by its order ID.
      const why = ENDINGS[a.ending];
      const ended = why ? `${why}:${a.endedOrder}` : "";
      if (why && ended !== last?.ended) tell(why);
      if (a.gathered && !last?.gathered) {
        const field = armies.find((p) => p.id === a.parent);
        const kind = a.running ? "resumed" : a.queue.length ? "gathered" : field && a.wait === Wait.PAUSED ? "stayed" : field?.running ? "rejoined" : "gathered";
        // At sea it can go on with nothing, whether it is told to or not. After a reload nobody saw where it was going.
        moored = (last ? last.goal !== undefined && !!world?.isSea(last.goal) : atSea(a)) && (kind !== "gathered" || a.queue.length > 0);
        // After a reload only what still waits for the player is worth a word.
        if (last || moored || kind === "stayed" || (kind === "gathered" && a.queue.length)) {
          tell(moored ? "moored" : kind);
        }
      }
      // Once for each place and reason: an attack can break off again and again.
      const place = a.destination !== undefined ? String(a.destination) : a.running ? `operation ${a.orderIds[0]}` : "";
      const stuck = place && last?.stuck[0] === place ? last.stuck : [place];
      if (moored) stuck.push("apart"); // that says it all
      // What else holds up an operation shows on its card.
      const hindrance = place && (a.destination !== undefined || a.wait === Wait.APART) ? HINDRANCES[a.wait] : undefined;
      if (hindrance && !stuck.includes(hindrance)) {
        stuck.push(hindrance);
        tell(hindrance === "apart" && atSea(a) ? "adrift" : hindrance);
      }
      const now: ArmySeen = { founded: a.founded, failed, lost: a.sweepLost, gathered: a.gathered, goal: a.destination, ended, stuck, open: last?.open ?? "", secured: last?.secured ?? "" };
      const occupation = underWay(a);
      if (occupation) {
        const { key, targets } = occupation;
        if (targets.some((p) => provinces[p]?.controller !== factionId)) now.open = key;
        else if (now.open === key) {
          // Once for what was painted: a province that goes back and forth is no news every time.
          if (now.secured !== key) tell("secured");
          now.open = "";
          now.secured = key;
        }
      }
      this.seen.set(a.id, now);
    }
    return out;
  }
}

/** The occupation a corps or a field army is at, and a key that another painting of it changes. */
function underWay({ running, queue, orderIds }: Army): { key: string; targets: number[] } | null {
  const [head] = queue;
  if (!running || head?.kind !== MissionKind.OCCUPY) return null;
  return { key: `${orderIds[0]}:${head.targets.join()}`, targets: head.targets };
}

export interface ArmyNotice {
  text: string;
  urgent: boolean;
  /** Whom it is about, in the order they came. */
  armies: Pick<Army, "id" | "founded">[];
}

/** One line for each kind of thing that happened, however many it happened to. */
export function armyNotices(events: readonly ArmyEvent[]): ArmyNotice[] {
  const groups = new Map<string, ArmyEvent[]>();
  for (const e of events) {
    const key = `${e.kind}:${e.more}`;
    const group = groups.get(key);
    if (!group) groups.set(key, [e]);
    else if (!group.some((o) => o.army === e.army && o.founded === e.founded)) group.push(e);
  }
  return [...groups.values()].map((group) => {
    const [{ kind, more }] = group;
    const fields = group.filter((e) => e.field).length;
    const who = group.length === 1 ? group[0].name : S.organizations(group.length - fields, fields);
    const urgent = ["breach", "sweep", "apart", "adrift", "cutOff", "repelled", "nobody"].includes(kind);
    return { text: S.armyNews[kind](who, more), urgent, armies: group.map((e) => ({ id: e.army, founded: e.founded })) };
  });
}

/**
 * Why an order of the player was refused, in words. `queued`: it was one more stop of a division's
 * way. `unsent`: the connection had gone when it came to be sent. `staffDown`: the match goes on
 * without a staff.
 */
export function refusal(reason: RejectReason, how: { queued: boolean; unsent: boolean; staffDown: boolean; paused?: boolean }): string {
  if (how.queued && reason === RejectReason.PLAN_FULL) return S.stopsFull(MAX_WAYPOINTS);
  if (reason === RejectReason.UNSPECIFIED && how.unsent) return S.conn.closed;
  if (reason === RejectReason.UNSPECIFIED && how.staffDown) return S.staffDownOrder; // the order the staff stopped on
  // The limits are for a tick, and while the match stands still there is none.
  if (reason === RejectReason.QUEUE_FULL && how.paused) return S.fullWhilePaused;
  return S.reject[reason] ?? S.reject[0];
}
