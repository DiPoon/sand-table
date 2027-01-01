// What happens at sea on its own and the player should hear of: an enemy shows off the player's coast or comes ashore,
// supplies are sunk, a port is cut off, a crossing is shot at, a division was driven into the water or cannot land,
// warships are where they were sent, have beaten others, or leave a port to itself. Compares each view with the one before. Knows the store, not the DOM.

import { BrokenEscort_Reason } from "./gen/sandtable/v1/staff_pb";
import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { type Alarm, alarms, type Held, heldLands } from "./alarm";
import { standsAtSea } from "./fleets";
import { stopsOf } from "./ops";
import { followers } from "./standing";
import { type Chase, type Division, type Escort, RAIL_DAY, type StaticInfo, type Store } from "./store";
import { S } from "./strings";
import { isPortClosed, onlyPort, opensAgain } from "./waters";

/** Something that goes on for a while and is told in one notice, which is written anew as it does. */
interface Goes {
  story: number;
  /** Worth another look: a notice that is gone by now comes up again. Otherwise only what it says changes. */
  again: boolean;
}

/** What a fleet that keeps a sea does once it has seen divisions over: go home, stay there, go out to a sea near it, or wait for a stronger enemy to leave. */
export type Then = "back" | "keep" | "out" | "wait";

/** The warships of others in a sea: of one nation, or of more (`others`). None where nobody is in sight. */
export interface Enemies {
  nation: string;
  count: number;
  others: boolean;
}

/** How warships came to a fight: their fleet went out on its own to keep the sea lanes, an enemy came to where they stood, or they went where he was. */
export type Fought = "out" | "stood" | "went";

/** How many of these warships are of a fleet on watch, which has them go home on their own. */
export type Watched = "all" | "some" | "none";

export type SeaEvent =
  // Units of an enemy on the water near the player's coast: how many are in sight, where most of them are, and the land
  // of the player's that is nearest to there.
  | ({ kind: "sighted"; nation: string; ships: boolean; count: number; province: number; shore: number } & Goes)
  // All that was lost there so far. `province`: where most of it was, of so many `seas`; `ports`: where it was bound for;
  // `seen`: the enemy's warships in sight where the last of it was lost.
  | ({ kind: "sunk"; amount: number; days: number; province: number; seas: number; ports: number[]; seen: number; advice: "all" | "ways" | "port" | "" } & Goes)
  | { kind: "arrived"; ships: number[]; name: string; province: number }
  // They went after an enemy, and it is gone from where they saw it last, or `ashore` in plain sight, on land of its own (`home`) or not; or it did not come back for a day. `home`: how many of them keep the sea lanes, and go back to that then.
  | { kind: "lost" | "gaveUp"; ships: number[]; name: string; province: number; home: "all" | "some" | "none"; ashore: "" | "home" | "land"; foes: { nation: string; count: number } }
  // Some of those that go after an enemy are too worn to strike what passes, and go on; or all of them were beaten, and that is the end of it.
  | { kind: "weary"; ships: number[]; names: string[]; province: number }
  // Those beaten in it that were the last of a chase, or that drop out while so many are `left` to go on with it, or with a
  // `convoy`. `watched`: they go home on their own.
  | { kind: "gaveIn"; ships: number[]; name: string; province: number; watched: Watched }
  | { kind: "dropped"; ships: number[]; name: string; province: number; watched: Watched; convoy: boolean; left: number }
  // Warships of the player's that go after nobody and with nobody: an enemy came to where they stand and hits them, or they
  // were beaten and fall back `to` a sea. `foe`: who it is, as far as is in sight. `port`: they are, or will be, off a port of the player's as it is.
  | { kind: "attacked"; ships: number[]; names: string[]; province: number; foe: Enemies; watched: Watched; port: boolean }
  | { kind: "routed"; ships: number[]; name: string; province: number; foe: Enemies; how: Fought; to: number; watched: Watched; port: boolean }
  // No warships go with divisions any more. How many of them still land, stand on the water, and fight for a shore; the others stop, at so many `places`.
  | { kind: "unguarded"; why: BrokenEscort_Reason; troops: number[]; province: number; landing: number; adrift: number; fighting: number; leaving: { count: number; to: number; sea: boolean } | null; places: number; gathered: boolean }
  // Divisions that stand at sea with no order for a day. `left`: others that stood there with them have gone.
  | ({ kind: "idle"; troops: number[]; province: number; left: boolean } & Goes)
  // All the divisions that these warships went with are ashore, the last of them at `province`. `home`: the fleets that go
  // back to the sea they keep, or are there; `stay`: those that stand off the shore.
  /** Those of a convoy that go round to another shore, since the one where they were to board was taken. */
  | { kind: "rerouted"; troops: number[]; province: number }
  | { kind: "crossed"; ships: number[]; province: number; home: { fleet: number; sea: number; then: Then }[]; stay: number[]; loose: boolean }
  // `quay`: it is no port yet, but the first of its land that is being built.
  // `severed`: no way there goes around the seas that the player closed to supplies.
  // `first`: it is the first time for this port. How to give it up is told once.
  | { kind: "shut"; province: number; first: boolean }
  | { kind: "quay"; province: number }
  // `whole`: opening the seas right off it is all it takes.
  | { kind: "severed"; province: number; whole: boolean }
  // A port that the player has got, on land where all the others are closed: supplies go there now.
  | { kind: "another"; province: number; closed: number[] }
  // The seas off these ports, the most valuable first, have lost the last warship that held them. `guards`: how many
  // divisions of the player's stand in each.
  | { kind: "bare"; ports: number[]; guards: number[] }
  // Warships of an enemy were driven off by the player's, and `sunk` of them went down.
  // `again`: it was told of them not long ago, and is not anew.
  | { kind: "beaten"; nation: string; ships: boolean; count: number; sunk: number; province: number; again?: boolean }
  // Divisions of an enemy that were with warships of the player's, at `province` last, are on land of their own now.
  | { kind: "turned"; nation: string; count: number; province: number }
  // Divisions of the player's: `province` is where they are, but for one that cannot land where it was to. `guard`: warships
  // of the player's could go with it, and do not.
  | { kind: "struck"; name: string; division: number; province: number; guard: boolean }
  | { kind: "driven" | "unfit"; name: string; division: number; province: number }
  // Land that a landing took, with so many enemies in sight on it, around whom the front stands, or none: a front does
  // not take it back on its own.
  | { kind: "left"; nation: string; cells: number; province: number; foes: number }
  // `taken`: the province is lost already. Otherwise they still fight for it.
  | { kind: "landed"; nation: string; divisions: number; province: number; taken: boolean };

/** An enemy that is out of sight for so many ticks has left the land where it was. */
const GONE = RAIL_DAY / 2;
/** The same thing is not told again for so many ticks after it was. */
const QUIET = RAIL_DAY;
/** What is out of sight, or loses nothing, for so many ticks is over: after that it is news again. */
const OVER = 3 * RAIL_DAY;
/** Warships come and go along a coast all the time: the same ones are news again only after so long. */
const PATROL = 10 * RAIL_DAY;
/** Divisions this many provinces of sea from the player's land are near it. Warships are when they lie right off it. */
const NEAR = 2;
/** A warship holds the sea off the ports that it is so many provinces of the sea from, or nearer. */
const HELD = 5;
/** What happens within so many of each other is one story. */
const TOGETHER = 3;

/** Divisions that stand in one sea with nothing to do. */
interface Idlers {
  story: number;
  ids: number[];
  /** Since when, or since others of them went on. */
  since: number;
  left: boolean;
  told: boolean;
}

interface Foe {
  faction: number;
  ship: boolean;
  province: number;
}

type Beaten = Foe & { sunk: boolean };

interface Seen {
  province: number;
  strength: number;
  org: number;
  /** It is on no way. */
  still: boolean;
  retreating: boolean;
  unfit: boolean;
  afloat: boolean;
  /** Its fleet keeps a sea and has gone out from there, and it is not back, nor beaten since: that sea, or -1. */
  out: number;
}

/** Units of one nation and kind that came near together. */
interface Sighting {
  story: number;
  faction: number;
  ships: boolean;
  units: Set<number>;
  seas: Set<number>;
  at: number; // when one of them was last in sight
  /** How many were in sight when that was last told, and how many had been when it was last worth another look. */
  told: number;
  loud: number;
}

/** Supplies that were sunk around one place. */
interface Losses {
  story: number;
  seas: Map<number, number>;
  ports: Set<number>;
  /** The port that the notice is about, and what it says can be done. It stays while the notice does. */
  advice: { port: number; text: "all" | "port" | "" };
  from: number;
  at: number;
  /** What it came to, and when, when it was last worth another look; and when it was last told at all. */
  loud: number;
  loudAt: number;
  toldAt: number;
}

export class SeaWatch {
  private seen: Map<number, Seen> | null = null;
  private ours: boolean[] = [];
  /** The provinces that the player ever lost: who lands on empty land takes it in the same tick, and holds it from then on. */
  private readonly lostLand = new Set<number>();
  private stories = 0;
  private sightings: Sighting[] = [];
  private losses: Losses[] = [];
  /** Where each of the player's warships was sent, and those that are there while others are still on their way. */
  private bound = new Map<number, number>();
  private there = new Map<number, number[]>();
  /** The ports that no ship gets to, and when each was last seen so. */
  private shut = new Map<number, number>();
  private readonly shutTold = new Set<number>();
  /** The ports of the player's in the last view. */
  private ports: ReadonlySet<number> = new Set();
  private severed = new Map<number, number>();
  /** The valuable ports that warships of the player's held in the last view, and when each was last told to be bare. */
  private held: ReadonlySet<number> | null = null;
  private bared = new Map<number, number>();
  /** The warships of others in the last view, and those beaten in the seas that are still fought for. */
  private foes = new Map<number, Foe>();
  private beaten = new Map<number, Map<number, Beaten>>();
  /** By province of the land of a landing that a front stands around: when an enemy was last seen on that land. */
  private ashore = new Map<number, number>();
  /** Provinces of a landing that were told to be empty, and when. */
  private readonly emptied = new Map<number, number>();
  /** The same: since when as many as it takes stand around those on it. */
  private readonly ringed = new Map<number, number>();
  /** Provinces that were told to be held so. */
  private readonly ringedTold = new Set<number>();
  /** How often the player was told what to do about losses on the way to a port, and when last. */
  private readonly advised = new Map<number, { times: number; at: number }>();
  /** When each thing was last told, by what it is about. */
  private told = new Map<string, number>();
  /** Who went after whom in the last view. */
  private chases: readonly Chase[] = [];
  /** The warships of the player's that an enemy came to where they stood, and not they to him, for as long as he is there. */
  private readonly visited = new Set<number>();
  /** When each warship of others was last beaten, of those that this was told of: one that tries again and again is news once, until it is left alone for a while or goes down. */
  private readonly repelled = new Map<number, number>();
  /** Who went along with whom. */
  private convoys: readonly Escort[] = [];
  /** The warships that went after an enemy on the way they are on, and where that leads. */
  private hunted = new Map<number, number>();
  /** Those of a convoy that the player has sent elsewhere just now, and for how many views more that counts: the order may come to nothing. */
  private readonly called = new Map<number, number>();
  /** Those of them of whom it was told that some are worn. */
  private weary = new Set<number>();
  /** The divisions of others that were in a sea with warships of the player's: where last, and when. */
  private met = new Map<number, { faction: number; province: number; at: number }>();
  /** Those of them that are back on their own land, while others may still follow. */
  private turned = new Map<number, { faction: number; province: number }>();
  /** Those of which it was told that they did not land on the player's, until they are at sea again. */
  private sentHome = new Set<number>();
  /** By sea: those that wait there for an order. */
  private idlers = new Map<number, Idlers>();

  /** Starts over from a view that is not the next one: what it shows is no news. */
  reset() {
    this.seen = null;
    this.sightings = [];
    this.losses = [];
    this.bound.clear();
    this.there.clear();
    this.told.clear();
    this.shut.clear();
    this.shutTold.clear();
    this.severed.clear();
    this.held = null;
    this.bared.clear();
    this.foes.clear();
    this.beaten.clear();
    this.ashore.clear();
    this.emptied.clear();
    this.ringed.clear();
    this.ringedTold.clear();
    this.advised.clear();
    this.chases = [];
    this.convoys = [];
    this.gathering = new Set();
    this.hunted.clear();
    this.called.clear();
    this.weary.clear();
    this.visited.clear();
    this.repelled.clear();
    this.met.clear();
    this.turned.clear();
    this.lostLand.clear();
    this.sentHome.clear();
    this.idlers.clear();
  }

  observe(store: Store): SeaEvent[] {
    if (store.whole) { // the whole map is nobody's own
      this.reset();
      return [];
    }
    const { seen: last, ours } = this;
    const unfit = (d: Division) => d.halt === Halt.ORGANIZATION && store.afloat(d);
    const home = new Map(store.fleets.flatMap((f) => (f.watch ? f.ships.map((id) => [id, f.watch!] as const) : [])));
    // On the way back it has still gone out on its own, and may be beaten yet: most turn back worn.
    const outFrom = (d: Division) => {
      const watch = home.get(d.id);
      if (!watch || watch.home === d.province || d.retreating) return -1;
      const back = last?.get(d.id)?.out === watch.home && d.path.at(-1) === watch.home; // not where the player sent it since
      return watch.out >= 0 || back ? watch.home : -1;
    };
    this.seen = new Map(store.divisions.map((d) => [d.id, { out: outFrom(d), province: d.province, strength: d.strength, org: d.org, still: !d.path.length, retreating: d.retreating, unfit: unfit(d), afloat: store.afloat(d) }]));
    this.ours = store.provinces.map((p) => !!p.own);
    if (last) this.ours.forEach((own, p) => !own && ours[p] && this.lostLand.add(p));
    const news: SeaEvent[] = [];
    // Once for as long as it lasts: the staff tries again each day, and the way seems open while it does.
    for (const [port, at] of this.shut) if (store.tick - at > QUIET) this.shut.delete(port);
    for (const province of store.supply.shut) {
      if (last && !this.shut.has(province)) {
        news.push(store.isPort(province) ? { kind: "shut", province, first: !this.shutTold.has(province) } : { kind: "quay", province });
        if (store.isPort(province)) this.shutTold.add(province);
      }
      this.shut.set(province, store.tick);
    }
    for (const [port, at] of this.severed) if (store.tick - at > QUIET) this.severed.delete(port);
    for (const province of store.supply.severed) {
      if (last && !this.severed.has(province)) news.push({ kind: "severed", province, whole: opensAgain(store, province) });
      this.severed.set(province, store.tick);
    }
    const { chases, convoys } = this;
    const beaten = [...this.dropped(store), ...this.lost(store)];
    if (last) news.push(...this.fought(store, last, chases, convoys, beaten));
    news.push(...this.sighted(store, !last), ...beaten, ...this.worn(store, !last), ...this.unguarded(store), ...this.idle(store), ...this.crossed(store), ...this.arrived(store), ...this.bare(store), ...this.won(store), ...this.wentBack(store), ...this.left(store));
    const ports = new Set(store.provinces.flatMap((_, p) => (store.isPort(p) ? [p] : [])));
    const won = [...ports].filter((p) => !this.ports.has(p));
    this.ports = ports;
    if (!last) return news;
    const due = (key: string) => {
      const at = this.told.get(key);
      if (at !== undefined && store.tick - at < QUIET) return false;
      this.told.set(key, store.tick);
      return true;
    };
    for (const province of won) {
      const closed = onlyPort(store, province, won);
      if (closed.length && due(`another ${province}`)) news.push({ kind: "another", province, closed });
    }
    if (!store.worksHolder()) news.push(...this.sunk(store)); // whoever supplies sees to it
    const landings = new Map<string, { nation: string; divisions: number; province: number; taken: boolean }>();
    for (const d of store.divisions) {
      const before = last.get(d.id);
      if (!before || store.isShip(d)) continue;
      const { name, id: division, province } = d;
      if (!d.own) {
        if (before.afloat && !store.afloat(d) && ours[province]) {
          const by = store.static?.faction(d.faction);
          const key = `${province} ${d.faction}`;
          const there = landings.get(key) ?? { nation: by?.name || by?.key || "?", divisions: 0, province, taken: !this.ours[province] };
          there.divisions++;
          landings.set(key, there);
        }
        continue;
      }
      if (!store.afloat(d)) continue;
      // Nothing but warships takes strength from a division at sea.
      if (before.afloat && d.strength < before.strength && due(`struck ${division}`)) news.push({ kind: "struck", name, division, province, guard: store.fleets.length > 0 && !store.escorts.some((e) => e.troops.includes(division)) });
      if (before.retreating && !d.retreating && !d.path.length) news.push({ kind: "driven", name, division, province });
      if (unfit(d) && !before.unfit && due(`unfit ${division}`)) news.push({ kind: "unfit", name, division, province: d.path[0] ?? province });
    }
    for (const [key, landing] of landings) if (due(`landed ${key}`)) news.push({ kind: "landed", ...landing });
    return news;
  }

  /**
   * Enemies that come near the player's coast, as far as they are in sight: where they are, not where they go. Those
   * that come together are one story, which is told again when twice as many have come. Others that come a day after
   * the last was in sight are another one. Those that are there from the `first` view on are no news.
   */
  private sighted(store: Store, first: boolean): SeaEvent[] {
    const st = store.static;
    if (!st) return [];
    this.sightings = this.sightings.filter((s) => store.tick - s.at <= (s.ships ? PATROL : OVER));
    const now = new Map<Sighting, Division[]>();
    for (const d of store.divisions) {
      if (d.own || !st.isSea(d.province)) continue;
      const ships = store.isShip(d);
      if (shoreNear(store, st, d.province, ships ? 1 : NEAR) < 0) continue;
      const theirs = this.sightings.filter((s) => s.faction === d.faction && s.ships === ships);
      let of = theirs.find((s) => s.units.has(d.id));
      of ??= theirs.find((s) => (ships || store.tick - s.at <= QUIET) && [...reach(st, d.province, TOGETHER)].some((p) => s.seas.has(p)));
      if (!of) {
        of = { story: ++this.stories, faction: d.faction, ships, units: new Set(), seas: new Set(), at: store.tick, told: 0, loud: 0 };
        this.sightings.push(of);
      }
      of.units.add(d.id);
      of.seas.add(d.province); // the next of them may come with it
      now.set(of, [...(now.get(of) ?? []), d]);
    }
    const out: SeaEvent[] = [];
    for (const [s, units] of now) {
      s.at = store.tick;
      if (!s.ships) s.seas = new Set(units.map((d) => d.province)); // warships go to and fro
      const again = s.units.size >= 2 * s.loud;
      if (!again && units.length <= s.told) continue;
      s.told = units.length;
      if (again) s.loud = s.units.size;
      if (first) continue;
      const nation = st.faction(s.faction);
      const province = most(tally(units.map((d) => [d.province, 1])));
      out.push({
        kind: "sighted", story: s.story, again, nation: nation?.name || nation?.key || "?", ships: s.ships,
        count: units.length, province, shore: shoreNear(store, st, province, NEAR),
      });
    }
    return out;
  }

  /**
   * What was sunk, a story for each place where it goes on. The first loss is told at once, and then each day what it
   * has come to. It is worth another look when that is twice as much, some days after the last time.
   */
  private sunk(store: Store): SeaEvent[] {
    const st = store.static!;
    const { tick } = store;
    this.losses = this.losses.filter((l) => tick - l.at <= OVER);
    for (const [sea, amount] of store.lostIn()) {
      let of = this.losses.find((l) => [...reach(st, sea, TOGETHER)].some((p) => l.seas.has(p)));
      const bound = store.boundOver(sea);
      // The others were closed, and now it goes on with one that nothing was said of: a notice of its own, for that of the others may still
      // be up and would only change its words.
      const opened = (port: number) => !of?.ports.has(port) && !isPortClosed(store, port);
      if (of?.ports.size && bound.some(opened) && [...of.ports].every((p) => isPortClosed(store, p))) {
        this.losses.splice(this.losses.indexOf(of), 1);
        of = undefined;
      }
      if (!of) {
        of = { story: ++this.stories, seas: new Map(), ports: new Set(), advice: { port: -1, text: "" }, from: tick, at: tick, loud: 0, loudAt: tick, toldAt: -1 };
        this.losses.push(of);
      }
      of.at = tick;
      of.seas.set(sea, (of.seas.get(sea) ?? 0) + amount);
      for (const port of bound) of.ports.add(port);
    }
    const out: SeaEvent[] = [];
    for (const l of this.losses) {
      if (l.toldAt >= 0 && (tick - l.toldAt < QUIET || l.at <= l.toldAt)) continue;
      const amount = [...l.seas.values()].reduce((n, x) => n + x, 0);
      const again = l.toldAt < 0 || (amount >= 2 * l.loud && tick - l.loudAt >= OVER);
      l.toldAt = tick;
      if (again) {
        [l.loud, l.loudAt] = [amount, tick];
        l.advice = this.advise(store, l);
      }
      const { port } = l.advice;
      const shuts = port >= 0 && store.isPort(port);
      // It is written anew each day: what the player has done by then is not asked for again.
      const closed = (port >= 0 && isPortClosed(store, port)) || [...l.seas.keys()].every((sea) => store.supply.forbidden.includes(sea));
      const advice = closed ? "" : l.advice.text === "all" && !shuts ? "ways" : l.advice.text === "port" && !shuts ? "" : l.advice.text;
      const province = most(l.seas);
      const seen = store.divisions.filter((d) => !d.own && store.isShip(d) && l.seas.has(d.province)).length;
      out.push({
        kind: "sunk", story: l.story, again, amount, days: Math.floor((l.at - l.from) / RAIL_DAY) + 1,
        province, seas: l.seas.size, ports: [...l.ports].sort((a, b) => Number(b === port) - Number(a === port)), seen, advice,
      });
    }
    return out;
  }

  /**
   * What to say of losses on the way to these ports, and of which one. All that can be done is told once for each port.
   * After that, or once the player has closed seas near where it was and still loses, it is how to give up the port,
   * once; and then nothing any more.
   */
  private advise(store: Store, { ports, seas }: Losses): Losses["advice"] {
    for (const [port, { at }] of this.advised) if (store.tick - at > PATROL) this.advised.delete(port);
    const near = new Set([...seas.keys()].flatMap((sea) => [...reach(store.static!, sea, TOGETHER)]));
    const closed = store.supply.forbidden.some((sea) => near.has(sea));
    const times = (port: number) => this.advised.get(port)?.times ?? (closed ? 1 : 0);
    const left = [...ports].filter((p) => !isPortClosed(store, p));
    if (ports.size && !left.length) return { port: -1, text: "" };
    // A coast that is getting its first port has nothing to close yet.
    const port = left.sort((a, b) => times(a) - times(b))[0] ?? -1;
    const n = times(port);
    this.advised.set(port, { times: n + 1, at: store.tick });
    return { port, text: n === 0 ? "all" : n === 1 ? "port" : "" };
  }

  /** Those that lost sight of the enemy they went after, where they saw it last, and those that waited there in vain, whether it was beaten or lost. */
  private lost(store: Store): SeaEvent[] {
    const st = store.static!;
    const before = this.chases;
    this.chases = store.chases;
    const of = (chases: readonly Chase[], ship: number) => chases.find((c) => c.ships.includes(ship));
    const tell = (kind: "lost" | "gaveUp", { ships, prey, at }: Chase): SeaEvent[] => {
      const there = ships.filter((id) => store.division(id)?.province === at && !store.division(id)!.retreating);
      if (!there.length) return [];
      for (const id of there) this.bound.delete(id); // this says that they are there as well
      const keeps = there.filter((id) => store.fleets.some((f) => f.watch && f.ships.includes(id))).length;
      const home = keeps === there.length ? "all" : keeps ? "some" : "none";
      const landed = prey.flatMap((id) => store.division(id) ?? []).filter((foe) => !foe.retreating && !st.isSea(foe.province));
      const ashore = !landed.length ? "" : landed.every((foe) => this.isHome(store, foe)) ? "home" : "land";
      const [first] = landed;
      const theirs = landed.filter((foe) => foe.faction === first.faction && !this.sentHome.has(foe.id));
      // It is said of them here, of those as well that were ashore before the others.
      if (ashore === "home" && kind === "lost") for (const { id } of theirs) {
        [this.met, this.turned].forEach((of) => of.delete(id));
        this.sentHome.add(id);
      }
      const nation = first && st.faction(first.faction);
      const foes = { nation: nation?.name || nation?.key || "?", count: theirs.length };
      return [{ kind, ships: there, name: store.division(there[0])!.name, province: at, home, ashore, foes }];
    };
    return [
      ...store.chases.filter((c) => c.wait && !c.wait.beaten && c.ships.some((id) => of(before, id)?.wait === null)).flatMap((c) => tell("lost", c)),
      // Called off before that there is nothing to tell.
      ...before.filter((c) => c.ships.every((id) => !of(store.chases, id) && store.division(id)?.retreating !== false) && c.ships.some((id) => store.division(id))).map((c): SeaEvent => {
        const ships = c.ships.filter((id) => store.division(id));
        return { kind: "gaveIn", ships, name: store.division(ships[0])!.name, province: c.at, watched: isWatched(store, ships) };
      }),
      ...before.filter((c) => c.wait && store.tick >= c.wait.until && !c.ships.some((id) => of(store.chases, id))).flatMap((c) => tell("gaveUp", c)),
    ];
  }

  /** Warships that are beaten and drop out of a chase or a convoy that goes on without them. */
  private dropped(store: Store): SeaEvent[] {
    const { convoys } = this;
    this.convoys = store.escorts;
    // A convoy that broke led its warships where they go: how it ended is told, and not that they got there.
    const landed = new Set(store.landedEscorts.flatMap((e) => e.ships));
    for (const [id, views] of this.called) {
      if (views) this.called.set(id, views - 1);
      else this.called.delete(id);
    }
    for (const id of convoys.flatMap((e) => e.ships)) {
      const d = store.division(id);
      if (store.escorts.some((e) => e.ships.includes(id)) || this.called.delete(id)) continue; // the player knows where it goes
      if (d && !landed.has(id)) this.hunted.set(id, stopsOf(store, d).at(-1) ?? d.province);
    }
    const out = (before: readonly { ships: readonly number[] }[], now: readonly { ships: readonly number[] }[], convoy: boolean) =>
      before.flatMap(({ ships }): SeaEvent[] => {
        const on = now.find((order) => order.ships.some((id) => ships.includes(id)));
        const gone = ships.filter((id) => !now.some((order) => order.ships.includes(id)) && store.division(id)?.retreating);
        if (!on || !gone.length) return [];
        const { name, province } = store.division(gone[0])!;
        return [{ kind: "dropped", ships: gone, name, province, convoy, left: on.ships.length, watched: isWatched(store, gone) }];
      });
    return [...out(convoys, store.escorts, true), ...out(this.chases, store.chases, false)];
  }

  /**
   * Warships that go after nobody and with nobody, and yet are in a fight: an enemy came to where they stand, or they were
   * beaten. Those of a chase or a convoy have news of their own, and where the player sends them to fight he knows of it.
   * `chases`, `convoys`: those of the last view. Who drops out of them and is beaten at once is told here, unless `news` has it.
   */
  private fought(store: Store, last: ReadonlyMap<number, Seen>, chases: readonly Chase[], convoys: readonly Escort[], news: readonly SeaEvent[]): SeaEvent[] {
    const now = [...store.chases, ...store.escorts].flatMap((o) => o.ships);
    const ordered = new Set([...now, ...[...chases, ...convoys].flatMap((o) => o.ships)]);
    // A convoy that broke since they were beaten is told of with its divisions.
    const broke = store.brokenEscorts.filter((b) => b.reason === BrokenEscort_Reason.WORN).flatMap((b) => b.troops);
    const told = new Set([
      ...now,
      ...news.flatMap((e) => (e.kind === "dropped" || e.kind === "gaveIn" ? e.ships : [])),
      ...convoys.filter((c) => c.troops.some((id) => broke.includes(id))).flatMap((c) => c.ships),
    ]);
    const enemies = store.divisions.filter((d) => !d.own && store.isShip(d) && (!d.retreating || last.get(d.id)?.retreating === false));
    const port = (sea: number) => store.static!.lanes[sea]?.some((p) => store.isPort(p)) ?? false;
    const places = new Map<string, { ships: Division[]; how: Fought | "attacked" }>();
    for (const d of store.divisions) {
      const before = last.get(d.id);
      if (!d.own || !store.isShip(d) || !before) continue;
      const here = enemies.filter((foe) => foe.province === d.province);
      const stood = before.province === d.province;
      if (!stood || !here.length) this.visited.delete(d.id);
      else if (before.still && here.every((foe) => last.get(foe.id)?.province !== d.province)) this.visited.add(d.id);
      const watch = store.fleets.find((f) => f.ships.includes(d.id))?.watch;
      // Once beaten it has gone out no more.
      const out = !!watch && watch.home !== d.province && (watch.out >= 0 || before.out === watch.home);
      const put = (how: Fought | "attacked") => {
        const key = `${how} ${d.province}`;
        places.set(key, { how, ships: [...(places.get(key)?.ships ?? []), d] });
      };
      if (d.retreating && !before.retreating && !told.has(d.id)) put(out ? "out" : this.visited.has(d.id) ? "stood" : "went");
      else if (!d.retreating && !ordered.has(d.id) && !out && here.some((foe) => !foe.retreating) && this.visited.has(d.id) && (d.org < before.org || d.strength < before.strength)) put("attacked");
    }
    return [...places.values()].flatMap(({ how, ships }): SeaEvent[] => {
      const [{ name, province, path }] = ships;
      const ids = ships.map((d) => d.id);
      const about = { ships: ids, province, foe: enemiesIn(store, enemies, province), watched: isWatched(store, ids) };
      if (how !== "attacked") return [{ kind: "routed", ...about, name, how, to: path.at(-1) ?? province, port: port(path.at(-1) ?? province) }];
      const at = this.told.get(`attacked ${province}`);
      if (at !== undefined && store.tick - at < QUIET) return [];
      this.told.set(`attacked ${province}`, store.tick);
      return [{ kind: "attacked", ...about, names: ships.map((d) => d.name), port: port(province) }];
    });
  }

  /** Whether it stands on land of its own nation that was never the player's, as far as is known here: to land there is no landing on theirs. */
  private isHome(store: Store, d: Division): boolean {
    const { startController } = store.static!.provinces[d.province];
    return store.provinces[d.province].controller === d.faction && startController !== store.factionId && !this.lostLand.has(d.province);
  }

  /** Warships that go after an enemy, once the first of them is worn: they go on, and one order now lasts long. */
  private worn(store: Store, first: boolean): SeaEvent[] {
    const chasing = new Set(store.chases.flatMap((c) => c.ships));
    for (const id of this.weary) if (!chasing.has(id)) this.weary.delete(id);
    return store.chases.flatMap(({ ships, at, wait }): SeaEvent[] => {
      if (wait) return []; // nobody to go after for now
      const weary = ships.flatMap((id) => store.division(id) ?? []).filter((d) => store.isWeary(d));
      if (!weary.length || ships.some((id) => this.weary.has(id))) return [];
      for (const id of ships) this.weary.add(id);
      return first ? [] : [{ kind: "weary", ships: weary.map((d) => d.id), names: weary.map((d) => d.name), province: at }];
    });
  }

  /** Those that had not set out yet with their convoy, in the view before. They come back to a shore of the player's when it breaks. */
  private gathering: ReadonlySet<number> = new Set();

  /** Divisions that stop, or are left behind, since no warships go with them any more. */
  private unguarded(store: Store): SeaEvent[] {
    const { gathering } = this;
    this.gathering = new Set(store.escorts.filter((e) => !e.sailing).flatMap((e) => e.troops));
    return store.brokenEscorts.flatMap(({ troops, reason }): SeaEvent[] => {
      const left = troops.filter((id) => store.division(id));
      if (!left.length) return [];
      const of = (id: number) => store.division(id)!;
      // Those that are still with the convoy found another way to it.
      if (reason === BrokenEscort_Reason.SHORE_LOST && store.escorts.some((e) => e.troops.includes(left[0]))) return [{ kind: "rerouted", troops: left, province: of(left[0]).province }];
      const afloat = left.filter((id) => store.afloat(of(id)));
      const landing = afloat.filter((id) => of(id).path.length).length;
      const ashore = left.filter((id) => !afloat.includes(id));
      const stopped = ashore.filter((id) => !store.attacks(of(id)));
      // A division that was on its way out of a fight comes out all the same, as far as the end of its way.
      const out = ashore.filter((id) => store.attacks(of(id)) && of(id).path.length);
      const to = out.length ? of(out[0]).path.at(-1)! : 0;
      const leaving = out.length ? { count: out.length, to, sea: out.some((id) => !!store.static?.isSea(of(id).path.at(-1)!)) } : null;
      const places = new Set(stopped.map((id) => of(id).province)).size;
      return [{ kind: "unguarded", why: reason, troops: left, province: of(afloat[0] ?? stopped[0] ?? left[0]).province, landing, adrift: afloat.length - landing, fighting: ashore.length - stopped.length - out.length, leaving, places, gathered: left.some((id) => gathering.has(id)) }];
    });
  }

  /**
   * Divisions that stand at sea for a day with no order, all of one sea together. They may have come there after the others
   * were sent on, and nothing on the map stands out about them. Told once; and once more if some go on and the rest do not.
   * Those that were driven into the water are told of again by this: a day later they are easily forgotten.
   * Not of those that wait for the rest of their corps or of a convoy ({@link standsAtSea}).
   */
  private idle(store: Store): SeaEvent[] {
    const at = new Map<number, number[]>();
    for (const d of store.divisions) {
      if (!standsAtSea(store, d)) continue;
      at.set(d.province, [...at.get(d.province) ?? [], d.id]);
    }
    for (const sea of this.idlers.keys()) if (!at.has(sea)) this.idlers.delete(sea);
    return [...at].flatMap(([province, ids]): SeaEvent[] => {
      const before = this.idlers.get(province);
      const now = before ?? { story: ++this.stories, ids, since: store.tick, left: false, told: false };
      this.idlers.set(province, now);
      const more = ids.some((id) => !now.ids.includes(id));
      if (now.ids.some((id) => store.division(id) && !ids.includes(id))) Object.assign(now, { since: store.tick, left: true, told: false });
      now.ids = ids;
      const again = !now.told && store.tick - now.since >= RAIL_DAY;
      if (!again && !(now.told && more)) return [];
      now.told = true;
      return [{ kind: "idle", story: now.story, again, troops: ids, province, left: now.left }];
    });
  }

  /** Warships whose divisions are all ashore, and where they go now. */
  private crossed(store: Store): SeaEvent[] {
    return store.landedEscorts.flatMap(({ ships, at }): SeaEvent[] => {
      const there = ships.filter((id) => store.division(id));
      if (!there.length) return [];
      for (const id of there) this.bound.delete(id); // this says where they are as well
      const fleets = store.fleets.filter((f) => f.ships.some((id) => there.includes(id)));
      const home = fleets.flatMap(({ number: fleet, ships, watch }): { fleet: number; sea: number; then: Then }[] => {
        if (!watch) return [];
        if (watch.out >= 0) return [{ fleet, sea: watch.out, then: "out" }];
        const back = ships.some((id) => there.includes(id) && store.division(id)!.province !== watch.home);
        // The staff holds them where they are while an enemy too strong for them is at home, or on the way there.
        return [{ fleet, sea: watch.home, then: !back ? "keep" : watch.barred || watch.outmatched.includes(watch.home) ? "wait" : "back" }];
      });
      // Only a fleet that is all here can be told to keep this sea by one key.
      const stay = fleets.filter((f) => !f.watch && f.ships.every((id) => there.includes(id)));
      const told = new Set([...stay, ...fleets.filter((f) => f.watch)].flatMap((f) => f.ships));
      return [{ kind: "crossed", ships: there, province: at, home, stay: stay.map((f) => f.number), loose: there.some((id) => !told.has(id)) }];
    });
  }

  /** The player sends these warships somewhere: that they are there is told, though a chase led them the same way before. */
  sent(ships: readonly number[]) {
    for (const id of ships) {
      this.hunted.delete(id);
      if (this.convoys.some((c) => c.ships.includes(id))) this.called.set(id, 6);
    }
  }

  /** Warships that are where the player sent them, once all that were sent there are. Those on watch, or after an enemy, come and go on their own. */
  private arrived(store: Store): SeaEvent[] {
    const own = new Map(store.divisions.filter((d) => d.own && store.isShip(d)).map((d) => [d.id, d]));
    const watching = new Set([...store.fleets.filter((f) => f.watch), ...store.escorts, ...store.chases].flatMap((f) => f.ships));
    const chasing = new Set(store.chases.flatMap((c) => c.ships));
    for (const [id, d] of own) {
      const goal = stopsOf(store, d).at(-1);
      if (chasing.has(id)) this.hunted.set(id, goal ?? d.province);
      else if (goal !== undefined && goal !== this.hunted.get(id)) this.hunted.delete(id); // sent elsewhere since
    }
    for (const [id, goal] of this.bound) {
      const d = own.get(id);
      if (d && stopsOf(store, d).length) continue;
      this.bound.delete(id);
      // The way of a chase that is over: how it ended was told.
      if (!chasing.has(id) && this.hunted.delete(id)) continue;
      if (d && !d.retreating && d.province === goal) this.there.set(goal, [...(this.there.get(goal) ?? []), id]);
    }
    for (const [id, d] of own) {
      const goal = stopsOf(store, d).at(-1);
      if (goal !== undefined) this.bound.set(id, goal);
      else if (!chasing.has(id)) this.hunted.delete(id); // it stands: where it goes next is no chase
    }
    const out: SeaEvent[] = [];
    const awaited = new Set(this.bound.values());
    for (const [province, ids] of this.there) {
      if (awaited.has(province)) continue;
      this.there.delete(province);
      const ships = [...new Set(ids)].filter((id) => own.get(id)?.province === province && !watching.has(id));
      if (ships.length) out.push({ kind: "arrived", ships, name: own.get(ships[0])!.name, province });
    }
    return out;
  }

  /**
   * The ports that count, by a factory or a larger hub, off which no warship of the player's is left: told as soon as the
   * last one is sent away. Not of those that had none, and of each only now and then.
   */
  private bare(store: Store): SeaEvent[] {
    const st = store.static;
    if (!st || !store.hasPlan) return []; // where they are bound for is not known yet
    const near = new Set([...posts(store)].flatMap((sea) => [...reach(st, sea, HELD)]));
    const worth = (p: number) => 10 * store.provinces[p].factory + store.provinces[p].hub;
    const ports = store.provinces.flatMap((p, id) => (store.isPort(id) && (p.factory > 0 || p.hub > 1) ? [id] : []));
    const before = this.held;
    this.held = new Set(ports.filter((p) => st.lanes[p].some((sea) => near.has(sea))));
    const bare = ports.filter((p) => before?.has(p) && !this.held!.has(p) && store.tick - (this.bared.get(p) ?? -Infinity) > PATROL);
    for (const p of bare) this.bared.set(p, store.tick);
    if (!bare.length) return [];
    bare.sort((a, b) => worth(b) - worth(a) || a - b);
    const guards = bare.map((p) => store.divisionsIn(p).filter((d) => d.own && !d.retreating && !store.isShip(d)).length);
    return [{ kind: "bare", ports: bare, guards }];
  }

  /**
   * Each piece of land that a landing took, once nobody has been seen on it for a while, and once as many as it takes
   * have stood around those who hold it for as long. Of land where nobody ever was there is no news, nor of land that
   * a corps is at already.
   */
  private left(store: Store): SeaEvent[] {
    const st = store.static;
    if (!st) return [];
    // Two fronts may stand around the same land.
    const pieces = new Map<number, Held & { met: boolean }>();
    for (const army of store.armies) {
      const held = army.running ? heldLands(store, army.queue[0]) : [];
      if (!held.length) continue;
      const ashore = alarms(store, army, followers(store, army, store.armies)).filter((a) => a.ashore);
      for (const land of held) {
        const near = (a: Alarm) => land.cells.includes(a.at) || st.neighbours[a.at].some((p) => land.cells.includes(p));
        const here = ashore.filter(near);
        const met = here.length > 0 && here.every((a) => !a.coming && !a.lacks);
        pieces.set(land.cells[0], { ...land, met: met || !!pieces.get(land.cells[0])?.met });
      }
    }
    const out: SeaEvent[] = [];
    const all = new Set([...pieces.values()].flatMap((land) => land.cells));
    for (const times of [this.ashore, this.ringed]) for (const p of times.keys()) if (!all.has(p)) times.delete(p);
    // Land that is ours again may be lost anew.
    for (const p of this.ringedTold) if (store.provinces[p].controller === store.factionId) this.ringedTold.delete(p);
    for (const { cells, open, province, met } of pieces.values()) {
      const held = (of: readonly number[]) => store.divisions.filter((d) => !d.own && of.includes(d.province)).length;
      const first = (times: Map<number, number>) => cells.reduce<number | undefined>((t, p) => (times.has(p) ? Math.min(t ?? Infinity, times.get(p)!) : t), undefined);
      const [all, foes] = [held(cells), held(open)];
      const ringed = met && all ? first(this.ringed) ?? store.tick : undefined;
      for (const p of cells) {
        if (all) this.ashore.set(p, store.tick);
        if (ringed === undefined) this.ringed.delete(p);
        else this.ringed.set(p, ringed);
      }
      const since = all ? ringed : first(this.ashore);
      if (since === undefined || store.tick - since < GONE) continue;
      if (!open.length) continue; // it is news if that corps leaves off
      if (!all) for (const p of cells) this.ashore.delete(p);
      // What another corps is at is not told of. One of them may go in and out of sight. Those who stay are told of once.
      if (all && !foes && cells.some((p) => this.ringedTold.has(p))) continue; // those who were told of went over to the rest of it
      const again = open.some((p) => foes ? this.ringedTold.has(p) : store.tick - (this.emptied.get(p) ?? -Infinity) < QUIET);
      for (const p of open) {
        if (foes) this.ringedTold.add(p);
        else this.emptied.set(p, store.tick);
      }
      if (again) continue;
      const nation = st.faction(store.provinces[province].controller);
      out.push({ kind: "left", nation: nation?.name || nation?.key || "?", cells: open.length, province, foes });
    }
    return out;
  }

  /**
   * Divisions of others that met warships of the player's and then landed on land of their own: they seldom fight until
   * they are beaten. Told once none of that nation that was met is left at sea in sight, and once a day at most.
   */
  private wentBack(store: Store): SeaEvent[] {
    const st = store.static!;
    const ours = new Set(store.divisions.filter((d) => d.own && !d.retreating && store.isShip(d)).map((d) => d.province));
    for (const [id, { at }] of this.met) if (store.tick - at > OVER) this.met.delete(id);
    const afloat = new Set<number>();
    for (const d of store.divisions) {
      if (d.own || store.isShip(d)) continue;
      const met = this.met.get(d.id);
      if (d.retreating || st.isSea(d.province)) for (const of of [this.turned, this.sentHome]) of.delete(d.id); // it is out again
      if (d.retreating) this.met.delete(d.id); // that is a victory
      else if (!st.isSea(d.province)) {
        if (met && this.isHome(store, d)) this.turned.set(d.id, met);
        this.met.delete(d.id);
      } else if (ours.has(d.province)) this.met.set(d.id, { faction: d.faction, province: d.province, at: store.tick });
      if (this.met.has(d.id)) afloat.add(d.faction);
    }
    const back = [...this.turned].filter(([, d]) => !afloat.has(d.faction)).map(([id, d]) => ({ id, ...d }));
    for (const [id, { faction }] of this.turned) if (!afloat.has(faction)) this.turned.delete(id);
    return [...tally(back.map((d) => [d.faction, 1]))].flatMap(([faction, count]): SeaEvent[] => {
      const at = this.told.get(`turned ${faction}`);
      if (at !== undefined && store.tick - at < QUIET) return [];
      this.told.set(`turned ${faction}`, store.tick);
      const nation = st.faction(faction);
      const theirs = back.filter((d) => d.faction === faction);
      for (const { id } of theirs) this.sentHome.add(id);
      const province = most(tally(theirs.map((d) => [d.province, 1])));
      return [{ kind: "turned", nation: nation?.name || nation?.key || "?", count, province }];
    });
  }

  /** Units of others at sea that were with warships of the player's and now retreat or went down, once none is left to fight there. One that sails on was not beaten. */
  private won(store: Store): SeaEvent[] {
    const st = store.static!;
    const afloat = store.divisions.filter((d) => !d.retreating && st.isSea(d.province));
    const ours = new Set(afloat.filter((d) => d.own && store.isShip(d)).map((d) => d.province));
    const now = new Map(afloat.filter((d) => !d.own).map((d) => [d.id, { faction: d.faction, ship: store.isShip(d), province: d.province }]));
    const sunk = new Set(store.lastRemoved.filter((r) => r.destroyed).map((r) => r.id));
    for (const [id, foe] of this.foes) {
      if (now.has(id) || !(sunk.has(id) || store.division(id)?.retreating)) continue;
      // One that is beaten as it comes in was in another sea in the last view.
      const at = store.division(id)?.province ?? foe.province;
      const there = this.beaten.get(at) ?? new Map<number, Beaten>();
      this.beaten.set(at, there.set(id, { ...foe, province: at, sunk: sunk.has(id) }));
    }
    this.foes = now;
    const contested = new Set([...now.values()].map((d) => d.province));
    const out: SeaEvent[] = [];
    for (const [province, foes] of this.beaten) {
      if (ours.has(province) && contested.has(province)) continue;
      this.beaten.delete(province);
      if (!ours.has(province)) continue;
      for (const ships of [true, false]) {
        const of = [...foes.values()].filter((d) => d.ship === ships);
        for (const [faction, count] of tally(of.map((d) => [d.faction, 1]))) {
          const nation = st.faction(faction);
          const down = of.filter((d) => d.faction === faction && d.sunk).length;
          const theirs = [...foes].filter(([, d]) => d.ship === ships && d.faction === faction).map(([id]) => id);
          const again = ships && !down && theirs.every((id) => store.tick - (this.repelled.get(id) ?? -Infinity) < OVER);
          for (const id of theirs) this.repelled.set(id, store.tick);
          out.push({ kind: "beaten", nation: nation?.name || nation?.key || "?", ships, count, sunk: down, province, ...(again && { again }) });
        }
      }
    }
    return out;
  }
}

/** The warships that are in that sea, of the nation with the most of them. */
function enemiesIn(store: Store, enemies: readonly Division[], province: number): Enemies {
  const there = tally(enemies.filter((d) => d.province === province).map((d) => [d.faction, 1]));
  if (!there.size) return { nation: "", count: 0, others: false };
  const faction = most(there);
  const nation = store.static!.faction(faction);
  return { nation: nation?.name || nation?.key || "?", count: there.get(faction)!, others: there.size > 1 };
}

/** Whether all of these go home on their own: their fleet keeps the sea lanes. */
function isWatched(store: Store, ships: readonly number[]): Watched {
  const n = ships.filter((id) => store.fleets.some((f) => f.watch && f.ships.includes(id))).length;
  return n === ships.length ? "all" : n ? "some" : "none";
}

/** The seas where warships of the nation stand or are bound for. Those on watch are at home, and the worn out hold nothing. */
function posts(store: Store): Set<number> {
  const home = new Map([...store.fleets, ...store.othersFleets].flatMap((f) => (f.watch ? f.ships.map((id) => [id, f.watch!.home] as const) : [])));
  return new Set(store.nation.divisions.flatMap((d) => {
    if (!d.own || !store.isShip(d)) return [];
    return home.get(d.id) ?? (store.isSpent(d) ? [] : stopsOf(store, d).at(-1) ?? d.province);
  }));
}

/** The provinces of the sea within so many steps, with the one it starts from. */
export function reach(st: StaticInfo, sea: number, steps: number): Set<number> {
  const seen = new Set([sea]);
  let edge = [sea];
  for (let i = 0; i < steps && edge.length; i++) {
    edge = edge.flatMap((p) => st.lanes[p].filter((q) => st.isSea(q) && !seen.has(q) && seen.add(q)));
  }
  return seen;
}

/** The land of the player's that is so many steps from a province of the sea, or nearer: the nearest, one with a name before others. -1 if there is none. */
export function shoreNear(store: Store, st: StaticInfo, sea: number, steps: number): number {
  for (let i = 0; i < steps; i++) {
    const land = [...reach(st, sea, i)].flatMap((p) => st.lanes[p].filter((q) => store.provinces[q]?.own));
    if (land.length) return land.find((p) => st.provinces[p].name) ?? land[0];
  }
  return -1;
}

function tally(pairs: readonly (readonly [number, number])[]): Map<number, number> {
  const out = new Map<number, number>();
  for (const [key, n] of pairs) out.set(key, (out.get(key) ?? 0) + n);
  return out;
}

/** The one with the most, of two alike the first in number. */
const most = (of: ReadonlyMap<number, number>) => [...of].sort((x, y) => y[1] - x[1] || x[0] - y[0])[0][0];

export interface SeaNotice {
  text: string;
  urgent: boolean;
  province: number;
  divisions: number[];
  /** The notice of something that goes on: a later one takes its place. */
  story?: number;
  again?: boolean;
  /** What stands over the map, where that is shorter than what the list says. */
  short?: string;
  /** It can happen to the same warships again and again: what it is, for `Repeats`. */
  repeats?: "gaveIn" | "attacked" | "routed" | "dropped";
}

/** The same warships are beaten again and again while their fleet keeps a sea: that is one line, and does not come up over the map each time. */
export class Repeats {
  private stories: { id: number; what: string; ships: readonly number[]; times: number; at: number; shown: number }[] = [];
  private last = 0;

  /** Another match. */
  reset() {
    this.stories = [];
  }

  /** The story this belongs to, by its number here, the how manieth time it is, and whether it is worth another look. */
  tell(what: string, ships: readonly number[], tick: number): { story: number; times: number; again: boolean } {
    this.stories = this.stories.filter((s) => tick >= s.at && tick < s.at + PATROL);
    let story = this.stories.find((s) => s.what === what && s.ships.some((id) => ships.includes(id)));
    if (!story) this.stories.push((story = { id: ++this.last, what, ships, times: 0, at: tick, shown: -OVER }));
    const again = tick >= story.shown + OVER;
    Object.assign(story, { ships, at: tick, times: story.times + 1, shown: again ? tick : story.shown });
    return { story: story.id, times: story.times, again };
  }
}

/** One line for each kind of thing that happened, and where it leads: the first place, or the divisions it is about. */
export function seaNotices(
  events: readonly SeaEvent[], nameOf: (province: number) => string, amountOf: (products: number) => string,
): SeaNotice[] {
  const out: SeaNotice[] = [];
  const landed = events.filter((e) => e.kind === "landed");
  for (const first of landed) {
    const theirs = landed.filter((e) => e.nation === first.nation && e.taken === first.taken);
    if (theirs[0] !== first) continue;
    const { nation, province, taken } = first;
    const count = theirs.reduce((n, e) => n + e.divisions, 0);
    out.push({ text: S.seaNews.landed(nation, count, nameOf(province), theirs.length, taken), urgent: true, province, divisions: [] });
  }
  for (const kind of ["driven", "unfit", "struck"] as const) {
    const about = events.flatMap((e) => (e.kind === kind ? [e] : []));
    if (!about.length) continue;
    const [{ name, province }] = about;
    const divisions = [...new Set(about.map((e) => e.division))];
    const who = S.seaNews.several(name, divisions.length);
    const text = kind === "struck" ? S.seaNews.struck(who, nameOf(province), about.some((e) => e.kind === "struck" && e.guard)) : S.seaNews[kind](who, nameOf(province));
    out.push({ text, urgent: true, province, divisions });
  }
  for (const e of events) {
    if (e.kind === "another") out.push({ text: S.seaNews.another(nameOf(e.province), e.closed.map(nameOf)), urgent: true, province: e.province, divisions: [] });
  }
  for (const kind of ["shut", "quay", "severed"] as const) {
    const shut = events.flatMap((e) => (e.kind === kind ? [e] : []));
    if (!shut.length) continue;
    const ports = shut.map((e) => e.province);
    const names = ports.map(nameOf).join(", ");
    const text = kind === "severed" ? S.seaNews.severed(names, shut.every((e) => e.kind === "severed" && e.whole)) : kind === "shut" ? S.seaNews.shut(names, shut.some((e) => e.kind === "shut" && e.first)) : S.seaNews.quay(names);
    out.push({ text, urgent: true, province: ports[0], divisions: [] });
  }
  const bare = new Map(events.flatMap((e) => (e.kind === "bare" ? e.ports.map((p, i) => [p, e.guards[i]] as const) : [])));
  if (bare.size) {
    const ports = [...bare].map(([p, divisions]) => ({ name: nameOf(p), divisions }));
    // To one that nobody holds, if there is one.
    const province = [...bare].find(([, divisions]) => !divisions)?.[0] ?? [...bare.keys()][0];
    out.push({ text: S.seaNews.bare(ports), urgent: true, province, divisions: [] });
  }
  for (const e of events) {
    if (e.kind === "beaten" && !e.again) out.push({ text: S.seaNews.beaten(e.nation, e.ships, e.count, e.sunk, nameOf(e.province)), urgent: false, province: e.province, divisions: [] });
    if (e.kind === "turned") out.push({ text: S.seaNews.turned(e.nation, e.count, nameOf(e.province)), urgent: false, province: e.province, divisions: [] });
  }
  for (const e of events) {
    if (e.kind === "left") out.push({ text: S.seaNews.left(e.nation, e.cells, nameOf(e.province), e.foes), urgent: true, province: e.province, divisions: [] });
  }
  // That they go on though they are worn, or are hit, is no news of those that were beaten since.
  const beaten = new Set(events.flatMap((e) => (e.kind === "gaveIn" || e.kind === "dropped" || e.kind === "routed" ? e.ships : [])));
  for (const e of events) {
    if (e.kind === "unguarded") out.push({ text: S.seaNews.unguarded(e.why, nameOf(e.province), { ...e, count: e.troops.length, leaving: e.leaving && { ...e.leaving, at: nameOf(e.leaving.to) } }), urgent: true, province: e.province, divisions: e.troops });
    if (e.kind === "rerouted") out.push({ text: S.seaNews.rerouted(e.troops.length), urgent: false, province: e.province, divisions: e.troops });
    if (e.kind === "crossed") {
      const home = e.home.map((h) => ({ ...h, sea: nameOf(h.sea) }));
      out.push({ text: S.seaNews.crossed(nameOf(e.province), home, e.stay, e.loose), urgent: false, province: e.province, divisions: e.ships });
    }
    if (e.kind === "lost") out.push({ text: S.seaNews.lost(e.name, e.ships.length, nameOf(e.province), e.ashore, e.foes), urgent: false, province: e.province, divisions: e.ships });
    if (e.kind === "weary") {
      const ships = e.ships.filter((id) => !beaten.has(id));
      const name = e.names[e.ships.indexOf(ships[0])];
      if (ships.length) out.push({ text: S.seaNews.weary(name, ships.length, nameOf(e.province)), urgent: false, province: e.province, divisions: ships });
    }
    if (e.kind === "gaveIn") out.push({ text: S.seaNews.gaveIn(e.name, e.ships.length, nameOf(e.province), e.watched), urgent: true, province: e.province, divisions: e.ships, repeats: e.kind });
    if (e.kind === "attacked" && !events.some((won, i) => won.kind === "beaten" && won.ships && won.province === e.province && i > events.indexOf(e))) {
      const ships = e.ships.filter((id) => !beaten.has(id));
      const name = e.names[e.ships.indexOf(ships[0])];
      if (ships.length) out.push({ text: S.seaNews.attacked(name, ships.length, nameOf(e.province), e.foe, e.port ? "" : e.watched), urgent: true, province: e.province, divisions: ships, repeats: e.kind });
    }
    if (e.kind === "routed") out.push({ text: S.seaNews.routed(e.name, e.ships.length, nameOf(e.province), e.foe, e.how, e.to === e.province ? "" : nameOf(e.to) === nameOf(e.province) ? S.seaNews.beside : nameOf(e.to), e.port && e.watched === "none" ? "" : e.watched), urgent: true, province: e.province, divisions: e.ships, repeats: e.kind });
    if (e.kind === "dropped") out.push({ text: S.seaNews.dropped(e.name, e.ships.length, nameOf(e.province), e), urgent: true, province: e.province, divisions: e.ships, repeats: e.kind });
    if (e.kind === "gaveUp") out.push({ text: S.seaNews.gaveUp(e.name, e.ships.length, nameOf(e.province), e.home), urgent: false, province: e.province, divisions: e.ships });
  }
  const arrived = events.filter((e) => e.kind === "arrived");
  if (arrived.length) {
    const [{ name, province }] = arrived;
    const ships = arrived.flatMap((e) => e.ships);
    out.push({ text: S.seaNews.arrived(name, ships.length, nameOf(province), arrived.length), urgent: false, province, divisions: ships });
  }
  // Of each story what it has come to.
  const stories = new Map<number, Extract<SeaEvent, Goes>>();
  for (const e of events) {
    if (e.kind !== "sighted" && e.kind !== "sunk" && e.kind !== "idle") continue;
    const again = e.again || !!stories.get(e.story)?.again;
    stories.set(e.story, { ...e, again });
  }
  for (const e of stories.values()) {
    const { province, story, again } = e;
    const text = e.kind === "sighted" ? S.seaNews.sighted(e.nation, e.ships, e.count, nameOf(e.shore))
      : e.kind === "idle" ? S.seaNews.idle(e.troops.length, nameOf(province), e.left)
      : S.seaNews.sunk(amountOf(Math.max(1, e.amount)), nameOf(province), e.seas, e.days, e.ports.map(nameOf), e.seen, e.advice);
    const short = e.kind === "sunk" ? S.seaNews.sunkShort(amountOf(Math.max(1, e.amount)), nameOf(province), e.seas, e.days, !!e.advice) : undefined;
    // What there is to press is in the panel of the port by then.
    const to = e.kind === "sunk" && e.advice === "port" ? e.ports[0] : province;
    out.push({ text, urgent: true, province: to, divisions: e.kind === "idle" ? e.troops : [], story, again, ...(short && { short }) });
  }
  return out;
}
