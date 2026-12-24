import { afterEach, expect, it, vi } from "vitest";
import { measure, type Meter, metered, timed } from "./perf";

afterEach(() => {
  measure(null);
  vi.restoreAllMocks();
});

it("without ?perf=1 only runs what is timed: no meter, and the clock is not read", () => {
  const now = vi.spyOn(performance, "now");
  const work = vi.fn(() => 7);
  expect(timed("store", work)).toBe(7);
  expect(work).toHaveBeenCalledTimes(1);
  expect(metered()).toBeNull();
  expect(now).not.toHaveBeenCalled();
  expect(() => timed("draw", () => { throw new Error("as before"); })).toThrow("as before");
});

it("with it the meter runs the work, and gives back what it gave", () => {
  const parts: string[] = [];
  const meter: Meter = {
    time: (part, work) => {
      parts.push(part);
      return work();
    },
    viewed: () => {},
    aside: () => {},
    drawn: () => {},
    painted: () => {},
  };
  measure(meter);
  expect(timed("panel", () => timed("chrome", () => "done"))).toBe("done");
  expect(parts).toEqual(["panel", "chrome"]);
});
