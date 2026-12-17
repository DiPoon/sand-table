import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PlanMemory, type PlanStorage } from "./memory";

class Shelf implements PlanStorage {
  m = new Map<string, string>();
  writes = 0;
  room = Infinity;
  get length() {
    return this.m.size;
  }
  key(i: number) {
    return [...this.m.keys()][i] ?? null;
  }
  getItem(k: string) {
    return this.m.get(k) ?? null;
  }
  setItem(k: string, v: string) {
    const others = [...this.m].reduce((n, [key, value]) => n + (key === k ? 0 : value.length), 0);
    if (others + v.length > this.room) throw new Error("full");
    this.writes++;
    this.m.set(k, v);
  }
  removeItem(k: string) {
    this.m.delete(k);
  }
}

describe("the memory of plans", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("gives back every byte, however many, to the same match and faction only", () => {
    const shelf = new Shelf();
    const bytes = Uint8Array.from({ length: 100_000 }, (_, i) => i * 31);
    const memory = new PlanMemory(shelf);
    expect(memory.open("a", 1)).toBeUndefined();
    memory.save(bytes);
    memory.flush();
    const kept = (match: string, faction: number) => new PlanMemory(shelf).open(match, faction);
    expect(kept("a", 1)).toEqual(bytes);
    expect(kept("a", 2)).toBeUndefined();
    expect(kept("b", 1)).toBeUndefined();
    shelf.m.set("sandtable.plan.a.1", "12:%%%");
    expect(kept("a", 1)).toBeUndefined();
  });

  it("writes once a second at most, and the last of it when told to", () => {
    const shelf = new Shelf();
    const memory = new PlanMemory(shelf);
    memory.open("a", 1);
    for (let i = 0; i < 25; i++) {
      memory.save(new Uint8Array([i]));
      vi.advanceTimersByTime(100);
    }
    expect(shelf.writes).toBe(2);
    memory.flush();
    expect(shelf.writes).toBe(3);
    memory.flush();
    expect(shelf.writes).toBe(3);
    expect(new PlanMemory(shelf).open("a", 1)).toEqual(new Uint8Array([24]));
  });

  it("writes what belongs to the old match before it turns to the new one", () => {
    const shelf = new Shelf();
    const memory = new PlanMemory(shelf);
    memory.open("a", 1);
    memory.save(new Uint8Array([7]));
    expect(memory.open("b", 1)).toBeUndefined();
    memory.save(new Uint8Array([8]));
    memory.flush();
    expect(["a", "b"].map((k) => new PlanMemory(shelf).open(k, 1)?.[0])).toEqual([7, 8]);
    expect(memory.open("b", 1), "the staff already has it").toBeUndefined();
  });

  it("drops the oldest plans, and more of them when there is no room", () => {
    const shelf = new Shelf();
    shelf.m.set("sandtable.session", "not a plan");
    for (let i = 0; i < 12; i++) {
      const memory = new PlanMemory(shelf);
      memory.open(`m${i}`, 1);
      memory.save(new Uint8Array(30));
      memory.flush();
      vi.advanceTimersByTime(5);
    }
    const plans = () => [...shelf.m.keys()].filter((k) => k.startsWith("sandtable.plan."));
    expect(plans()).toEqual([4, 5, 6, 7, 8, 9, 10, 11].map((i) => `sandtable.plan.m${i}.1`));
    shelf.room = 100;
    const memory = new PlanMemory(shelf);
    memory.open("m11", 1);
    memory.save(new Uint8Array(40));
    memory.flush();
    expect(plans()).toEqual(["sandtable.plan.m11.1"]);
    expect(shelf.m.has("sandtable.session")).toBe(true);
  });
});
