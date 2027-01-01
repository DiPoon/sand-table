import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Halt, StaticDataSchema, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, MissionKind, ProductionKind, ProductionProgress } from "./gen/sandtable/v1/staff_pb";
import { adviceFor, cutOff, fullText, haltText, lackText, lackWord, shortIn, Survey, urgent } from "./lack";
import { type Army, type Division, type Standing, StaticInfo, Store, type Work } from "./store";
import { placeName } from "./names";
import { S } from "./strings";

const division = (id: number, province: number, lack: Lack, strength = 100) =>
  ({ id, own: true, faction: 1, type: 0, province, lack, strength }) as Division;

function makeStore(...divisions: Division[]) {
  const store = new Store();
  store.static = new StaticInfo(create(StaticDataSchema, { unitTypes: [{ maxStrength: 100 }] }));
  store.factionId = 1;
  store.provinces = [1, 2].map((controller) => ({ controller, visible: true, inBattle: true, factory: 0, hub: 0 }));
  store.divisions = divisions;
  return store;
}

describe("why a division goes short", () => {
  it("is told in the words of the province: a battle at home is not one in enemy land", () => {
    const store = makeStore();
    const abroad = (lack: Lack, enteredFrom = 0) => lackText(store, { ...division(2, 1, lack), enteredFrom });
    expect(lackText(store, division(1, 0, Lack.EMPTY))).toBe(S.lack[Lack.EMPTY]);
    expect(abroad(Lack.EMPTY)).toBe(S.lackBehind.empty(placeName(store.static, 0)));
    expect(abroad(Lack.COMING)).toContain(S.lack[Lack.COMING]);
    expect(abroad(Lack.FIGHTING)).toContain("도 교전 중이라 받지 못함");
    expect(abroad(Lack.CUT)).toContain("의 보급이 끊김");
    store.provinces[0].controller = 2;
    expect(abroad(Lack.CUT)).toBe(S.lackBehind.lost(placeName(store.static, 0)));
    expect(abroad(Lack.CUT, -1)).toBe(S.lackBehind.sea);
    // The word that the list and the card have for it.
    for (const text of [S.lackBehind.sea, S.lackBehind.lost("")]) expect(text).toContain(S.lackShort[Lack.CUT]);
    expect(lackText(store, division(3, 0, Lack.UNSPECIFIED))).toBe("");
  });

  it("calls one that is cut off by the same word wherever it fights: the card of its corps counts it", () => {
    const store = makeStore();
    const word = (lack: Lack, province = 1) => lackWord(store, { ...division(2, province, lack), enteredFrom: -1 });
    expect([word(Lack.CUT), word(Lack.CUT, 0)]).toEqual(Array(2).fill(S.lackShort[Lack.CUT]));
    expect(word(Lack.FIGHTING)).toBe(S.lackShortBehind);
  });

  it("is for the player to act on when nothing can come, or too little comes to one that is worn", () => {
    const store = makeStore();
    const of = (lack: Lack, strength: number) => urgent(store, division(1, 0, lack, strength));
    expect(of(Lack.CUT, 100)).toBe(true);
    expect([of(Lack.NARROW, 89), of(Lack.EMPTY, 89)]).toEqual([true, true]);
    // One that fights in enemy land without anything behind it waits for the end of the battle.
    expect(urgent(store, { ...division(1, 1, Lack.CUT, 10), enteredFrom: -1 })).toBe(false);
    expect([of(Lack.NARROW, 95), of(Lack.COMING, 10), of(Lack.FIGHTING, 10)]).toEqual([false, false, false]);
  });

  it("tells one that is cut off when it cannot get out by itself", () => {
    const store = new Store();
    // Our 0 and 1, the enemy's 2. It takes a quarter of the organization to break out.
    store.static = new StaticInfo(create(StaticDataSchema, {
      unitTypes: [{ maxStrength: 100, maxOrg: 100 }], terrains: [{ passable: true }], provinces: [{}, {}, {}],
      edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }], operations: { minAdvanceOrg: 250n },
    }));
    store.factionId = 1;
    const own = { stock: 0, factoryWork: 0, hubWork: 0 };
    store.provinces = [1, 1, 2].map((controller) => ({ controller, visible: true, inBattle: false, factory: 0, hub: 0, ...(controller === 1 && { own }) }));
    const text = (org: number, lack = Lack.CUT) => lackText(store, { ...division(1, 0, lack), org });
    expect(text(24)).toBe(`${S.lack[Lack.CUT]} · ${S.trapped}`);
    expect([text(25), text(24, Lack.EMPTY)]).toEqual([S.lack[Lack.CUT], S.lack[Lack.EMPTY]]);
    // One that is whole hears what a battle would cost it.
    expect(text(100)).toBe(`${S.lackShort[Lack.CUT]} · ${S.unjoined} · ${S.cutWhole}`);
    // Its own land leads to a hub, which is fought over: it may walk there.
    const [, empty, enemy] = store.provinces;
    for (const facility of [{ hub: 1 }, { factory: 1 }]) {
      store.provinces[1] = { ...empty, ...facility, inBattle: true };
      expect(text(24)).toBe(S.lack[Lack.CUT]);
      // One in the land of the enemy is none.
      [store.provinces[1], store.provinces[2]] = [empty, { ...enemy, ...facility }];
      expect(text(24)).toBe(`${S.lack[Lack.CUT]} · ${S.trapped}`);
    }
  });

  it("does not say that one recovers which is cut off", () => {
    const store = makeStore();
    const waits = (lack: Lack) => haltText(store, { ...division(1, 0, lack), path: [1], halt: Halt.ORGANIZATION });
    expect(waits(Lack.EMPTY)).toContain("회복 중");
    expect(waits(Lack.CUT)).not.toContain("회복 중");
    expect(waits(Lack.CUT)).toBe(S.haltCut("#1"));
  });

  it("is no promise to a division on its way out of enemy land", () => {
    const leaving = { ...division(1, 1, Lack.FIGHTING), retreating: true };
    expect(lackText(makeStore(leaving), leaving)).toBe(S.lackLeaving);
  });

  it("is added up for a province, without the divisions of others", () => {
    const other = { ...division(9, 0, Lack.NARROW), own: false };
    const store = makeStore(division(1, 0, Lack.COMING), division(2, 0, Lack.NARROW, 50), division(3, 0, Lack.NARROW), division(4, 0, Lack.UNSPECIFIED), other);
    expect(shortIn(store, 0)).toEqual([
      { why: S.lack[Lack.NARROW], divisions: 2, urgent: true },
      { why: S.lack[Lack.COMING], divisions: 1, urgent: false },
    ]);
  });
});

describe("what frees a factory without room", () => {
  // Our 0 - 1 - 2 in a row, with the factory in 0 and a hub in 2.
  const make = () => {
    const store = new Store();
    store.static = new StaticInfo(create(StaticDataSchema, {
      terrains: [{ passable: true }], provinces: [{}, {}, {}], edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }],
      economy: { hubStorage: [2_000_000n], cellStorage: 500_000n },
    }));
    store.factionId = 1;
    store.provinces = [0, 1, 2].map((p) => ({
      controller: 1, visible: true, inBattle: false, factory: p === 0 ? 1 : 0, hub: p === 2 ? 1 : 0, own: { stock: p === 2 ? 2000 : 0, factoryWork: 0, hubWork: 0 },
    }));
    return store;
  };

  it("is told for all factories at once as for each of them", () => {
    // Land of all shapes: what is ours, where there is a battle, hubs, what waits and what is filled up.
    let state = 7;
    const any = (n: number) => Math.floor((state = (state * 48271) % 2147483647) / 1000) % n;
    const told = new Set<number>();
    for (let round = 0; round < 60; round++) {
      const [width, height] = [2 + any(7), 1 + any(5)];
      const ids = Array.from({ length: width * height }, (_, i) => i);
      const edges = ids.flatMap((i) => [...((i + 1) % width ? [{ a: i, b: i + 1 }] : []), ...(i + width < ids.length ? [{ a: i, b: i + width }] : [])]);
      const store = new Store();
      store.static = new StaticInfo(create(StaticDataSchema, {
        terrains: [{ passable: true }, {}], provinces: ids.map(() => ({ terrain: any(9) ? 0 : 1 })), edges,
        economy: { hubStorage: [2_000_000n], cellStorage: 500_000n },
      }));
      store.factionId = 1;
      store.provinces = ids.map(() => {
        const own = any(3) > 0;
        return { controller: own ? 1 : 2, visible: true, inBattle: !any(6), factory: 1, hub: any(4) ? 0 : 1, own: own ? { stock: 0, factoryWork: 0, hubWork: 0 } : undefined };
      });
      store.supply.queued = ids.filter(() => !any(6));
      store.supply.rally = ids.filter(() => !any(6));
      if (any(2)) store.production.list.lines.find((l) => l.kind === ProductionKind.RAISE)!.on = true;
      const ours = ids.filter((id) => store.provinces[id].own);
      // From each of them, over open land, as it is meant: does any other hub lie there?
      const open = (id: number) => !!store.provinces[id].own && !store.provinces[id].inBattle && store.static!.passable(id);
      const alone = (from: number) => {
        const seen = new Set([from]);
        for (const here of seen) for (const next of store.static!.neighbours[here]) if (open(next)) seen.add(next);
        return ![...seen].some((id) => id !== from && store.provinces[id].hub > 0);
      };
      const raises = store.production.list.lines.find((l) => l.kind === ProductionKind.RAISE)!.on;
      const hub = (id: number) => store.provinces[id].hub > 0;
      // Of a hub alone in its land that the player fills up, that is what holds it up; one in a battle sends nowhere anyway.
      const waits = (id: number) => store.supply.queued.includes(id) || ((!hub(id) || open(id)) && store.supply.rally.includes(id));
      const cut = cutOff(store, ours);
      expect(cut).toEqual(ours.filter((id) => !waits(id) && (!hub(id) || raises) && alone(id)));
      const survey = new Survey(store);
      expect(ours.map((id) => adviceFor(store, id, survey))).toEqual(ours.map((id) => adviceFor(store, id)));
      expect(cut).toEqual(ours.filter((id) => ["cut", "noHub", "onlyHub"].includes(adviceFor(store, id, survey))));
      told.add(cut.length);
      // The land of the last view is kept: what is lost, won, or fought over since is seen all the same.
      for (let view = 0; view < 4; view++) {
        const p = store.provinces[any(ids.length)];
        if (any(2)) p.inBattle = !p.inBattle;
        else p.own = p.own ? undefined : { stock: 0, factoryWork: 0, hubWork: 0 };
        if (!any(3)) p.hub = 1 - p.hub;
        const held = ids.filter((id) => store.provinces[id].own);
        expect(cutOff(store, held)).toEqual(held.filter((id) => !waits(id) && (!hub(id) || raises) && alone(id)));
      }
    }
    expect(told.size).toBeGreaterThan(4);
  });

  it("goes over the land once, however many factories stand still", () => {
    const row = Array.from({ length: 200 }, (_, i) => i);
    const looked = (stopped: number, room: boolean) => {
      const store = new Store();
      store.static = new StaticInfo(create(StaticDataSchema, {
        terrains: [{ passable: true }], provinces: row.map(() => ({})), edges: row.slice(1).map((i) => ({ a: i - 1, b: i })),
        economy: { hubStorage: [2_000_000n], cellStorage: 500_000n },
      }));
      store.factionId = 1;
      // Without a way out, or with a full hub at the end; and divisions are raised, for a corps that stands there.
      store.provinces = row.map((i) => ({
        controller: 1, visible: true, inBattle: false, factory: 1, hub: Number(room && i === 199), own: { stock: 2000, factoryWork: 0, hubWork: 0 },
      }));
      store.production.list.lines.find((l) => l.kind === ProductionKind.RAISE)!.on = true;
      store.production.receivers = [{ army: 1, progress: ProductionProgress.WORKING }];
      store.divisions = [{ ...division(1, 0, Lack.UNSPECIFIED), army: 1 }];
      let steps = 0;
      const { divisions } = store;
      Object.defineProperty(store, "divisions", { get: () => (steps += 100, divisions) }); // may be thousands
      const { neighbours } = store.static;
      Object.assign(store.static, { neighbours: new Proxy(neighbours, { get: (all, at) => (steps++, Reflect.get(all, at)) }) });
      const survey = new Survey(store);
      const ids = row.slice(0, stopped);
      expect(cutOff(store, ids, survey)).toEqual(room ? [] : ids);
      expect(new Set(ids.map((id) => adviceFor(store, id, survey)))).toEqual(new Set([room ? "full" : "noHub"]));
      return steps;
    };
    for (const room of [false, true]) expect(looked(150, room)).toBeLessThan(looked(1, room) + 200);
  });

  const turn = (store: Store, kind: ProductionKind, on = true) => (store.production.list.lines.find((l) => l.kind === kind)!.on = on);

  it("is to use more, or that it is used, where no hub has room", () => {
    const store = make();
    expect(adviceFor(store, 0)).toBe("use");
    turn(store, ProductionKind.FACTORIES); // which make more still
    expect(adviceFor(store, 0)).toBe("use");
    turn(store, ProductionKind.RAISE);
    turn(store, ProductionKind.RAILS); // of no use: the ways are not full
    expect(adviceFor(store, 0)).toBe("full");
  });

  it("is a corps to raise for, where divisions are raised but no corps that receives them stands", () => {
    // 3 is own land over water, and 4 is enemy land next to ours.
    const store = make();
    store.static = new StaticInfo(create(StaticDataSchema, {
      terrains: [{ passable: true }], provinces: [{}, {}, {}, {}, {}], edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }, { a: 2, b: 4 }],
      economy: { hubStorage: [2_000_000n], cellStorage: 500_000n },
    }));
    store.provinces.push({ ...store.provinces[2], own: { stock: 0, factoryWork: 0, hubWork: 0 } }, { controller: 2, visible: true, inBattle: false, factory: 0, hub: 0 });
    const corps = (army: number, ...at: number[]) => at.map((p, i) => ({ ...division(army * 10 + i, p, Lack.UNSPECIFIED), army }));
    store.production.receivers = [{ army: 1, progress: ProductionProgress.WORKING }];
    store.divisions = [...corps(1, 3), ...corps(2, 0)];
    expect(adviceFor(store, 0)).toBe("use"); // nothing is raised at all
    turn(store, ProductionKind.RAISE);
    expect(adviceFor(store, 0)).toBe("noCorps");
    // The only hub of its land, and nobody else's land next to it: there is no way to win back.
    expect(adviceFor(store, 3)).toBe("onlyHub");
    store.divisions = corps(1, 0);
    expect(adviceFor(store, 3)).toBe("noCorps");
    expect(cutOff(store, [0, 3])).toEqual([3]);
    // One that stands there, or fights next to it, is raised for there.
    for (const at of [0, 2, 4]) {
      store.divisions = corps(1, 3, at);
      expect(adviceFor(store, 0)).toBe("full");
    }
    // Not where fewer of it stand, unless its front is there.
    store.divisions = corps(1, 3, 3, 0);
    expect(adviceFor(store, 0)).toBe("noCorps");
    const front = (friendly: number) => [{ id: 1, queue: [{ kind: MissionKind.FRONT, borders: [{ friendly, hostile: 4 }] }] } as Army];
    store.armies = front(2);
    expect(adviceFor(store, 0)).toBe("full");
    store.armies = front(3);
    store.divisions = corps(1, 0);
    expect(adviceFor(store, 0)).toBe("noCorps");
    // A corps with orders of its own takes them where it stands, not on the front of its field army.
    store.armies = [{ ...front(3)[0], id: 9 }, { id: 1, parent: 9, queue: [] as Army["queue"] } as Army];
    expect(adviceFor(store, 0)).toBe("noCorps");
    store.armies[1].queue = [{ kind: MissionKind.OCCUPY, borders: [] as Army["queue"][number]["borders"] } as Army["queue"][number]];
    expect(adviceFor(store, 0)).toBe("full");
    store.armies = [];
    // Nor for one whose divisions the player cancelled.
    store.production.receivers = [{ army: 1, progress: ProductionProgress.GIVEN_UP }];
    expect(adviceFor(store, 0)).toBe("noCorps");
    store.production.receivers = [{ army: 1, progress: ProductionProgress.WORKING }];
    // A single hub that the enemy has cut off: a way back can be won.
    store.provinces[3].controller = 2;
    store.provinces[1].own = undefined;
    store.divisions = corps(1, 0);
    expect(adviceFor(store, 2)).toBe("cut");
    store.provinces[1].own = { stock: 0, factoryWork: 0, hubWork: 0 };
    store.divisions = corps(1, 3);
    store.works = [{ kind: WorkKind.RAISE, province: 2 } as Work];
    expect(adviceFor(store, 0)).toBe("full");
    store.works = [];
    // Without any that receive, divisions are raised for no corps, anywhere; of an empty one the land is not known.
    store.production.receivers = [];
    expect(adviceFor(store, 0)).toBe("full");
    store.production.receivers = [{ army: 5, progress: ProductionProgress.WORKING }];
    expect(adviceFor(store, 0)).toBe("full");
  });

  it("is to carry more away where the ways are full, whatever the list uses", () => {
    const store = make();
    store.supply.pent = [0];
    expect(adviceFor(store, 0)).toBe("carry"); // the front waits for it: nothing is left over
    turn(store, ProductionKind.RAISE);
    expect(adviceFor(store, 0)).toBe("carry");
    turn(store, ProductionKind.RAILS);
    expect(adviceFor(store, 0)).toBe("widen");
    // That another place has no way to widen says nothing of this one.
    store.production.standings = [{ kind: ProductionKind.RAILS, progress: ProductionProgress.BARREN } as Standing];
    store.supply.walled = [1];
    expect(adviceFor(store, 0)).toBe("widen");
    store.supply.unpaid = [0];
    expect(fullText(store, 0)).toBe("");
    expect(adviceFor(store, 0)).toBe("unpaid");
    store.supply.walled = [0];
    expect(adviceFor(store, 0)).toBe("walled");
    expect(S.advice.unpaid).toContain("값을 댈 생산품이 모자랍니다");
    expect(S.advice.walled).toContain("더 나를 길을 찾지 못했습니다");
  });

  it("is not that the hubs are full while one of them has room", () => {
    const store = make();
    const hub = store.provinces[2];
    hub.own!.stock = 0.5 * store.storage(hub);
    for (const kind of [ProductionKind.FACTORIES, ProductionKind.RAISE]) {
      expect(adviceFor(store, 0)).toBe("soon");
      turn(store, kind);
    }
    hub.own!.stock = 0.8 * store.storage(hub);
    expect(adviceFor(store, 0)).toBe("full");
    hub.own!.stock = 0;
    hub.inBattle = true;
    expect(adviceFor(store, 0)).toBe("cut");
  });

  it("is to let go of the hubs where the player gathers in all of them, and not to wait", () => {
    const store = make();
    store.supply.rally = [2];
    for (const kind of [ProductionKind.FACTORIES, ProductionKind.RAISE]) {
      expect(adviceFor(store, 0)).toBe("gathers");
      turn(store, kind);
    }
    expect(S.advice.gathers).not.toBe(S.advice.full);
    expect(S.advice.gathers).toContain("모으기를 거두면");
    // While there is another, divisions are raised there and free it.
    store.provinces[1].hub = 1;
    store.provinces[1].own!.stock = store.storage(store.provinces[1]);
    expect(adviceFor(store, 0)).toBe("full");
    store.supply.rally = [1, 2];
    expect(adviceFor(store, 0)).toBe("gathers");
    // At the only hub of the land too: that there is no other is not what holds it up.
    store.provinces[1].hub = 0;
    store.supply.rally = [2];
    expect(adviceFor(store, 2)).toBe("gathers");
    expect(cutOff(store, [2])).toEqual([]);
    // Where no corps receives, to let go would not help.
    store.production.receivers = [{ army: 1, progress: ProductionProgress.GIVEN_UP }];
    expect(adviceFor(store, 0)).toBe("noCorps");
  });

  it("is that it is kept for what uses it there, and not that the hubs are full", () => {
    const store = make();
    store.supply.saving = [0];
    expect(adviceFor(store, 0)).toBe("saving");
    turn(store, ProductionKind.RAISE);
    expect(adviceFor(store, 0)).toBe("saving");
    store.supply.pent = [0];
    expect(adviceFor(store, 0)).toBe("carry");
    // A hub is full since the player wants it so, whatever else may use it there.
    store.provinces[1].hub = 1;
    store.supply.saving = [2];
    expect(adviceFor(store, 2)).toBe("saving");
    store.supply.rally = [2];
    expect(adviceFor(store, 2)).toBe("kept");
  });

  it("is said in the panel of the province, each in its own words", () => {
    const store = make();
    const full = (more: object) => {
      store.provinces[0] = { ...store.provinces[0], factory: 1, ...more };
      return fullText(store, 0);
    };
    const own = (stock: number) => ({ own: { stock, factoryWork: 0, hubWork: 0 } });
    expect(full(own(store.storage(store.provinces[0]) - 1))).toBe("");
    expect(full(own(store.storage(store.provinces[0])))).toBe("칸이 가득 차 생산 시설이 멈춤 · 닿는 허브에 자리가 거의 없습니다. 자동 생산 목록의 사단 창설을 켜면 남는 생산품을 씁니다");
    store.supply.saving = [0];
    expect(fullText(store, 0)).toContain("쓸 몫으로 쌓아 두고 있습니다");
    store.supply.pent = [0];
    expect(fullText(store, 0)).toContain("나가는 길 어딘가가 한도까지 찼습니다. 철도를 넓히거나");
    store.supply.queued = [0];
    expect(fullText(store, 0)).toContain("차례를 기다립니다");
    expect(full({ inBattle: true })).toBe("");
    expect(S.lack[Lack.WAITING]).toContain("차례를 기다림");
    expect(S.lack[Lack.NARROW]).toContain("구간이 좁음");
  });

  it("is that there is no other hub, where none was cut off and none can be won", () => {
    const store = make();
    store.provinces[2].hub = 0;
    expect(adviceFor(store, 0)).toBe("noHub");
    expect(S.advice.noHub).not.toMatch(/길|다른/);
    // Its own hub is no way out, and there is no other one.
    store.provinces[0].hub = 1;
    turn(store, ProductionKind.RAISE);
    expect(adviceFor(store, 0)).toBe("onlyHub");
    store.provinces[0].hub = 0;
    // Behind a battle on own land there is one, and land of others next to it may hold one.
    store.provinces[2].hub = 1;
    store.provinces[1].inBattle = true;
    expect(adviceFor(store, 0)).toBe("cut");
    store.provinces[1].inBattle = false;
    store.provinces[2] = { ...store.provinces[2], controller: 2, own: undefined };
    expect(adviceFor(store, 0)).toBe("cut");
  });

  it("is to win back the way where no hub can be reached, and to take back the order that fills it up", () => {
    const store = make();
    store.provinces[1].inBattle = true;
    expect(adviceFor(store, 0)).toBe("cut");
    store.provinces[1] = { ...store.provinces[1], inBattle: false, controller: 2, own: undefined };
    expect(adviceFor(store, 0)).toBe("cut");
    store.supply.queued = [0];
    expect(adviceFor(store, 0)).toBe("queue");
    store.supply.rally = [0];
    expect(adviceFor(store, 0)).toBe("rally");
  });
});
