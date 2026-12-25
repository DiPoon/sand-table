// The seas the player closes to supplies: what the brush paints, and the ports it cuts off.

import { create } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it } from "vitest";
import { SnapshotSchema, WelcomeSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { lackText, shutHint, urgent } from "./lack";
import { Stroke } from "./ops";
import { seaNotices, SeaWatch } from "./sea-news";
import { Store } from "./store";
import { S } from "./strings";
import { mapOf } from "./testkit";
import { behindPort, boundThrough, isPortClosed, offPort, openedWith, opensAgain, severedBy, water } from "./waters";

// home(0) ~ 1 ~ 2 ~ 3 ~ isle(4) the short way, and home(0) ~ 5 ~ 6 ~ 7 ~ 8 ~ isle(4) the long one. Land 9 lies behind home.
const SEAS = [1, 2, 3, 5, 6, 7, 8];
const lane = (a: number, b: number) => ({ a, b, distance: 40n });

function mapWith(maxRoute: number) {
  return mapOf({
    terrains: [{ key: "plains", moveCost: 1000n, passable: true }, { key: "sea", moveCost: 1000n, passable: false, sea: true }],
    unitTypes: [{ key: "infantry", speed: 4n, maxOrg: 100, maxStrength: 100, raiseCost: 50_000n, raisePace: 1000n }],
    provinces: Array.from({ length: 10 }, (_, i) => ({ key: `p${i}`, terrain: SEAS.includes(i) ? 1 : 0 })),
    edges: [{ a: 0, b: 9, distance: 40n }],
    lanes: [lane(0, 1), lane(1, 2), lane(2, 3), lane(3, 4), lane(0, 5), lane(5, 6), lane(6, 7), lane(7, 8), lane(4, 8)],
    factions: [{ key: "azure" }, { key: "crimson" }],
    economy: { maxRoute },
  });
}

let store: Store;

function start(maxRoute = 20, sends = [{ id: 1, path: [0, 1, 2, 3, 4], left: 5000n }]) {
  store = new Store();
  store.welcome(create(WelcomeSchema, { factionId: 1, static: mapWith(maxRoute) }));
  store.snapshot(create(SnapshotSchema, {
    provinces: Array.from({ length: 10 }, (_, id) => ({
      id, visible: true, controller: SEAS.includes(id) ? 0 : 1, hub: id === 0 || id === 4 ? 1 : 0, factory: id === 9 ? 2 : id === 4 ? 1 : 0,
       own: SEAS.includes(id) ? undefined : { stock: 5000n },
    })),
    divisions: [{ id: 7, faction: 1, own: true, type: 0, name: "7사단", province: 4, strength: 50, org: 100 }],
    sends,
    faction: {},
  }));
}

beforeEach(() => start());

describe("the brush on the sea", () => {
  const paint = (erase: boolean, layers: number, initial: number[], ...path: number[]) => {
    const stroke = new Stroke(store.static!, erase, layers, initial, water(store.static!));
    for (const p of path) stroke.add(p);
    return stroke;
  };

  it("paints sea alone, as wide as it is", () => {
    expect(paint(false, 1, [], 0, 1, 4).changes()).toEqual({ added: [1], removed: [] });
    expect(paint(false, 2, [], 2).changes()).toEqual({ added: [1, 2, 3], removed: [] });
    expect(paint(false, 8, [], 1).changes()).toEqual({ added: [1, 2, 3], removed: [] }); // not over the land to the other side
  });

  it("tells only what it changed, whatever else is closed", () => {
    expect(paint(false, 1, [1, 6], 1, 2).changes()).toEqual({ added: [2], removed: [] });
    expect(paint(true, 1, [1, 6], 1, 2).changes()).toEqual({ added: [], removed: [1] });
    const both = paint(false, 1, [1], 2);
    both.take(true, 1);
    both.add(1);
    expect(both.changes()).toEqual({ added: [2], removed: [1] });
  });
});

describe("the ports that a closed sea cuts off", () => {
  it("is none while there is a way around", () => {
    expect(severedBy(store, new Set())).toEqual([]);
    expect(severedBy(store, new Set([2]))).toEqual([]);
    expect(severedBy(store, new Set([2, 6]))).toEqual([4]);
  });

  it("is one that the way around is too long for", () => {
    start(6);
    expect(severedBy(store, new Set([2]))).toEqual([]);
    start(5);
    expect(severedBy(store, new Set([2]))).toEqual([4]);
  });

  it("is one over the sea from home, or one that something goes to right now", () => {
    start(20, []);
    expect(severedBy(store, new Set([2, 6]))).toEqual([4]);
    start(20, [{ id: 1, path: [4, 3, 2, 1, 0], left: 5000n }]);
    expect(severedBy(store, new Set([2, 6]))).toEqual([0, 4]);
  });

  it("is none that no ship gets to anyway", () => {
    start(4, []);
    expect(severedBy(store, new Set([2]))).toEqual([]);
  });
});

describe("a port cut off by the player", () => {
  const plan = (severed: number[], forbidden = [2, 6]) => {
    store.planned(create(StaffPlanSchema, { supply: { forbidden, severed, divisions: severed.length ? [{ id: 7, why: Lack.FORBIDDEN }] : [] } }));
  };

  it("says so where the player looks", () => {
    plan([4]);
    expect(store.supply).toMatchObject({ forbidden: [2, 6], severed: [4] });
    expect(shutHint(store, 4)).toBe(S.seaNews.severed("p4", false));
    const [d] = store.divisions;
    expect(lackText(store, d)).toBe(S.lack[Lack.FORBIDDEN]);
    expect(urgent(store, d)).toBe(true);
    plan([]);
    expect(shutHint(store, 4)).toBe("");
  });

  it("is opened with its own button only if the seas right off it are all closed", () => {
    plan([4], [3]);
    expect(isPortClosed(store, 4)).toBe(false);
    plan([4], offPort(store.static!, 4));
    expect(store.supply.forbidden).toEqual([3, 8]);
    expect(isPortClosed(store, 4)).toBe(true);
    expect(isPortClosed(store, 9)).toBe(false); // no port has no seas to close
    expect(shutHint(store, 4)).toBe(S.seaNews.severed("p4", true));
  });

  it("says nothing of closed seas any more once none are, before the staff has looked again", () => {
    plan([4], []);
    expect(shutHint(store, 4)).toBe("");
  });

  it("is not opened with its own button while seas farther out are closed, nor called closed once a way is open", () => {
    plan([4], [2, 3, 6, 8]);
    expect(isPortClosed(store, 4)).toBe(true);
    expect(opensAgain(store, 4)).toBe(false);
    expect(shutHint(store, 4)).toBe(S.seaNews.severed("p4", false));
    plan([4], [2]);
    expect(shutHint(store, 4)).toBe("");
  });

  it("is opened together with a port that shares its seas", () => {
    plan([], [1, 5, 3, 8]);
    expect(openedWith(store, 4)).toEqual([]);
    store.static!.lanes[0].push(3);
    plan([], [1, 5, 3, 8]);
    expect(openedWith(store, 4)).toEqual([0]);
  });

  it("leaves other ports behind it that ships get to no more, but not those they never got to", () => {
    expect(behindPort(store, 0)).toEqual([4]);
    expect(behindPort(store, 4)).toEqual([]);
    plan([4], [1, 5]);
    expect(behindPort(store, 0)).toEqual([]);
  });

  it("tells who goes another way for the seas that are painted", () => {
    expect(boundThrough(store, new Set([2]))).toEqual([4]);
    expect(boundThrough(store, new Set([6]))).toEqual([]);
  });

  it("is told of once for as long as it lasts", () => {
    const watch = new SeaWatch();
    watch.observe(store);
    plan([4]);
    expect(watch.observe(store)).toEqual([{ kind: "severed", province: 4, whole: false }]);
    expect(watch.observe(store)).toEqual([]);
    expect(seaNotices([{ kind: "severed", province: 4, whole: false }], (p) => `P${p}`, String)).toMatchObject([{ text: S.seaNews.severed("P4", false), province: 4, urgent: true }]);
  });
});
