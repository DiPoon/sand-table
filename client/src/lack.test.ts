import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Lack } from "./gen/sandtable/v1/staff_pb";
import { lackText, shortIn, urgent } from "./lack";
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

  it("is added up for a province, without the divisions of others", () => {
    const other = { ...division(9, 0, Lack.NARROW), own: false };
    const store = makeStore(division(1, 0, Lack.COMING), division(2, 0, Lack.NARROW, 50), division(3, 0, Lack.NARROW), division(4, 0, Lack.UNSPECIFIED), other);
    expect(shortIn(store, 0)).toEqual([
      { why: S.lack[Lack.NARROW], divisions: 2, urgent: true },
      { why: S.lack[Lack.COMING], divisions: 1, urgent: false },
    ]);
  });
});
