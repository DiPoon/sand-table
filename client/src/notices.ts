// What happens on its own and the player should hear of: a division is ready
// or destroyed, a facility is built or taken, the stocks have run dry, a factory stands still for
// want of room. Compares each view with the one before. Knows the store, not the DOM.

import { RejectReason, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { ProductionKind } from "./gen/sandtable/v1/staff_pb";
import { MAX_WAYPOINTS } from "./ops";
import type { Division, Store } from "./store";
import { S } from "./strings";

export type Happening =
  | { kind: "lost"; name: string; province: number }
  | { kind: "taken"; factory: boolean; hub: boolean; province: number }
  | { kind: "raised"; name: string; province: number }
  | { kind: "built"; facility: WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL; level: number; province: number }
  | { kind: "empty" }
  | { kind: "stopped"; province: number; automatic: boolean };

/** Stocks at or below this share of what the hubs hold count as run dry. */
export const DRY = 0.01;
/** They have to come back to this share before running dry is news again. */
export const REFILLED = 0.1;

/** A factory without room stands still for so many ticks before it is news: one that goes on and off again is not. */
export const STOPPED_FOR = 6;
/** Its province has to come down to this share of what it holds before it is news again. */
export const ROOM_AGAIN = 0.8;
/** The production list uses up what is left over once one of these is on. */
const SPENDS = [ProductionKind.RAISE, ProductionKind.FACTORIES];

export function runDry(store: Store): boolean {
  const { stock, storage } = store.stockpile();
  return storage > 0 && stock <= storage * DRY;
}

interface Seen {
  divisions: Map<number, { name: string; province: number }>;
  facilities: { own: boolean; factory: number; hub: number }[];
  rails: Map<string, number>;
  /** What the production list was building and raising: that it is done is no news. */
  auto: { sites: Set<string>; raised: string[] };
}

const site = (kind: WorkKind, a: number, b: number) => `${kind}:${a}:${b}`;
const recruit = (province: number, type: number, army: number) => `${province}:${type}:${army}`;

export class Watch {
  private seen: Seen | null = null;
  private dry = true;
  /** Provinces whose factory stands still for want of room, and for how many views. Infinity once told. */
  private stopped = new Map<number, number>();

  /** Starts over from a view that is not the next one: what it shows is no news. */
  reset() {
    this.seen = null;
  }

  observe(store: Store): Happening[] {
    const last = this.seen;
    const auto = store.works.filter((w) => store.building.byList(w));
    const { stock, storage } = store.stockpile();
    this.seen = {
      divisions: new Map(store.divisions.filter((d) => d.own).map((d) => [d.id, { name: d.name, province: d.province }])),
      facilities: store.provinces.map((p) => ({ own: !!p.own, factory: p.factory, hub: p.hub })),
      rails: new Map(store.rails.filter((r) => r.work !== undefined).map((r) => [`${r.a}-${r.b}`, r.level])),
      auto: {
        sites: new Set(auto.filter((w) => w.kind !== WorkKind.RAISE).map((w) => site(w.kind, w.province, w.other))),
        raised: auto.filter((w) => w.kind === WorkKind.RAISE).map((w) => recruit(w.province, w.unitType, w.army)),
      },
    };
    const full = this.watchRoom(store, !last);
    if (!last) {
      this.dry = stock < storage * REFILLED;
      return [];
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
      if (!last.auto.sites.has(site(facility, province, other))) news.push({ kind: "built", facility, level, province });
    };
    for (const [id, d] of last.divisions) {
      if (!this.seen.divisions.has(id)) news.push({ kind: "lost", ...d });
    }
    for (const d of store.divisions) {
      if (d.own && !last.divisions.has(d.id) && !ordered(d)) news.push({ kind: "raised", name: d.name, province: d.province });
    }
    this.seen.facilities.forEach((now, province) => {
      const before = last.facilities[province];
      if (before?.own && !now.own && (before.factory || before.hub)) {
        news.push({ kind: "taken", factory: before.factory > 0, hub: before.hub > 0, province });
      }
      // A captured facility is no new one.
      if (!now.own || !before?.own) return;
      if (now.factory > before.factory) built(WorkKind.FACTORY, now.factory, province);
      if (now.hub > before.hub) built(WorkKind.HUB, now.hub, province);
    });
    for (const r of store.rails) {
      const before = last.rails.get(`${r.a}-${r.b}`);
      // A first level shows as 0 while it is under construction.
      if (r.work !== undefined && before !== undefined && r.level > before) {
        built(WorkKind.RAIL, r.level, r.a, r.b);
      }
    }
    if (!this.dry && runDry(store)) {
      this.dry = true;
      // A list that spends all there is does what it was asked to.
      if (!auto.length) news.push({ kind: "empty" });
    } else if (stock >= storage * REFILLED) this.dry = false;
    const automatic = store.building.list().lines.some((l) => l.on && SPENDS.includes(l.kind));
    news.push(...full.map((province): Happening => ({ kind: "stopped", province, automatic })));
    return news;
  }

  /** Factories that have just stood still for long enough. What the first view shows is no news. */
  private watchRoom(store: Store, first: boolean): number[] {
    for (const [p] of this.stopped) {
      const view = store.provinces[p];
      if (!view?.own || view.factory <= 0 || view.own.stock < ROOM_AGAIN * store.storage(view)) this.stopped.delete(p);
    }
    const news: number[] = [];
    for (const p of store.stopped()) {
      const ticks = first ? Infinity : (this.stopped.get(p) ?? 0) + 1;
      if (ticks === STOPPED_FOR) news.push(p);
      this.stopped.set(p, ticks >= STOPPED_FOR ? Infinity : ticks);
    }
    return news;
  }
}

/** One line for everything that came together, and where it leads: the first place. */
export function bundle(news: readonly Happening[], nameOf: (province: number) => string): { text: string; province?: number } {
  const lost = news.filter((n) => n.kind === "lost");
  const taken = news.filter((n) => n.kind === "taken");
  const raised = news.filter((n) => n.kind === "raised");
  const built = news.filter((n) => n.kind === "built");
  const rails = built.filter((b) => b.facility === WorkKind.RAIL);
  const sites = built.filter((b) => b.facility !== WorkKind.RAIL);
  const parts: string[] = [];
  if (lost.length) parts.push(lost.length === 1 ? S.notice.lost(lost[0].name) : S.notice.lostMany(lost.length));
  if (taken.length === 1) {
    const [{ factory, hub, province }] = taken;
    const what = factory && hub ? S.notice.both(S.factory, S.supplyHub) : factory ? S.factory : S.supplyHub;
    parts.push(S.notice.taken(what, nameOf(province)));
  } else if (taken.length) parts.push(S.notice.takenMany(taken.length));
  if (raised.length) parts.push(raised.length === 1 ? S.notice.raised(raised[0].name) : S.notice.raisedMany(raised.length));
  if (sites.length === 1) {
    const [{ facility, province, level }] = sites;
    parts.push(S.notice.built(facility === WorkKind.HUB ? S.supplyHub : S.factory, nameOf(province), level));
  } else if (sites.length) parts.push(S.notice.builtMany(sites.length));
  if (rails.length) parts.push(S.notice.builtRails(rails.length));
  if (news.some((n) => n.kind === "empty")) parts.push(S.notice.empty);
  const stopped = news.filter((n) => n.kind === "stopped");
  if (stopped.length) {
    parts.push(stopped.length === 1 ? S.notice.stopped(nameOf(stopped[0].province)) : S.notice.stoppedMany(stopped.length));
    parts.push(stopped[0].automatic ? S.notice.carryIt : S.notice.useIt);
  }
  return { text: parts.join(" · "), province: (lost[0] ?? taken[0] ?? raised[0] ?? sites[0] ?? rails[0] ?? stopped[0])?.province };
}

/**
 * Why an order of the player was refused, in words. `queued`: it was one more stop of a division's
 * way. `unsent`: the connection had gone when it came to be sent. `staffDown`: the match goes on
 * without a staff.
 */
export function refusal(reason: RejectReason, how: { queued: boolean; unsent: boolean; staffDown: boolean }): string {
  if (how.queued && reason === RejectReason.PLAN_FULL) return S.stopsFull(MAX_WAYPOINTS);
  if (reason === RejectReason.UNSPECIFIED && how.unsent) return S.conn.closed;
  if (reason === RejectReason.UNSPECIFIED && how.staffDown) return S.staffDownOrder; // the order the staff stopped on
  return S.reject[reason] ?? S.reject[0];
}
