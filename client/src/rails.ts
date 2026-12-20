// The player's railways on the economy map: how each was used in the last day, and which way. Some
// of the hundreds that carry products change with every tick, all over the map. On the ground
// (ground.ts) each change would paint the strip under it, and the more ticks a slow page has let
// pass, the wider the strips. So they are on a sheet of their own, which is painted whole, and for
// changes of use only once a second: what it costs does not grow with what changed or how late the
// page is. Without a GPU that is some 15 ms late in a match on Europe, which every frame would cost
// if they were drawn straight to the screen. The railways of others and the other maps change
// seldom, and are on the ground.

import { type Camera, networkWeights, type Point, type Rect } from "./geometry";
import { Sheet } from "./ground";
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

/** One colour and width: a thousand railways take a few strokes. */
interface Line {
  path: Path2D;
  state: State;
  level: number;
}

export class Rails {
  private readonly sheet = new Sheet(false);
  /** What there is to see, and how it was used, when the sheet was painted: numbers for each railway. */
  private known: number[] = [];
  private uses: number[] = [];
  private paintedAt = 0;
  private stale = true;
  /** How often the sheet was painted, for tests and measurements. */
  paintings = 0;

  get canvas(): HTMLCanvasElement {
    return this.sheet.canvas;
  }

  /** Paints everything anew in the next frame. */
  forget() {
    this.stale = true;
  }

  /** Copies them to the screen, painted again where that is due. `hurry`: the ground is stretched for the moment, and so are they. */
  draw(to: CanvasRenderingContext2D, store: Store, cam: Camera, width: number, height: number, dpr: number, geo: { sites: readonly Point[]; typical: number; bounds: Rect }, hurry: boolean) {
    const { sheet } = this;
    const now = performance.now();
    const shown: { rail: Rail; state: State; way: number }[] = [];
    const known: number[] = [];
    const uses: number[] = [];
    for (const rail of store.rails) {
      const look = rail.level > 0 ? railShown(store, rail) : undefined; // the first level is drawn with the works
      if (!look) continue;
      shown.push({ rail, ...look });
      known.push(rail.a, rail.b, rail.level * 2 + Number(look.state === "cut"));
      uses.push(STATES.indexOf(look.state) * 4 + look.way);
    }
    const same = (a: readonly number[], b: readonly number[]) => a.length === b.length && a.every((n, i) => n === b[i]);
    const running = store.status ? !store.status.paused : false;
    const due = !same(uses, this.uses) && (!running || now - this.paintedAt >= USE_MS);
    const lies = sheet.holds(cam, width, height, dpr) || (hurry && dpr === sheet.dpr && sheet.covers(cam, width, height, geo.bounds));
    if (this.stale || due || !lies || !same(known, this.known)) {
      sheet.place(cam, width, height, dpr);
      this.paint(shown, geo);
      Object.assign(this, { known, uses, paintedAt: now, stale: false });
      this.paintings++;
    }
    sheet.show(to, cam);
  }

  private paint(shown: readonly { rail: Rail; state: State; way: number }[], { sites, typical }: { sites: readonly Point[]; typical: number }) {
    const { ctx: c, cam, dpr, width, height } = this.sheet;
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.clearRect(0, 0, width, height);
    const cell = typical * cam.scale;
    const { zoom } = networkWeights(cell);
    const lines = new Map<string, Line>();
    const arrows: { at: Point; angle: number; color: string }[] = [];
    for (const { rail: { a, b, level }, state, way } of shown) {
      const [p, q] = [cam.toScreen(sites[a]), cam.toScreen(sites[b])];
      if (Math.max(p.x, q.x) < -12 || Math.max(p.y, q.y) < -12 || Math.min(p.x, q.x) > width + 12 || Math.min(p.y, q.y) > height + 12) continue;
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
    if (cell < ARROW_CELL) return;
    for (const { at, angle, color } of arrows) {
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
  }
}
