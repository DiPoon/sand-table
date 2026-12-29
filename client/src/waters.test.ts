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
import { behindPort, boundThrough, closedBesides, closedWith, heldUp, insteadOf, isPortClosed, offPort, onlyPort, portsBeside, openedWith, opensAgain, severedBy, water } from "./waters";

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

  it("is home if it waits for what is made over the sea", () => {
    start(20, []);
    store.supply = { ...store.supply, shut: [0] };
    expect(severedBy(store, new Set([2]))).toEqual([]);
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

  it("is not saved by another land over the sea that is cut off as well", () => {
    // A second isle at 10, that ships get to from the first by 11 alone, and from home by 2 as well.
    const st = store.static!;
    for (const [a, b] of [[4, 11], [11, 10], [2, 10]]) {
      (st.lanes[a] ??= []).push(b);
      (st.lanes[b] ??= []).push(a);
    }
    st.provinces[10] = { ...st.provinces[4], id: 10, key: "p10", name: "p10" };
    st.provinces[11] = { ...st.provinces[3], id: 11 };
    st.neighbours[10] = st.neighbours[11] = [];
    store.provinces[10] = { ...store.provinces[4], factory: 0 };
    store.provinces[11] = { ...store.provinces[3] };
    expect(severedBy(store, new Set([2, 6]))).toEqual([4, 10]);
    expect(behindPort(store, 0)).toEqual([4, 10]);
    // Unless something is on its way from there now.
    store.sends = [{ id: 2, path: [4, 11, 10], left: 5000, moved: 0, lost: 0 }];
    expect(severedBy(store, new Set([2, 6]))).toEqual([4]);
    store.sends = [];
    plan([4, 10], [2, 6]);
    expect(shutHint(store, 10)).toBe(S.seaNews.severed("p10", false));
    plan([4, 10], [2, 6, 3, 8, 11]);
    expect(isPortClosed(store, 4)).toBe(true);
    expect(opensAgain(store, 4)).toBe(false);
    expect(openedWith(store, 4)).toEqual([]);
    expect(isPortClosed(store, 10)).toBe(true);
    // The second one has the sea at 11 alone, which the seas off the first lead to.
    st.lanes[2] = st.lanes[2].filter((p) => p !== 10);
    st.lanes[10] = [11];
    st.lanes[3].push(11);
    st.lanes[11].push(3);
    plan([4, 10], [3, 8, 11]);
    expect(openedWith(store, 4)).toEqual([10]);
  });

  describe("of a land with two ports", () => {
    // The isle has a second port at 10, with the sea 11 off it that home leads to by 2.
    beforeEach(() => {
      const st = store.static!;
      for (const [a, b] of [[2, 11], [11, 10]]) {
        (st.lanes[a] ??= []).push(b);
        (st.lanes[b] ??= []).push(a);
      }
      st.provinces[10] = { ...st.provinces[4], id: 10, key: "p10", name: "p10" };
      st.provinces[11] = { ...st.provinces[3], id: 11 };
      st.neighbours[4].push(10);
      st.neighbours[10] = [4];
      st.neighbours[11] = [];
      store.provinces[10] = { ...store.provinces[4], factory: 0 };
      store.provinces[11] = { ...store.provinces[3] };
    });

    it("has supplies go to the other one, as long as ships get there", () => {
      expect(insteadOf(store, 4)).toEqual([10]);
      expect(insteadOf(store, 10)).toEqual([4]);
      plan([], [11]);
      expect(insteadOf(store, 4)).toEqual([]);
      plan([], [2]); // 10 lies behind that
      expect(insteadOf(store, 4)).toEqual([]);
      expect(insteadOf(store, 0)).toEqual([]); // it has no other port
    });

    it("is not asked about where supplies come from", () => {
      start(20, []);
      const st = store.static!;
      st.lanes[9] = [6];
      st.lanes[6].push(9);
      store.provinces[9] = { ...store.provinces[9], hub: 1 };
      expect(insteadOf(store, 0)).toEqual([]);
      expect(closedBesides(store, 0)).toEqual([]);
      store.supply = { ...store.supply, shut: [0] }; // unless it waits for some itself
      expect(insteadOf(store, 0)).toEqual([9]);
    });

    it("is told of when two are won at once, but not next to one that was open before", () => {
      const st = store.static!;
      st.provinces[12] = { ...st.provinces[10], id: 12 };
      st.neighbours[12] = [4];
      st.neighbours[4].push(12);
      st.lanes[12] = [11];
      st.lanes[11].push(12);
      store.provinces[12] = { ...store.provinces[10] };
      plan([], [3, 8]);
      expect(onlyPort(store, 10, [10, 12])).toEqual([4]);
      expect(onlyPort(store, 12, [10, 12])).toEqual([4]);
      expect(onlyPort(store, 10, [10])).toEqual([]);
    });

    it("is opened as a whole if all of it was closed", () => {
      plan([], [3, 8, 11]);
      expect(closedBesides(store, 4)).toEqual([10]);
      expect(closedBesides(store, 10)).toEqual([4]);
      plan([], [3, 8]);
      expect(closedBesides(store, 4)).toEqual([]);
      store.static!.lanes[10] = [3]; // it opens along with the first
      expect(closedBesides(store, 4)).toEqual([]);
    });

    it("is told of when one is won and all the others are closed", () => {
      const watch = new SeaWatch();
      const tell = (hub: number) => {
        store.provinces[10] = { ...store.provinces[10], hub };
        store.tick++;
        return watch.observe(store).filter((e) => e.kind === "another");
      };
      plan([], [3, 8]);
      expect(tell(1)).toEqual([]); // it was there from the start
      expect(tell(0)).toEqual([]);
      const news = tell(1);
      expect(news).toEqual([{ kind: "another", province: 10, closed: [4] }]);
      expect(seaNotices(news, (p) => `P${p}`, String)[0].text).toContain("P10에 항구를 얻음 · 뱃길을 막은 P4 대신");
      expect(onlyPort(store, 10, [10])).toEqual([4]);
      tell(0);
      expect(tell(1)).toEqual([]); // once a day
      for (const forbidden of [[3], [3, 8, 11], [3, 8, 2]]) { // one is open, it is closed too, no ship gets there
        store.tick += 100;
        plan([], forbidden);
        tell(0);
        expect(tell(1)).toEqual([]);
      }
    });

    it("names the others of its land, and says when ships are lost on the way there too", () => {
      expect(portsBeside(store, 4)).toEqual([10]);
      expect(S.waters.portInstead(["p10", "p11"], [], [])).not.toContain("지금은");
      expect(S.waters.portInstead(["p10", "p11"], ["p11"], [])).toContain("지금은 p11도 바닷길이 끊겨 있습니다");
      expect(S.waters.portInstead(["p10"], ["p10"], [])).toContain("지금은 거기도 바닷길이 끊겨 있습니다");
      expect(S.waters.portInstead(["p10", "p11"], ["p11"], ["p10"])).toContain("지금은 p10에서 싸우고 있어, 끝날 때까지 받지 못합니다");
      expect(S.waters.portClosed(["p10"], "shut")).toContain("지금은 거기도 바닷길이 끊김");
      expect(S.waters.portClosed(["p10"], "fighting")).toContain("지금은 거기서 싸우고 있어");
      expect(S.waters.portClosed(["p10"], null)).not.toContain("지금은");
    });

    it("tells which of the others take nothing in for now", () => {
      expect(heldUp(store, [4, 10])).toEqual({ shut: [], fighting: [] });
      store.provinces[10].inBattle = true;
      expect(heldUp(store, [4, 10])).toEqual({ shut: [], fighting: [10] });
      store.supply = { ...store.supply, shut: [4, 10] };
      expect(heldUp(store, [4, 10])).toEqual({ shut: [4, 10], fighting: [] });
    });

    it("counts what lies behind all that are closed together", () => {
      expect(behindPort(store, 4)).toEqual([]);
      plan([], [3, 8, 11]);
      expect(openedWith(store, 4, 10)).toEqual([]);
    });
  });

  it("closes a port as well that shares its seas", () => {
    expect(closedWith(store, [4])).toEqual([]);
    store.static!.lanes[0] = [3];
    expect(closedWith(store, [4])).toEqual([0]);
    plan([], [3]);
    expect(closedWith(store, [4])).toEqual([]); // it was closed before
  });

  it("does not tell to close a port that is closed", () => {
    store.planned(create(StaffPlanSchema, { supply: { shut: [4], forbidden: [2] } }));
    expect(shutHint(store, 4)).toBe(S.seaNews.shut("p4", true));
    store.planned(create(StaffPlanSchema, { supply: { shut: [4], forbidden: [3, 8] } }));
    expect(shutHint(store, 4)).toBe("");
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
