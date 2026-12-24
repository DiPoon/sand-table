// The counting behind `?perf=1` (docs/late-game.md), without anything to show it: ui/perf.ts puts it on
// the screen, and perf/late.perf.ts reads it for the measurements.

import { clock } from "./net";
import { type Meter, type Part, PARTS } from "./perf";

/** What was seen in some stretch of time. Times in ms. */
export interface Seen {
  /** Between one view and the next, as they came in. A pause is left out. */
  gaps: number[];
  /** How long the staff took over each. */
  staff: number[];
  /** From when the line posted each view until the page got to it, and until it was in the store and the panels. */
  waited: number[];
  shown: number[];
  /** The time of the page for each view, without the drawing. */
  ticks: number[];
  /** By part, everything that was done in this time. */
  parts: Record<Part, number>;
  /** Each drawing, painting included. */
  draws: number[];
  /** Views that never got to the screen, as the next was there first. */
  undrawn: number;
  /** What the browser calls long tasks: from 50 ms on. A click that comes during one waits for it. */
  long: number[];
}

export interface Taken extends Seen {
  /** How long it was. */
  ms: number;
  /** Of the page's JavaScript, in bytes. 0 where the browser does not tell. */
  heap: number;
}

export const nothing = (): Seen => ({
  gaps: [], staff: [], waited: [], shown: [], ticks: [],
  parts: Object.fromEntries(PARTS.map((p) => [p, 0])) as Record<Part, number>, draws: [], undrawn: 0, long: [],
});

export class Counter implements Meter {
  private taken = nothing();
  private since = performance.now();
  /** What the parts that run now have spent in others. */
  private readonly stack: number[] = [];
  /** Of the view being applied. */
  private tick = 0;
  private lastAt = 0;
  private lastDrawn = -1;
  /** The drawing that is not painted yet: the view in it, when its orders were given, and what was counted for other parts since. */
  private painting: { tick: number; begun: number; others: number } | null = null;

  protected note(add: (seen: Seen) => void) {
    add(this.taken);
  }

  time<T>(part: Part, work: () => T): T {
    const start = performance.now();
    this.stack.push(0);
    try {
      return work();
    } finally {
      const end = performance.now();
      const all = end - start;
      const own = all - this.stack.pop()!;
      if (this.stack.length) this.stack[this.stack.length - 1] += all;
      // The outermost one holds the others. It can have begun before the drawing that it asked for.
      else if (this.painting) this.painting.others += end - Math.max(start, this.painting.begun);
      this.note((s) => (s.parts[part] += own));
      if (part !== "draw") this.tick += own;
    }
  }

  viewed(tick: number, at: number, answered: number, posted: number) {
    const now = clock();
    const spent = this.tick;
    this.tick = 0;
    const gap = this.lastAt ? at - this.lastAt : 0;
    this.lastAt = at;
    this.note((s) => {
      if (gap) s.gaps.push(gap);
      s.staff.push(answered);
      s.waited.push(Math.max(0, now - posted - spent));
      s.shown.push(now - at);
      s.ticks.push(spent);
    });
    if (tick < this.lastDrawn) this.lastDrawn = -1; // another match
  }

  aside(breaks: boolean) {
    this.tick = 0;
    if (breaks) this.lastAt = 0;
  }

  drawn(tick: number) {
    if (this.painting) this.painting.tick = tick; // drawn over before it was on the screen
    else this.painting = { tick, begun: performance.now(), others: 0 };
  }

  painted(ms: number) {
    const { painting } = this;
    this.painting = null;
    if (!painting) return; // the meter came in between
    const { tick, begun, others } = painting;
    const paint = Math.max(0, performance.now() - begun - others);
    const passed = this.lastDrawn < 0 ? 0 : Math.max(0, tick - this.lastDrawn - 1);
    this.lastDrawn = tick;
    this.note((s) => {
      s.parts.paint += paint;
      s.draws.push(Math.max(0, ms - others));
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
}

/** Only Chromium says. */
export const heap = () => (performance as { memory?: { usedJSHeapSize: number } }).memory?.usedJSHeapSize ?? 0;
