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
