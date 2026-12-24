import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Camera } from "./geometry";
import { Glide, wayOf } from "./glide";

const by = { x: 0, y: 0 };
let now = 0;
let next: (() => void) | null = null;
let full = false;

/** Lets so many frames go by, each that long. */
function frames(n: number, ms = 20) {
  for (let i = 0; i < n; i++) {
    now += ms;
    const step = next;
    next = null;
    step?.();
  }
}

beforeEach(() => {
  [by.x, by.y, now, next, full] = [0, 0, 0, null, false];
  vi.stubGlobal("performance", { now: () => now });
  vi.stubGlobal("requestAnimationFrame", (step: () => void) => ((next = step), 1));
  vi.stubGlobal("innerWidth", 1000);
  vi.stubGlobal("innerHeight", 600);
  vi.stubGlobal("document", { fullscreenElement: null });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: full && query.includes("fullscreen") }));
});
afterEach(() => vi.unstubAllGlobals());

const glide = () => new Glide((dx, dy) => ((by.x += dx), (by.y += dy)));

describe("moving the map by keys", () => {
  it("goes on while the key is down, as fast whatever the frames, and stops with it", () => {
    const g = glide();
    g.press("KeyD", wayOf("d")!);
    const first = by.x;
    expect(first, "a tap moves it too").toBeGreaterThan(0);
    frames(50);
    const [slow] = [by.x - first];
    frames(10, 100);
    expect(by.x - first - slow).toBeCloseTo(slow, 6);
    expect(by.y).toBe(0);
    g.release("KeyD");
    const at = by.x;
    frames(5);
    expect(by.x).toBe(at);
    expect(next).toBeNull();
  });

  it("goes aslant with two, no faster; opposite ones and two for the same way add nothing", () => {
    const run = (...keys: string[]) => {
      [by.x, by.y] = [0, 0];
      const g = glide();
      for (const k of keys) g.press(k, wayOf(k)!);
      [by.x, by.y] = [0, 0];
      frames(10);
      g.stop();
      frames(1);
      return { ...by };
    };
    const one = run("w").y;
    expect(one).toBeLessThan(0);
    const two = run("w", "d");
    expect(two.x).toBeCloseTo(-two.y, 6);
    expect(Math.hypot(two.x, two.y)).toBeCloseTo(-one, 6);
    expect(run("w", "ArrowUp").y).toBeCloseTo(one, 6);
    const three = run("w", "ArrowUp", "d");
    expect(three.x).toBeCloseTo(-three.y, 6);
    expect(run("a", "d")).toEqual({ x: 0, y: 0 });
    expect(run("a", "ArrowRight", "s").x).toBe(0);
  });

  it("does not leap after the page was busy", () => {
    const g = glide();
    g.press("KeyD", wayOf("d")!);
    frames(1, 5000);
    expect(by.x).toBeLessThan(300);
  });

  it("moves with every tap, however many come before the next frame", () => {
    const tap = (g: Glide, k: string) => {
      const from = { ...by };
      g.press(k, wayOf(k)!);
      now += 20;
      g.release(k);
      return { x: by.x - from.x, y: by.y - from.y };
    };
    const g = glide();
    const step = tap(g, "s").y;
    expect(step).toBeGreaterThan(0);
    expect(tap(g, "d"), "another key").toEqual({ x: step, y: 0 });
    expect(tap(g, "d"), "the same key again").toEqual({ x: step, y: 0 });
    const at = { ...by };
    frames(3, 100);
    expect(by, "nothing is down any more").toEqual(at);
    expect(next).toBeNull();
  });

  it("gives that first step to a key that goes down while nothing moves, and to no other", () => {
    const g = glide();
    g.press("KeyD", wayOf("d")!);
    const step = by.x;
    for (let i = 0; i < 9; i++) g.press("KeyD", wayOf("d")!); // held down, it repeats
    g.press("KeyS", wayOf("s")!);
    expect(by).toEqual({ x: step, y: 0 });
    frames(1, 100);
    const aslant = by.x - step;
    expect(by.y).toBeCloseTo(aslant, 6);
    // From one key to the other before the next frame: the step, and then only the time that the other one is down.
    g.stop();
    now += 80;
    [by.x, by.y] = [0, 0];
    g.press("KeyA", wayOf("a")!);
    frames(1, 10);
    expect(by.x).toBeCloseTo(-step * (1 + 10 / 16), 6);
    expect(by.y).toBe(0);
  });

  it("goes on with the keys that are left when one that held it still goes up", () => {
    const way = (g: Glide, up: string) => {
      const from = { ...by };
      g.release(up);
      frames(1);
      const first = Math.max(Math.abs(by.x - from.x), Math.abs(by.y - from.y));
      expect(first, "no first step on top").toBeLessThanOrEqual((900 * 20) / 1000 + 1e-6);
      frames(9);
      return [Math.sign(Math.round(by.x - from.x)), Math.sign(Math.round(by.y - from.y))];
    };
    for (const [held, over, up, x, y] of [["a", "d", "a", 1, 0], ["d", "a", "d", -1, 0], ["w", "s", "w", 0, 1], ["s", "w", "s", 0, -1], ["a", "d", "d", -1, 0]] as const) {
      const g = glide();
      g.press(held, wayOf(held)!);
      frames(3);
      g.press(over, wayOf(over)!);
      const at = { ...by };
      frames(10);
      expect(by, "both down, it stands").toEqual(at);
      expect(way(g, up), `${held}, ${over}, ${up} up`).toEqual([x, y]);
      g.release(up === held ? over : held);
      const end = { ...by };
      frames(3);
      expect(by, "none down").toEqual(end);
      expect(next).toBeNull();
    }
    // Aslant, with another one over it for a moment.
    const g = glide();
    for (const k of ["w", "d"]) g.press(k, wayOf(k)!);
    frames(3);
    g.press("a", wayOf("a")!);
    frames(3);
    expect(way(g, "a")).toEqual([1, -1]);
    // Nothing is left of the keys once the window has lost the focus.
    g.press("a", wayOf("a")!);
    g.press("s", wayOf("s")!);
    frames(3);
    g.stop();
    const at = { ...by };
    g.release("a");
    frames(3);
    expect(by).toEqual(at);
  });

  it("knows only its keys", () => {
    for (const key of ["x", "toString", "Enter", ""]) expect(wayOf(key)).toBeUndefined();
  });
});

describe("moving the map from the edge of the screen", () => {
  it("does so only while the page fills the screen", () => {
    const g = glide();
    g.point(0, 300);
    frames(5);
    expect(by).toEqual({ x: 0, y: 0 });
    full = true;
    g.point(3, 300);
    frames(5);
    expect(by.x, "near it is not at it").toBe(0);
    g.point(2, 300);
    frames(5);
    expect(by.x).toBeLessThan(0);
    full = false;
    const at = by.x;
    frames(5);
    expect(by.x, "the page has given the screen back").toBe(at);
  });

  it("goes the way of each edge, and stops off it", () => {
    full = true;
    const g = glide();
    for (const [x, y, dx, dy] of [[999, 300, 1, 0], [500, 0, 0, -1], [500, 599, 0, 1], [999, 0, 1, -1]]) {
      [by.x, by.y] = [0, 0];
      g.point(x, y);
      frames(5);
      expect([Math.sign(by.x), Math.sign(by.y)]).toEqual([dx, dy]);
      g.unpoint();
      frames(1);
    }
    expect(next).toBeNull();
  });
});

describe("the camera as it glides", () => {
  it("keeps the middle of the view on the map, and brings it back from off it", () => {
    const cam = new Camera();
    cam.scale = 2;
    const map = { x0: 0, y0: 0, x1: 1000, y1: 500 };
    const middle = () => cam.toWorld({ x: 100, y: 50 });
    cam.glide(100, 40, map, 200, 100);
    expect([cam.x, cam.y]).toEqual([50, 20]);
    cam.glide(1e6, 1e6, map, 200, 100);
    expect(middle()).toEqual({ x: 1000, y: 500 });
    cam.glide(-1e6, -1e6, map, 200, 100);
    expect(middle()).toEqual({ x: 0, y: 0 });
    // Dragged off by hand: no further, but back.
    cam.pan(400, 0);
    const { x } = cam;
    cam.glide(-10, 0, map, 200, 100);
    expect(cam.x).toBe(x);
    cam.glide(10, 0, map, 200, 100);
    expect(cam.x).toBe(x + 5);
    cam.pan(-4000, 0);
    const far = cam.x;
    cam.glide(10, 0, map, 200, 100);
    expect(cam.x).toBe(far);
    cam.glide(-10, 0, map, 200, 100);
    expect(cam.x).toBe(far - 5);
  });
});
