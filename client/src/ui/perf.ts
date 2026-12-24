// What `?perf=1` shows: numbers in a corner of the map, to read while playing. The same are there for
// the measurements of perf/late.perf.ts, as `window.sandtablePerf`.

import { Counter, heap, nothing, type Seen } from "../counter";
import { PARTS } from "../perf";
import { S } from "../strings";
import { el } from "./dom";

/** The numbers are about this long, and are written anew this often. */
const WINDOW_MS = 5000;
const EVERY_MS = 1000;

const mean = (times: readonly number[]) => (times.length ? times.reduce((n, t) => n + t, 0) / times.length : 0);

export class Perf extends Counter {
  private readonly box: HTMLElement;
  /** The numbers of the box, for as long as the window. They are apart from what is taken. */
  private recent: { at: number; seen: Seen }[] = [{ at: performance.now(), seen: nothing() }];

  constructor(parent: HTMLElement) {
    super();
    this.box = el("pre", "perf", parent);
    this.box.setAttribute("aria-hidden", "true");
    setInterval(() => this.write(), EVERY_MS);
    if (PerformanceObserver.supportedEntryTypes?.includes("longtask")) {
      new PerformanceObserver((list) => {
        for (const { duration } of list.getEntries()) this.note((s) => s.long.push(duration));
      }).observe({ entryTypes: ["longtask"] });
    }
  }

  protected override note(add: (seen: Seen) => void) {
    super.note(add);
    add(this.recent[this.recent.length - 1].seen);
  }

  private write() {
    const now = performance.now();
    const all = nothing();
    const { at } = this.recent[0];
    for (const { seen } of this.recent) {
      for (const key of ["gaps", "staff", "waited", "shown", "ticks", "draws", "long"] as const) all[key].push(...seen[key]);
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
      long: all.long.length,
      busy: PARTS.reduce((n, p) => n + all.parts[p], 0) / Math.max(1, now - at),
      heap: heap() / 2 ** 20,
      seconds: Math.round((now - at) / 1000),
    });
  }
}
