// Where the time of the page goes, for `?perf=1` (docs/late-game.md). Without that there is no
// meter, and what is `timed` just runs: a null check for each part of a tick. The meter itself is in
// counter.ts and ui/perf.ts, which are only fetched when they are asked for.

/** What the page does with a tick, in turn. */
export const PARTS = ["decode", "store", "notices", "panel", "chrome", "armies", "works", "draw", "paint"] as const;

/**
 * - decode: reads the view and the plan of the staff from their bytes
 * - store: applies them
 * - notices: looks for what the player is to be told
 * - panel, chrome, armies, works: bring the DOM up to date
 * - draw: gives the canvas its orders
 * - paint: from there until the page is free again. The browser lays out the DOM and carries out the orders for the canvas:
 *   without a GPU all of it, with one what does not go to the GPU
 */
export type Part = (typeof PARTS)[number];

export interface Meter {
  /** Runs it and counts the time for the part. What it does of another part counts for that one alone. */
  time<T>(part: Part, work: () => T): T;
  /** A view is in the store and the panels: when it came in to the thread of the staff, how long the staff took, and when it was posted to the page. */
  viewed(tick: number, at: number, answered: number, posted: number): void;
  /** What was timed since the last view was for something else: it is no part of the next. `breaks`: the views may have stood still. */
  aside(breaks: boolean): void;
  /** The orders for a drawing of this tick's view are given. */
  drawn(tick: number): void;
  /** The page is free again after it, this long after the drawing began. */
  painted(ms: number): void;
}

let meter: Meter | null = null;

export const measure = (by: Meter | null) => {
  meter = by;
};

export const metered = (): Meter | null => meter;

export const timed = <T>(part: Part, work: () => T): T => (meter ? meter.time(part, work) : work());
