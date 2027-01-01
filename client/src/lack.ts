// Why a division does not get what it needs, and a factory stands still for want of room, in words.
// Knows the store, not the DOM.

import type { Way } from "./crossing";
import { Halt, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, MissionKind, ProductionKind, ProductionProgress } from "./gen/sandtable/v1/staff_pb";
import { placeName } from "./names";
import { portOf } from "./roster";
import type { Division, ProvinceState, StaticInfo, Store, Work } from "./store";
import { S } from "./strings";
import { isPortClosed, opensAgain, severedBy } from "./waters";

const NOTHING: ReadonlySet<number> = new Set();

/** Why a division does not go on into the next province on its way, or "". One that is cut off is not said to recover. */
export function haltText(store: Store, d: Division): string {
  const name = placeName(store.static, d.path[0]);
  return d.halt === Halt.ORGANIZATION && d.lack === Lack.CUT ? S.haltCut(name) : S.halt[d.halt](name);
}

/** Below this share of its strength a division that is not refilled needs the player. */
const WORN = 0.9;

/** Whether it stands in land that is not its own: it draws on the province it came from (rules.md section 5). */
const abroad = (store: Store, d: Division) => !store.static?.isSea(d.province) && store.provinces[d.province]?.controller !== d.faction;

/** Whether nothing gets to it there at all: there is no such province, or it is fought over too. */
const unbacked = (store: Store, d: Division) => abroad(store, d) && (d.lack === Lack.CUT || d.lack === Lack.FIGHTING);

/** Where supply comes from: the rule of the server, `is_source`. */
export const isSource = (p: ProvinceState) => p.hub > 0 || p.factory > 0;

/** Whether it lacks nothing yet. */
const isWhole = (store: Store, d: Division): boolean => {
  const type = store.static?.unitTypes[d.type];
  return !!type && d.strength >= type.maxStrength && d.org >= type.maxOrg;
};

/** The reason in the words of the province whose stock it draws on, or "". */
export function lackText(store: Store, d: Division): string {
  if (d.lack === Lack.UNSPECIFIED) return "";
  if (abroad(store, d)) return behind(store, d);
  const port = store.isShip(d) && d.lack === Lack.EMPTY ? portOf(store, d) : -1;
  if (port >= 0) return S.lackPort(placeName(store.static, port));
  if (d.lack === Lack.CUT || d.lack === Lack.EMPTY) {
    const shore = portless(store, d.province);
    if (shore) return d.lack === Lack.CUT ? `${S.lackPortless[shore]} · ${isWhole(store, d) ? S.cutWhole : S.noRest}` : S.lackPortless[shore];
  }
  if (d.lack === Lack.CUT && isWhole(store, d)) return `${S.lackShort[d.lack]} · ${S.unjoined} · ${S.cutWhole}`;
  return d.lack === Lack.CUT && isTrapped(store, d) ? `${S.lack[d.lack]} · ${S.trapped}` : S.lack[d.lack];
}

/** The same of a division in land of another nation. */
function behind(store: Store, d: Division): string {
  if (d.retreating) return S.lackLeaving;
  const from = store.provinces[d.enteredFrom];
  if (!from || store.static?.isSea(d.enteredFrom)) {
    const { port } = cutRemedy(store, [d]);
    return port ? `${S.lackBehind.sea} · ${S.remedy[port]}` : S.lackBehind.sea;
  }
  const name = placeName(store.static, d.enteredFrom);
  if (from.controller !== d.faction) return S.lackBehind.lost(name);
  if (d.lack === Lack.FIGHTING) return S.lackBehind.fighting(name);
  if (d.lack === Lack.CUT) return S.lackBehind.cut(name);
  return d.lack === Lack.EMPTY ? S.lackBehind.empty(name) : S.lackBehind.other(name, S.lack[d.lack]);
}

/**
 * Whether it can get out only once others open a way: no land of the player's leads to where supply comes from, and it
 * is too worn to enter that of the enemy.
 */
function isTrapped(store: Store, d: Division): boolean {
  if (!store.isSpent(d)) return false;
  const st = store.static!;
  const land = new Set([d.province]);
  for (const here of land) {
    if (isSource(store.provinces[here])) return false;
    for (const next of st.neighbours[here]) if (store.provinces[next]?.own && st.passable(next)) land.add(next);
  }
  return true;
}

/**
 * What there is to do on land without a port that ships of the player's could come to (rules.md
 * section 11.4), or "" on other land.
 * - building, paused: the first port of this land is being built, or would be
 * - here, coast: a hub in this province, or on the coast of this land, would be its first port
 * `taken` is what the player would hold as well: a hub of another by the sea there is a port then.
 */
function portless(store: Store, province: number, taken: ReadonlySet<number> = NOTHING): "building" | "paused" | "here" | "coast" | "" {
  const { provinces, static: st } = store;
  const falls = (p: number) => taken.has(p) && provinces[p].hub > 0 && st!.isHarbor(p);
  if (store.isPort(province) || !provinces.some((_, p) => store.isPort(p)) || [...taken].some(falls)) return "";
  const land = [province];
  const seen = new Set(land);
  for (const here of land) {
    for (const next of st!.neighbours[here]) {
      if (seen.has(next)) continue;
      seen.add(next);
      // One that is fought over is this land's too: it is a port again when that ends.
      if (provinces[next]?.own && store.isPort(next)) return "";
      if (isOpen(store, next) || taken.has(next)) land.push(next);
    }
  }
  const ports = provinces.flatMap((p, id) => (store.isPort(id) && !p.inBattle ? [id] : []));
  const seas = new Set(ports.flatMap((p) => st!.lanes[p]));
  for (const sea of seas) for (const next of st!.lanes[sea]) if (st!.isSea(next)) seas.add(next);
  const shores = land.filter((p) => st!.isHarbor(p) && st!.lanes[p].some((sea) => seas.has(sea)));
  if (!shores.length) return "";
  const works = store.works.filter((w) => w.kind === WorkKind.HUB && shores.includes(w.province));
  if (works.length) return works.some((w) => !w.paused) ? "building" : "paused";
  return shores.includes(province) ? "here" : "coast";
}

/**
 * What there is to do for divisions that are cut off: to build a port where only ships can bring them supplies, which
 * may be under way, or to open the way over land again. Some may need the one and some the other.
 */
export function cutRemedy(store: Store, divisions: readonly Division[]): { way: boolean; port: "" | "needed" | "coming" } {
  const st = store.static!;
  const shores = new Set<string>();
  // Those that fight just off their ships need what the land they fight for will.
  const landed = (d: Division) => abroad(store, d) && (d.enteredFrom < 0 || st.isSea(d.enteredFrom));
  const places = new Map(divisions.map((d) => [abroad(store, d) && !landed(d) ? d.enteredFrom : d.province, landed(d)]));
  for (const [at, taken] of places) shores.add(portless(store, at, taken ? new Set([at]) : NOTHING));
  const way = shores.delete("");
  return { way, port: !shores.size ? "" : [...shores].every((s) => s === "building") ? "coming" : "needed" };
}

/** The same at length. */
export function remedyText(store: Store, divisions: readonly Division[]): string {
  const { way, port } = cutRemedy(store, divisions);
  return !port ? S.remedy.way : way ? S.remedy.both(S.remedy[port]) : S.remedy[port];
}

/**
 * Whether those that go ashore on this way, and on to its end, would stand on land that no ship brings supplies to until
 * a hub is built on its coast. Not where no hub would help, or one is being built.
 */
export function landsWithoutPort(store: Store, { path, lands }: Pick<Way, "path" | "lands">): boolean {
  if (lands < 0) return false;
  const st = store.static!;
  const walked = path.slice(path.indexOf(lands));
  const sea = walked.findIndex((p) => st.isSea(p));
  const shore = portless(store, lands, new Set(sea < 0 ? walked : walked.slice(0, sea)));
  return shore !== "" && shore !== "building";
}

/** Whether a hub that is being built here is the first port of its land: ships bring what it takes straight to the work. */
export const isFirstPort = (store: Store, w: Pick<Work, "kind" | "province">): boolean =>
  w.kind === WorkKind.HUB && !store.provinces[w.province]?.hub && ["building", "paused"].includes(portless(store, w.province));

/** What a province of the player's over the sea needs before the divisions there go short, or "". */
export function portHint(store: Store, province: number): string {
  if (!store.provinces[province]?.own || !store.divisionsIn(province).some((d) => d.own)) return "";
  // "Being built" says no more than the work that stands still for want of ships.
  if (store.supply.shut.includes(province) || store.supply.severed.includes(province)) return "";
  // Where there is a hub or a factory there may be all that it takes: then only a division that goes short says so.
  if (joined(store, province).some((p) => isSource(store.provinces[p]))) return "";
  const shore = portless(store, province);
  return shore && S.lackPortless[shore];
}

/** That enemy warships, or the seas the player closed, keep the ships from a port, or from a coast that builds one, or "". */
export function shutHint(store: Store, province: number): string {
  // Where the player has opened a way since, the staff has yet to look.
  if (store.supply.severed.includes(province) && severedBy(store, new Set(store.supply.forbidden)).includes(province)) {
    return S.seaNews.severed(placeName(store.static, province), opensAgain(store, province));
  }
  // What is said of a port on whose way ships are lost is over once the player closes it.
  if (!store.supply.shut.includes(province) || (store.isPort(province) && isPortClosed(store, province))) return "";
  // The work of a first port says it of itself.
  if (store.works.some((w) => w.province === province && isFirstPort(store, w) && w.lack === Lack.RAIDED)) return "";
  const at = placeName(store.static, province);
  return store.isPort(province) ? S.seaNews.shut(at, true) : S.seaNews.quay(at);
}

/** The same in a word or two, or "". One that is cut off is counted as such on the card of its corps, wherever it fights. */
export const lackWord = (store: Store, d: Division): string => (unbacked(store, d) && d.lack !== Lack.CUT ? S.lackShortBehind : S.lackShort[d.lack]);

/**
 * Why a factory stands still for want of room, with what frees it (`S.advice`):
 * - rally: the player has the province filled up
 * - queue: the nation has as much on its way as it may at a time
 * - cut: no other hub can be reached: the way to one was lost, or can be won
 * - noHub, onlyHub: there is no hub in this land, or none but the one that stands here, and no land next to it to win one in
 * - carry, widen, unpaid, walled: there is a hub with room, but the ways there have all they can
 *   carry. The list does not widen railways, looks for one to widen, has no products for the one it
 *   found, or found no way that could carry more
 * - saving: the products are kept for what is done in the province, or for the front
 * - soon: it filled up since the staff last looked, and there is a hub with room
 * - noCorps: divisions are raised, but for no corps that stands in this land. Of a hub that reaches no other one too, if no way out can be won by land
 * - kept: the player has this hub filled up, and another has room
 * - gathers: the player has every hub that it reaches filled up, its own too: the list neither raises nor builds there
 * - use, full: no hub that it reaches has room, with the raising of divisions off and on
 */
export type Advice = "use" | "full" | "carry" | "widen" | "unpaid" | "walled" | "cut" | "noHub" | "onlyHub" | "rally" | "queue" | "saving" | "soon" | "noCorps" | "gathers" | "kept";

/** A hub takes what another one or a factory cannot hold while it holds less than this: the staff sends there (`ROOMY`). */
const ROOMY = 0.75;

/** Whether products go through a province: own land without a battle. */
function isOpen({ provinces, static: st }: Store, id: number): boolean {
  return !!provinces[id]?.own && !provinces[id].inBattle && st!.passable(id);
}

/** A province and all that products get to from there. To ask it of many, there is the {@link Survey}. */
function joined(store: Store, province: number): number[] {
  const seen = new Set([province]);
  for (const here of seen) {
    for (const next of store.static!.neighbours[here]) if (isOpen(store, next)) seen.add(next);
  }
  return [...seen];
}

/** Hubs, those of them with room, and those that the player has filled up. */
interface Hubs { hubs: number; roomy: number; rallied: number }

/** Which provinces products go through (`isOpen`), and in which piece of that land each lies: they get anywhere within one. */
interface Pieces { open: Uint8Array; piece: Int32Array; count: number }

/**
 * The pieces of the last view of each map. They change only where land or a battle does, and to go over thousands of
 * provinces at every tick is much: it is done again only if `open` differs.
 */
const lastPieces = new WeakMap<StaticInfo, Pieces>();

function piecesOf(store: Store): Pieces {
  const st = store.static!;
  const last = lastPieces.get(st);
  const open = new Uint8Array(store.provinces.length);
  let same = last?.open.length === open.length;
  for (let p = 0; p < open.length; p++) {
    open[p] = Number(isOpen(store, p));
    same &&= open[p] === last!.open[p];
  }
  if (same) return last!;
  const piece = new Int32Array(open.length).fill(-1);
  let count = 0;
  for (let from = 0; from < open.length; from++) {
    if (!open[from] || piece[from] >= 0) continue;
    const seen = [from];
    piece[from] = count;
    for (const here of seen) {
      for (const next of st.neighbours[here]) {
        if (!open[next] || piece[next] >= 0) continue;
        piece[next] = count;
        seen.push(next);
      }
    }
    count++;
  }
  const pieces = { open, piece, count };
  lastPieces.set(st, pieces);
  return pieces;
}

/**
 * The land as it is in one view, gone over at most once however many provinces are asked about: a large nation has
 * thousands of them, and may have a thousand factories that stand still. It is of no use once the store has changed.
 */
export class Survey {
  /** The hubs of each piece of the land that products go through. */
  private pieces?: { piece: Int32Array; hubs: Hubs[] };
  private walked?: Land;
  private readonly told = new Map<string, boolean>();

  constructor(private readonly store: Store) {}

  /** Whether products get from a province to another hub, or to another one with room. */
  reaches(province: number, room: boolean): boolean {
    const { store } = this;
    const count = ({ hubs, roomy }: Hubs) => (room ? roomy : hubs);
    // Its own hub is no way out.
    if (isOpen(store, province)) return count(this.around(province)) > count(this.hubsAt(province));
    return store.static!.neighbours[province].some((next) => isOpen(store, next) && count(this.around(next)) > 0);
  }

  /** Whether products get to hubs, its own among them, and the player has every one of them filled up. */
  gathers(province: number): boolean {
    if (!this.store.supply.rally.length || !isOpen(this.store, province)) return false;
    const { hubs, rallied } = this.around(province);
    return hubs > 0 && rallied === hubs;
  }

  private hubsAt(province: number): Hubs {
    const p = this.store.provinces[province];
    if (p.hub <= 0) return { hubs: 0, roomy: 0, rallied: 0 };
    return { hubs: 1, roomy: Number(!!p.own && p.own.stock < ROOMY * this.store.storage(p)), rallied: Number(this.store.supply.rally.includes(province)) };
  }

  /** What products get to from a province that they go through. */
  private around(from: number): Hubs {
    this.pieces ??= this.countHubs();
    return this.pieces.hubs[this.pieces.piece[from]];
  }

  private countHubs(): { piece: Int32Array; hubs: Hubs[] } {
    const { piece, count } = piecesOf(this.store);
    const all = Array.from({ length: count }, () => ({ hubs: 0, roomy: 0, rallied: 0 }));
    this.store.provinces.forEach((p, id) => {
      if (p.hub <= 0 || piece[id] < 0) return;
      const { hubs, roomy, rallied } = this.hubsAt(id);
      all[piece[id]].hubs += hubs;
      all[piece[id]].roomy += roomy;
      all[piece[id]].rallied += rallied;
    });
    return { piece, hubs: all };
  }

  /** The answer to `what` about the land that a province lies in, asked once for each land. False for one in none. */
  ofLand(what: keyof typeof OF_LAND, province: number): boolean {
    const land = (this.walked ??= walkable(this.store));
    const here = land.get(province);
    if (here === undefined) return false;
    const key = `${what} ${here}`;
    let answer = this.told.get(key);
    if (answer === undefined) this.told.set(key, (answer = OF_LAND[what](this.store, here, land)));
    return answer;
  }
}

/** Whether a factory that stands still has no way out at all, and nothing else holds it up. */
const isCutOff = (store: Store, province: number, survey: Survey): boolean =>
  // This first: it holds for few, and the lists of the others are gone through for each.
  !survey.reaches(province, false) && !filledUp(store, province) && !store.supply.queued.includes(province)
  && (store.provinces[province].hub <= 0 || raises(store)) && !survey.gathers(province);

/** Those of these provinces that are. */
export const cutOff = (store: Store, stopped: readonly number[], survey = new Survey(store)): number[] =>
  stopped.filter((p) => isCutOff(store, p, survey));

const filledUp = (store: Store, province: number) => store.provinces[province].hub <= 0 && store.supply.rally.includes(province);
const on = (store: Store, kind: ProductionKind) => store.building.list().lines.some((l) => l.on && l.kind === kind);
// More factories use some of it now, and make more to use later.
const raises = (store: Store) => on(store, ProductionKind.RAISE);

/**
 * Whether divisions are raised, but not in the land of this province: there is a hub, and it is the land of no corps that receives
 * them. The staff raises where most of a corps stands, or along its front. Where the screen cannot tell, this is false.
 */
function noCorpsHere(store: Store, province: number, land: Land): boolean {
  const { provinces, static: st, production: { receivers } } = store;
  if (!raises(store) || !receivers.length) return false;
  const here = land.get(province);
  const inHere = (p: number) => land.get(p) === here;
  if (here === undefined || !provinces.some((p, id) => p.hub > 0 && inHere(id))) return false;
  if (store.works.some((w) => w.kind === WorkKind.RAISE && inHere(w.province))) return false;
  // Who fights in enemy land walks back to the land next to it.
  const standsIn = (at: number) => new Set((land.has(at) ? [at] : st!.neighbours[at]).flatMap((p) => land.get(p) ?? []));
  return receivers.every(({ army, progress }) => {
    if (progress === ProductionProgress.GIVEN_UP) return true;
    const corps = store.armies.find((a) => a.id === army);
    // One with orders of its own is not on the front of its field army.
    const holder = corps && !corps.queue.length && corps.destination === undefined && store.armies.find((a) => a.id === corps.parent) || corps;
    const fronts = holder?.queue[0]?.kind === MissionKind.FRONT ? holder.queue[0].borders : [];
    if (fronts.length) return !fronts.some((b) => inHere(b.friendly));
    const troops = new Map<number, number>();
    for (const d of store.divisions) if (d.own && d.army === army) for (const l of standsIn(d.province)) troops.set(l, (troops.get(l) ?? 0) + 1);
    return troops.size > 0 && (troops.get(here) ?? 0) < Math.max(...troops.values());
  });
}

type Land = ReadonlyMap<number, number>;

/** The own land by province: a number for each that divisions can walk in, in a battle or not. */
export function walkable({ provinces, static: st }: Store): Land {
  const land = new Map<number, number>();
  const ours = (id: number) => !!provinces[id]?.own && st!.passable(id);
  for (let from = 0; from < provinces.length; from++) {
    if (land.has(from) || !ours(from)) continue;
    const seen = [from];
    land.set(from, from);
    for (const here of seen) for (const next of st!.neighbours[here]) if (!land.has(next) && ours(next)) {
      land.set(next, from);
      seen.push(next);
    }
  }
  return land;
}

/** Whether the land of a province borders on land of others: a way back could be won there. */
function borders(store: Store, province: number, land: Land): boolean {
  const { provinces, static: st } = store;
  return [...land].some(([p, l]) => l === land.get(province) && st!.neighbours[p].some((n) => st!.passable(n) && !provinces[n]?.own));
}

/** Whether a land has so many hubs, behind battles too. */
const hasHubs = (n: number) => (store: Store, here: number, land: Land): boolean => {
  let left = n;
  for (const [p, l] of land) if (l === here && store.provinces[p].hub > 0 && --left <= 0) return true;
  return false;
};

/** What a {@link Survey} is asked about a land. */
const OF_LAND = { noCorps: noCorpsHere, borders, hub: hasHubs(1), hubs: hasHubs(2) };

/** To ask it of many provinces, pass one survey for all. */
export function adviceFor(store: Store, province: number, survey = new Survey(store)): Advice {
  const { supply } = store;
  const withoutCorps = (closed: boolean) => !(closed && survey.ofLand("borders", province)) && survey.ofLand("noCorps", province);
  if (filledUp(store, province)) return "rally";
  if (supply.queued.includes(province)) return "queue";
  if (isCutOff(store, province, survey)) {
    const hub = store.provinces[province].hub > 0;
    if (hub && withoutCorps(true)) return "noCorps";
    // Another hub of this land, behind a battle, or one that might be won from here.
    return survey.ofLand("borders", province) || survey.ofLand(hub ? "hubs" : "hub", province) ? "cut" : hub ? "onlyHub" : "noHub";
  }
  // The staff knows what holds it up: it looked for a way out.
  if (supply.pent.includes(province)) {
    if (!on(store, ProductionKind.RAILS)) return "carry";
    return supply.walled.includes(province) ? "walled" : supply.unpaid.includes(province) ? "unpaid" : "widen";
  }
  if (supply.saving.includes(province)) return supply.rally.includes(province) ? "kept" : "saving";
  if (survey.reaches(province, true)) return "soon";
  if (withoutCorps(false)) return "noCorps"; // never with the raising off
  if (survey.gathers(province)) return "gathers"; // to turn the raising on, or to wait for it, frees nothing
  return raises(store) ? "full" : "use";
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
  if (unbacked(store, d)) return false; // it is over when the battle is
  const worn = d.strength < WORN * (store.static?.unitTypes[d.type]?.maxStrength ?? 0);
  if (d.lack === Lack.CUT) return portless(store, d.province) !== "building";
  if (d.lack === Lack.EMPTY && portless(store, d.province) === "building") return false;
  return (worn && (d.lack === Lack.EMPTY || d.lack === Lack.NARROW || d.lack === Lack.RAIDED || d.lack === Lack.FORBIDDEN));
}

/** Own divisions in a province by why they go short, the most first. Warships are supplied by the port they lie off. */
export function shortIn(store: Store, province: number): { why: string; divisions: number; urgent: boolean }[] {
  const by = new Map<string, { why: string; divisions: number; urgent: boolean }>();
  const off = (store.static?.lanes[province] ?? []).flatMap((sea) => store.divisionsIn(sea));
  const ships = off.filter((d) => d.own && store.isShip(d) && portOf(store, d) === province);
  for (const d of [...store.divisionsIn(province), ...ships]) {
    if (!d.own || d.lack === Lack.UNSPECIFIED) continue;
    const why = lackText(store, d);
    const at = by.get(why) ?? { why, divisions: 0, urgent: false };
    by.set(why, { why, divisions: at.divisions + 1, urgent: at.urgent || urgent(store, d) });
  }
  return [...by.values()].sort((a, b) => b.divisions - a.divisions);
}
