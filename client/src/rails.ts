// The player's railways on the economy map: how each was used in the last day, and which way. Some
// of the hundreds that carry products change with every tick, all over the map. On the ground
// (ground.ts) each change would paint the strip under it, and the more ticks a slow page has let
// pass, the wider the strips. So they are on a sheet of their own, which for changes of use is painted
// whole, and only once a second: what it costs does not grow with what changed or how late the page is.
// Without a GPU that is some 15 to 30 ms late in a match on Europe, which every frame would cost if they
// were drawn straight to the screen. A railway that is new, wider, cut, won or lost shows at once, and
// late in a match there is one in most ticks: only the strip it runs through is painted then, the others
// there as they were used when the sheet was painted whole, or one would have two colours along its way.
// The railways of others and the other maps change seldom, and are on the ground.

import { type Camera, networkWeights, type Point, type Rect } from "./geometry";
import { Blocks, Sheet } from "./ground";
import { RAIL_COLORS } from "./palette";
import type { Rail, Store } from "./store";

/** Smallest cell with arrows on its ways. */
export const ARROW_CELL = 30;

type State = "idle" | "open" | "full" | "cut";

/** How a railway looks on the economy map. Undefined where the ground has it: the player holds neither end. */
export function railShown(store: Store, rail: Rail): { state: State; way: -1 | 0 | 1 } | undefined {
  const state = store.railState(rail);
  if (state === undefined) return undefined;
  return state === "cut" ? { state, way: 0 } : (rail.day ?? { state: "idle", way: 0 });
}

const STATES: readonly State[] = ["idle", "open", "full", "cut"];

/** While the match runs, how long a change of use may wait to be shown, in milliseconds. A railway that is cut, widened, won or lost shows at once. */
const USE_MS = 1000;

/** The furthest a railway or its arrow reaches beyond the line between its ends, in pixels. */
const REACHES = 10;

/** A railway as it is on the sheet. */
interface Shown {
  rail: Rail;
  state: State;
  way: number;
}

/** One colour and width: a thousand railways take a few strokes. */
interface Line {
  path: Path2D;
  state: State;
  level: number;
}

export class Rails {
  private readonly sheet = new Sheet(false);
  private readonly dirty = new Blocks(this.sheet);
  /** What is on the sheet, by the ends of the railway. */
  private known = new Map<number, Shown>();
  /** When all of it was painted. */
  private paintedAt = 0;
  private stale = true;
  /** How often the sheet was painted, all of it and in part, for tests and measurements. */
  paintings = { whole: 0, part: 0 };

  get canvas(): HTMLCanvasElement {
    return this.sheet.canvas;
  }

  /** Paints everything anew in the next frame. */
  forget() {
    this.stale = true;
  }

  /** Copies them to the screen, painted again where that is due. `hurry`: the ground is stretched for the moment, and so are they. */
  draw(to: CanvasRenderingContext2D, store: Store, cam: Camera, width: number, height: number, dpr: number, geo: { sites: readonly Point[]; typical: number; bounds: Rect }, hurry: boolean) {
    const { sheet, dirty } = this;
    const now = performance.now();
    const shown = new Map<number, Shown>();
    const strip = ({ a, b }: Rail) => {
      const [p, q] = [geo.sites[a], geo.sites[b]];
      dirty.markMap(Math.min(p.x, q.x), Math.min(p.y, q.y), Math.max(p.x, q.x), Math.max(p.y, q.y), REACHES);
    };
    let used = false;
    let changed = false;
    for (const rail of store.rails) {
      const look = rail.level > 0 ? railShown(store, rail) : undefined; // the first level is drawn with the works
      if (!look) continue;
      const key = rail.a * geo.sites.length + rail.b;
      const old = this.known.get(key);
      shown.set(key, { rail, ...look });
      if (!old || old.rail.level !== rail.level || (old.state === "cut") !== (look.state === "cut")) {
        strip(rail);
        changed = true;
      } else if (old.state !== look.state || old.way !== look.way) used = true;
    }
    for (const [key, { rail }] of this.known) {
      if (shown.has(key)) continue;
      strip(rail);
      changed = true;
    }
    const running = store.status ? !store.status.paused : false;
    const due = used && (!running || now - this.paintedAt >= USE_MS);
    const lies = sheet.holds(cam, width, height, dpr) || (hurry && dpr === sheet.dpr && sheet.covers(cam, width, height, geo.bounds));
    if (this.stale || due || !lies) {
      sheet.place(cam, width, height, dpr);
      dirty.all();
      this.known = shown;
      this.paint(geo);
      Object.assign(this, { paintedAt: now, stale: false });
      this.paintings.whole++;
    } else if (changed) {
      // What is on the sheet otherwise stays as it is there until its use is due.
      for (const [key, one] of shown) {
        const old = this.known.get(key);
        if (old && old.rail.level === one.rail.level && (old.state === "cut") === (one.state === "cut")) shown.set(key, old);
      }
      this.known = shown;
      this.paint(geo);
      this.paintings.part++;
    }
    sheet.show(to, cam);
  }

  /** Paints the marked blocks. */
  private paint({ sites, typical }: { sites: readonly Point[]; typical: number }) {
    const { dirty, sheet: { ctx: c, cam, dpr, width, height } } = this;
    c.save();
    dirty.clip();
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.clearRect(0, 0, width, height);
    const cell = typical * cam.scale;
    const { zoom } = networkWeights(cell);
    const lines = new Map<string, Line>();
    const arrows: { at: Point; angle: number; color: string }[] = [];
    for (const { rail: { a, b, level }, state, way } of this.known.values()) {
      const [from, to] = [sites[a], sites[b]];
      if (!dirty.touched(Math.min(from.x, to.x), Math.min(from.y, to.y), Math.max(from.x, to.x), Math.max(from.y, to.y), REACHES)) continue;
      const [p, q] = [cam.toScreen(from), cam.toScreen(to)];
      const key = `${STATES.indexOf(state)} ${level}`;
      let line = lines.get(key);
      if (!line) lines.set(key, (line = { path: new Path2D(), state, level }));
      line.path.moveTo(p.x, p.y);
      line.path.lineTo(q.x, q.y);
      if (way) arrows.push({ at: { x: (p.x + q.x) / 2, y: (p.y + q.y) / 2 }, angle: Math.atan2(q.y - p.y, q.x - p.x) + (way < 0 ? Math.PI : 0), color: RAIL_COLORS[state] });
    }
    c.lineCap = "round";
    // What needs the player is on top where lines meet.
    for (const key of [...lines.keys()].sort()) {
      const { path, state, level } = lines.get(key)!;
      const thick = (1.2 + Math.min(level, 5)) * Math.max(0.6, zoom);
      c.strokeStyle = "rgba(255, 255, 255, 0.75)";
      c.lineWidth = thick + 2;
      c.stroke(path);
      if (state === "cut") c.setLineDash([2, 6]);
      c.strokeStyle = RAIL_COLORS[state];
      c.lineWidth = thick;
      c.stroke(path);
      c.setLineDash([]);
    }
    // Which way the products go, once there is room.
    for (const { at, angle, color } of cell < ARROW_CELL ? [] : arrows) {
      c.save();
      c.translate(at.x, at.y);
      c.rotate(angle);
      c.beginPath();
      c.moveTo(6, 0);
      c.lineTo(-4, 5);
      c.lineTo(-4, -5);
      c.closePath();
      c.fillStyle = color;
      c.fill();
      c.lineWidth = 1;
      c.strokeStyle = "#ffffff";
      c.stroke();
      c.restore();
    }
    c.restore();
    dirty.clear();
  }
}
