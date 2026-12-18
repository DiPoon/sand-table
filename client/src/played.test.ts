import { expect, it } from "vitest";
import { Played, type PlayedStorage } from "./played";

function shelf(full = false): PlayedStorage {
  let kept: string | null = null;
  return {
    getItem: () => kept,
    setItem: (_, value) => {
      if (full) throw new Error("full");
      kept = value;
    },
  };
}

it("knows the matches of this browser over a reload, by faction, and forgets the oldest", () => {
  const storage = shelf();
  const played = new Played(storage);
  played.mark("m1", 3);
  played.mark("m1", 3);
  expect([played.has("m1", 3), played.has("m1", 2), played.has("m2", 3)]).toEqual([true, false, false]);
  expect(new Played(storage).has("m1", 3)).toBe(true);
  for (let i = 2; i <= 21; i++) played.mark(`m${i}`, 1);
  expect([new Played(storage).has("m1", 3), new Played(storage).has("m2", 1)]).toEqual([false, true]);
});

it("goes on without room to write", () => {
  const played = new Played(shelf(true));
  played.mark("m", 1);
  expect(played.has("m", 1)).toBe(true);
});

it("keeps what another tab has written meanwhile", () => {
  const storage = shelf();
  const [a, b] = [new Played(storage), new Played(storage)];
  a.mark("m", 1);
  b.mark("m", 2);
  expect([1, 2].map((f) => new Played(storage).has("m", f))).toEqual([true, true]);
});
