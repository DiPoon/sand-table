import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Counter } from "./counter";

let now = 0;
const pass = (ms: number) => void (now += ms);

beforeEach(() => {
  now = 1000;
  vi.spyOn(performance, "now").mockImplementation(() => now);
});
afterEach(() => void vi.restoreAllMocks());

it("counts what a part does of another for that one alone", () => {
  const c = new Counter();
  c.time("store", () => {
    pass(2);
    c.time("panel", () => pass(5));
    pass(1);
  });
  c.viewed(1, 0, 0, 0);
  const t = c.take();
  expect(t.parts).toMatchObject({ store: 3, panel: 5 });
  expect(t.ticks).toEqual([8]);
});

it("does not count as painting what the page did before it was free again", () => {
  const c = new Counter();
  c.time("draw", () => pass(10));
  c.drawn(1);
  pass(4);
  c.time("store", () => {
    pass(1);
    c.time("panel", () => pass(6));
  });
  pass(3);
  c.painted(24);
  const t = c.take();
  expect(t.parts).toMatchObject({ draw: 10, paint: 7, store: 1, panel: 6 });
  expect(t.draws).toEqual([17]);
  expect(Object.values(t.parts).reduce((a, b) => a + b)).toBe(t.ms); // nothing twice, nothing left out
});

it("nor what is left of the part that asked for the drawing", () => {
  const c = new Counter();
  c.time("panel", () => {
    pass(2);
    c.time("draw", () => pass(10));
    c.drawn(1);
    pass(5);
  });
  pass(3);
  c.painted(18);
  const t = c.take();
  expect(t.parts).toMatchObject({ panel: 7, draw: 10, paint: 3 });
  expect(t.draws).toEqual([13]);
});

it("knows the view that was drawn from the one that has come since", () => {
  const c = new Counter();
  const draw = (tick: number, over?: number) => {
    c.drawn(tick);
    if (over) c.drawn(over);
    c.painted(0);
  };
  draw(9);
  draw(10); // 11 comes in before the page is free
  draw(12);
  expect(c.take().undrawn).toBe(1);
  draw(12);
  draw(13, 14); // drawn over before it was on the screen
  expect(c.take().undrawn).toBe(1);
});

it("leaves a pause out of the time between views, and what is no view out of the next one's time", () => {
  const c = new Counter();
  c.viewed(1, 1000, 0, 0);
  c.viewed(2, 1050, 0, 0);
  c.time("chrome", () => pass(40));
  c.aside(true);
  c.time("store", () => pass(2));
  c.viewed(3, 31_000, 0, 0);
  c.aside(false);
  c.viewed(4, 31_050, 0, 0);
  const t = c.take();
  expect(t.gaps).toEqual([50, 50]);
  expect(t.ticks).toEqual([0, 0, 2, 0]);
});
