// The meter behind `?perf=1`: numbers in a corner of the map, to read while playing, and the same
// for the measurements of perf/late.perf.ts as `window.sandtablePerf`.

import { clock } from "../net";
import { type Meter, type Part, PARTS } from "../perf";
import { S } from "../strings";
import { el } from "./dom";

/** The numbers are about this long, and are written anew this often. */
const WINDOW_MS = 5000;
const EVERY_MS = 1000;
/** The browser calls a task long from here on: a click that comes during one waits for it. */
const LONG_MS = 50;

/** What was seen since {@link Perf.take} was last called. Times in ms. */
export interface Taken {
  /** How long it was. */
  ms: number;
  /** Views that came in, and between them. */
  gaps: number[];
  /** How long the staff took over each. */
  staff: number[];
  /** Views that came in while the staff was still at the one before. */
  queued: number;
  /** From when the line posted each view until the page got to it, and until it was in the store and the panels. */
  waited: number[];
  shown: number[];
  /** The time of the page for each view, without the drawing. */
  ticks: number[];
  /** By part, everything that was done in this time. */
  parts: Record<Part, number>;
  /** Each drawing, painting included. */
  draws: number[];
  /** Views that were never drawn, as the next was there first. */
  undrawn: number;
  /** Tasks of the page longer than 50 ms. */
  long: number[];
  /** Of the page's JavaScript, in bytes. 0 where the browser does not tell. */
  heap: number;
}

const zero = () => Object.fromEntries(PARTS.map((p) => [p, 0])) as Record<Part, number>;

const nothing = () => ({
  gaps: [] as number[], staff: [] as number[], queued: 0, waited: [] as number[], shown: [] as number[], ticks: [] as number[],
  parts: zero(), draws: [] as number[], undrawn: 0, long: [] as number[],
});

/** The value that a share of them does not exceed; 0 of none. */
export const rank = (times: readonly number[], share: number): number =>
  [...times].sort((a, b) => a - b)[Math.max(0, Math.ceil(times.length * share) - 1)] ?? 0;

const mean = (times: readonly number[]) => (times.length ? times.reduce((n, t) => n + t, 0) / times.length : 0);

export class Perf implements Meter {
  private readonly box: HTMLElement;
  private readonly timer: ReturnType<typeof setInterval>;
  private readonly watch: PerformanceObserver | null = null;
  private taken = nothing();
  private since = performance.now();
  /** The numbers of the box, for as long as the window. They are apart from what is taken. */
  private recent: { at: number; seen: ReturnType<typeof nothing> }[] = [];
  /** What the parts that run now have spent in others. */
  private readonly stack: number[] = [];
  /** Of the view being applied. */
  private tick = 0;
  private lastAt = 0;
  private lastDone = 0;
  private lastDrawn = -1;

  constructor(parent: HTMLElement) {
    this.box = el("pre", "perf", parent);
    this.box.setAttribute("aria-hidden", "true");
    this.recent.push({ at: performance.now(), seen: nothing() });
    this.timer = setInterval(() => this.write(), EVERY_MS);
    if (PerformanceObserver.supportedEntryTypes?.includes("longtask")) {
      this.watch = new PerformanceObserver((list) => {
        for (const { duration } of list.getEntries()) this.note((s) => s.long.push(duration));
      });
      this.watch.observe({ entryTypes: ["longtask"] });
    }
  }

  close() {
    clearInterval(this.timer);
    this.watch?.disconnect();
    this.box.remove();
  }

  private note(add: (seen: ReturnType<typeof nothing>) => void) {
    add(this.taken);
    add(this.recent[this.recent.length - 1].seen);
  }

  time<T>(part: Part, work: () => T): T {
    const start = performance.now();
    this.stack.push(0);
    try {
      return work();
    } finally {
      const all = performance.now() - start;
      const others = this.stack.pop()!;
      if (this.stack.length) this.stack[this.stack.length - 1] += all;
      this.add(part, all - others);
      if (part !== "draw") this.tick += all - others;
    }
  }

  add(part: Part, ms: number) {
    this.note((s) => (s.parts[part] += ms));
  }

  viewed(tick: number, at: number, answered: number, posted: number) {
    const now = clock();
    const spent = this.tick;
    this.tick = 0;
    const gap = this.lastAt ? at - this.lastAt : 0;
    // The thread of the staff reads the next message as soon as it is done with one.
    const queued = this.lastDone > 0 && at - this.lastDone < 0.5;
    this.lastAt = at;
    this.lastDone = at + answered;
    this.note((s) => {
      if (gap) s.gaps.push(gap);
      s.staff.push(answered);
      if (queued) s.queued++;
      s.waited.push(Math.max(0, now - posted - spent));
      s.shown.push(now - at);
      s.ticks.push(spent);
    });
    if (tick < this.lastDrawn) this.lastDrawn = -1; // another match
  }

  drew(tick: number, ms: number) {
    const passed = this.lastDrawn < 0 ? 0 : Math.max(0, tick - this.lastDrawn - 1);
    this.lastDrawn = tick;
    this.note((s) => {
      s.draws.push(ms);
      s.undrawn += passed;
    });
  }

  /** Everything since the last call. */
  take(): Taken {
    const now = performance.now();
    const { taken, since } = this;
    this.taken = nothing();
    this.since = now;
    this.lastDrawn = -1;
    return { ms: now - since, ...taken, heap: heap() };
  }

  private write() {
    const now = performance.now();
    const all = nothing();
    const { at } = this.recent[0];
    for (const { seen } of this.recent) {
      for (const key of ["gaps", "staff", "waited", "shown", "ticks", "draws", "long"] as const) all[key].push(...seen[key]);
      all.queued += seen.queued;
      all.undrawn += seen.undrawn;
      for (const p of PARTS) all.parts[p] += seen.parts[p];
    }
    this.recent.push({ at: now, seen: nothing() });
    this.recent = this.recent.filter((r) => now - r.at < WINDOW_MS);
    const views = Math.max(1, all.ticks.length);
    const both = (times: readonly number[]) => ({ mean: mean(times), most: Math.max(0, ...times) });
    this.box.textContent = S.perf({
      gap: both(all.gaps),
      staff: both(all.staff),
      tick: both(all.ticks),
      parts: PARTS.filter((p) => p !== "draw" && p !== "paint").map((p) => [p, all.parts[p] / views]),
      draw: both(all.draws),
      painting: all.draws.length ? all.parts.paint / all.draws.length : 0,
      perSecond: (all.draws.length * 1000) / Math.max(1, now - at),
      behind: both(all.waited),
      undrawn: all.undrawn,
      long: all.long.filter((ms) => ms >= LONG_MS).length,
      busy: PARTS.reduce((n, p) => n + all.parts[p], 0) / Math.max(1, now - at),
      heap: heap() / 2 ** 20,
      seconds: Math.round((now - at) / 1000),
    });
  }
}

/** Only Chromium says. */
const heap = () => (performance as { memory?: { usedJSHeapSize: number } }).memory?.usedJSHeapSize ?? 0;
