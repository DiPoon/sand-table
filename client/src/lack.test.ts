import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Lack, ProductionKind } from "./gen/sandtable/v1/staff_pb";
import { adviceFor, lackText, shortIn, urgent } from "./lack";
import { type Division, StaticInfo, Store } from "./store";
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
    const [home, abroad] = [division(1, 0, Lack.FIGHTING), division(2, 1, Lack.FIGHTING)];
    const store = makeStore(home, abroad);
    expect(lackText(store, home)).toBe(S.lack[Lack.FIGHTING]);
    expect(lackText(store, abroad)).toBe(S.lackAbroad);
    expect(lackText(store, division(3, 0, Lack.UNSPECIFIED))).toBe("");
  });

  it("is for the player to act on when nothing can come, or too little comes to one that is worn", () => {
    const store = makeStore();
    const of = (lack: Lack, strength: number) => urgent(store, division(1, 0, lack, strength));
    expect(of(Lack.CUT, 100)).toBe(true);
    expect([of(Lack.NARROW, 89), of(Lack.EMPTY, 89)]).toEqual([true, true]);
    expect([of(Lack.NARROW, 95), of(Lack.COMING, 10), of(Lack.FIGHTING, 10)]).toEqual([false, false, false]);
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
    }));
    store.factionId = 1;
    store.provinces = [0, 1, 2].map((p) => ({
      controller: 1, visible: true, inBattle: false, factory: p === 0 ? 1 : 0, hub: p === 2 ? 1 : 0, own: { stock: 0, factoryWork: 0, hubWork: 0 },
    }));
    return store;
  };

  it("is to use more, and to carry more away once the list does that", () => {
    const store = make();
    expect(adviceFor(store, 0)).toBe("use");
    const turnOn = (kind: ProductionKind) => (store.production.list.lines.find((l) => l.kind === kind)!.on = true);
    turnOn(ProductionKind.FACTORIES); // which make more still
    expect(adviceFor(store, 0)).toBe("use");
    turnOn(ProductionKind.RAISE);
    expect(adviceFor(store, 0)).toBe("carry");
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
