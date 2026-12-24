// The map moves while an arrow key or one of W, A, S and D is down, and while the pointer rests at
// the edge of a screen that the page fills. As fast at any zoom, as it looks on the screen.

import type { Point } from "./geometry";

/** How fast the map moves, in pixels of the screen a second. */
const SPEED = 900;
/** How close to the edge of the screen the pointer has to be, in pixels: it is pushed against it, not aimed at it. */
const EDGE = 3;
/** What a key moves the map at once, in ms: one that is up again before the next frame does something too. */
const FIRST_MS = 16;
/** A page that was busy for longer does not make up for all of it in one jump. */
const LONGEST_MS = 250;

const WAYS: Record<string, Point> = {
  w: { x: 0, y: -1 }, a: { x: -1, y: 0 }, s: { x: 0, y: 1 }, d: { x: 1, y: 0 },
  ArrowUp: { x: 0, y: -1 }, ArrowLeft: { x: -1, y: 0 }, ArrowDown: { x: 0, y: 1 }, ArrowRight: { x: 1, y: 0 },
};

/** Where a key takes the view, by its letter or its name, or undefined for the other keys. */
export const wayOf = (key: string): Point | undefined => (Object.hasOwn(WAYS, key) ? WAYS[key] : undefined);

/** Whether the page has the whole screen: by itself, or as the browser was told to (F11). */
export const fillsScreen = () => document.fullscreenElement !== null || matchMedia("(display-mode: fullscreen)").matches;

const NONE: Point = { x: 0, y: 0 };

export class Glide {
  /** The keys that are down. By their place on the keyboard: with Shift or an input method the letter can be another one when they go up. */
  private readonly keys = new Map<string, Point>();
  private edge = NONE;
  private frame = 0;
  private last = 0;

  /** `move` takes the view so many pixels right and down. */
  constructor(private readonly move: (dx: number, dy: number) => void) {}

  press(code: string, way: Point) {
    if (this.keys.has(code)) return; // it repeats
    const still = !this.way();
    this.keys.set(code, way);
    this.start(FIRST_MS, still);
  }

  release(code: string) {
    this.keys.delete(code);
    this.start(0); // the one that is up may have held the others still
  }

  /** The pointer is at this point of the window. */
  point(x: number, y: number) {
    const side = (at: number, size: number) => (at < EDGE ? -1 : at >= size - EDGE ? 1 : 0);
    const edge = { x: side(x, innerWidth), y: side(y, innerHeight) };
    this.edge = (edge.x || edge.y) && fillsScreen() ? edge : NONE;
    this.start(0);
  }

  /** The pointer is not there to move the map: gone, or busy with something else. */
  unpoint() {
    this.edge = NONE;
  }

  /** Lets go of everything: what goes up from here on is not seen. */
  stop() {
    this.keys.clear();
    this.edge = NONE;
  }

  /** `still`: nothing moved it until now. The frame that is on its way may then be left from a key that is up again. */
  private start(ms: number, still = false) {
    if ((this.frame && !still) || !this.way()) return;
    this.last = performance.now();
    if (ms) this.go(ms);
    this.frame ||= requestAnimationFrame(this.step);
  }

  private readonly step = () => {
    this.frame = 0;
    if (this.edge !== NONE && !fillsScreen()) this.edge = NONE;
    if (!this.way()) return;
    const now = performance.now();
    this.go(Math.min(LONGEST_MS, now - this.last));
    this.last = now;
    this.frame = requestAnimationFrame(this.step);
  };

  /** Where all that is held takes the view, of length 1, or null for nowhere. */
  private way(): Point | null {
    const all = [...this.keys.values(), this.edge];
    const sum = (of: (p: Point) => number) => Math.sign(Math.max(0, ...all.map(of)) + Math.min(0, ...all.map(of)));
    const [x, y] = [sum((p) => p.x), sum((p) => p.y)];
    const length = Math.hypot(x, y);
    return length ? { x: x / length, y: y / length } : null;
  }

  private go(ms: number) {
    const { x, y } = this.way()!;
    this.move((x * SPEED * ms) / 1000, (y * SPEED * ms) / 1000);
  }
}
