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

const key = (match: string, faction = 1) => PlanMemory.key(match, faction);
/** What is kept of a match, read as the page reads it for the staff. */
const kept = (shelf: Shelf, k: string) => new PlanMemory(shelf).kept().find(([at]) => at === k)?.[1];

describe("the memory of plans", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("gives back every byte, however many, of each match and faction, and nothing of what cannot be read", () => {
    const shelf = new Shelf();
    const bytes = Uint8Array.from({ length: 100_000 }, (_, i) => i * 31);
    const memory = new PlanMemory(shelf);
    memory.save(key("a"), bytes);
    memory.flush();
    expect(kept(shelf, key("a"))).toEqual(bytes);
    expect(kept(shelf, key("a", 2))).toBeUndefined();
    shelf.m.set(key("b"), "12:%%%");
    shelf.m.set("sandtable.session", "not a plan");
    shelf.m.set(key("c"), "");
    // Empty, and not left out: the staff refuses it, and the player is told (staff.test.ts).
    expect(new PlanMemory(shelf).kept().map(([k, bytes]) => [k, bytes.length])).toEqual([[key("a"), 100_000], [key("b"), 0], [key("c"), 0]]);
  });

  it("writes once a second at most, and the last of it when told to", () => {
    const shelf = new Shelf();
    const memory = new PlanMemory(shelf);
    for (let i = 0; i < 25; i++) {
      memory.save(key("a"), new Uint8Array([i]));
      vi.advanceTimersByTime(100);
    }
    expect(shelf.writes).toBe(2);
    memory.flush();
    expect(shelf.writes).toBe(3);
    memory.flush();
    expect(shelf.writes).toBe(3);
    expect(kept(shelf, key("a"))).toEqual(new Uint8Array([24]));
  });

  it("keeps the pace when the timers of a hidden page come late", () => {
    const shelf = new Shelf();
    const memory = new PlanMemory(shelf);
    // The clock goes on but no timer fires, as in a page hidden for minutes: a plan comes each tick.
    const now = Date.now();
    for (let i = 0; i < 100; i++) {
      vi.setSystemTime(now + i * 50);
      memory.save(key("a"), new Uint8Array([i]));
    }
    expect(shelf.writes).toBe(4); // a second after the first plan of each round: 1, 2.05, 3.1, 4.15 s
    expect(kept(shelf, key("a"))).toEqual(new Uint8Array([83]));
  });

  it("writes what belongs to the old match before it turns to the new one, and forgets one match only", () => {
    const shelf = new Shelf();
    const memory = new PlanMemory(shelf);
    memory.save(key("a"), new Uint8Array([7]));
    memory.save(key("b"), new Uint8Array([8]));
    memory.flush();
    expect(["a", "b"].map((k) => kept(shelf, key(k))?.[0])).toEqual([7, 8]);
    memory.save(key("b"), new Uint8Array([9]));
    memory.forget(key("b"));
    memory.flush();
    expect(["a", "b"].map((k) => kept(shelf, key(k))?.[0])).toEqual([7, undefined]);
  });

  it("drops the oldest plans, and more of them when there is no room", () => {
    const shelf = new Shelf();
    shelf.m.set("sandtable.session", "not a plan");
    for (let i = 0; i < 12; i++) {
      const memory = new PlanMemory(shelf);
      memory.save(key(`m${i}`), new Uint8Array(30));
      memory.flush();
      vi.advanceTimersByTime(5);
    }
    const plans = () => [...shelf.m.keys()].filter((k) => k.startsWith("sandtable.plan."));
    expect(plans()).toEqual([4, 5, 6, 7, 8, 9, 10, 11].map((i) => key(`m${i}`)));
    shelf.room = 100;
    const memory = new PlanMemory(shelf);
    memory.save(key("m11"), new Uint8Array(40));
    memory.flush();
    expect(plans()).toEqual([key("m11")]);
    expect(shelf.m.has("sandtable.session")).toBe(true);
  });

  it("writes when the page goes, is hidden or frozen, and no more once stopped", () => {
    const shelf = new Shelf();
    const memory = new PlanMemory(shelf);
    const win = new EventTarget();
    const doc = Object.assign(new EventTarget(), { hidden: false });
    const stop = memory.writeOnLeaving(win, doc);
    const after = (event: string, target: EventTarget) => {
      memory.save(key("a"), new Uint8Array([shelf.writes]));
      target.dispatchEvent(new Event(event));
      return shelf.writes;
    };
    expect(after("visibilitychange", doc), "shown again: not yet").toBe(0);
    doc.hidden = true;
    expect(after("visibilitychange", doc)).toBe(1);
    expect(after("freeze", doc)).toBe(2);
    expect(after("pagehide", win)).toBe(3);
    stop();
    expect(after("pagehide", win)).toBe(3);
  });
});
