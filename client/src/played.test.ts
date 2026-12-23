import { expect, it } from "vitest";
import { dropOldPlans, Played, type LocalStorageLike } from "./played";

function shelf(full = false) {
  const kept = new Map<string, string>([["sandtable.name", "carol"]]);
  return {
    kept,
    get length() {
      return kept.size;
    },
    key: (i: number) => [...kept.keys()][i] ?? null,
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => {
      if (full) throw new Error("full");
      kept.set(key, value);
    },
    removeItem: (key: string) => void kept.delete(key),
  } satisfies LocalStorageLike & { kept: Map<string, string> };
}

it("knows the matches of this browser over a reload, by faction, and forgets the oldest", () => {
  const storage = shelf();
  let time = 0;
  const played = new Played(storage, () => ++time);
  played.mark("m1", 3);
  played.mark("m1", 3);
  expect([played.has("m1", 3), played.has("m1", 2), played.has("m2", 3)]).toEqual([true, false, false]);
  expect(new Played(storage).has("m1", 3)).toBe(true);
  for (let i = 2; i <= 21; i++) played.mark(`m${i}`, 1);
  expect([new Played(storage).has("m1", 3), new Played(storage).has("m2", 1)]).toEqual([false, true]);
  expect(storage.getItem("sandtable.name")).toBe("carol");
});

it("goes on without room to write", () => {
  const played = new Played(shelf(true));
  played.mark("m", 1);
  expect(played.has("m", 1)).toBe(true);
});

it("writes over nothing that another tab keeps, even if it has not heard of it", () => {
  const storage = shelf();
  new Played(storage).mark("m", 1);
  const touched: string[] = [];
  new Played({ ...storage, get length() { return 0; }, getItem: () => null, setItem: (key) => void touched.push(key) }).mark("m", 2);
  expect(touched).toEqual(["sandtable.played.m.2"]);
});

it("removes the plans of matches that the browser kept before the server did, and nothing else", () => {
  const storage = shelf();
  for (const key of ["sandtable.plan.a.1", "sandtable.played.a.1", "sandtable.plan.b.2"]) storage.setItem(key, "x");
  dropOldPlans(storage);
  expect([...storage.kept.keys()]).toEqual(["sandtable.name", "sandtable.played.a.1"]);
});
