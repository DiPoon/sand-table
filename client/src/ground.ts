// The ground of the map: cells, fog, borders, rivers and railways. They are kept on a canvas of
// their own, a little larger than the screen, and a frame only copies it. What changes is painted
// again where it changed and nowhere else.
//
// What is painted again, and when. This is the only list: whatever `paint` reads from the store
// has to be in `look` (a cell) or `railLook` (a railway), or its change would not show.
//
//   the map, the size of the window, the zoom, the map mode   everything
//   a cell: its colour (who holds it) and fog                 the cell and a few pixels around it,
//                                                             with the borders on its edge
//   a railway: its level, and on the economy map whether     the strip it runs through
//     it is the player's: those are not here
//   the map is dragged further than the spare edge            the strips that come into sight
//
// Not here: the player's railways on the economy map, which change with every tick (rails.ts), and what
// is drawn on every frame: battles, the selection, facilities, divisions and
// names (render.ts). The areas of operations are on a layer of their own there (`Overlay`).

import { Camera, type MapGeometry, type Point, type Rect, networkWeights } from "./geometry";
import type { MapMode, Palette } from "./palette";
import { railShown } from "./rails";
import { type Rail, RIVER_LARGE, RIVER_NONE, type StaticInfo, type Store } from "./store";

/** The front line's width, in pixels. */
const FRONT_WIDTH = 3;
const RIVER = "#3b7cc2";
const RAIL = "#463d35";
const INK = "#1b1d21";
const BACKGROUND = "#1d2228";

/** How far the canvas goes beyond the screen on each side, in pixels: a drag shorter than this paints nothing. */
const SPARE = 96;
/** Changes are gathered in squares of this many device pixels. */
const BLOCK = 48;
/** The furthest a line reaches beyond the cell or the railway it belongs to, in pixels: half the widest, and its cap. */
const REACHES = 8;

/**
 * While the wheel turns, a sheet that took longer than this to paint is stretched instead, for at
 * most so long (both in milliseconds) and to at most so many times its size.
 */
const SLOW = 12;
const STRETCHED_FOR = 3000;
const STRETCHED_BY = 3;

/** Borders that look the same whoever holds the land. */
const enum Side {
  Hidden,
  Coast,
  Land,
}

/** A canvas that is larger than the screen and stays where it is on the map while the camera moves over it. */
export class Sheet {
  readonly canvas = document.createElement("canvas");
  readonly ctx: CanvasRenderingContext2D;
  /** The camera it was painted with: its corner is the corner of the canvas. */
  readonly cam = new Camera();
  /** Its size in CSS pixels. */
  width = 0;
  height = 0;
  dpr = 1;

  constructor(opaque: boolean) {
    this.ctx = this.canvas.getContext("2d", { alpha: !opaque })!;
  }

  /** Fits it to the screen, with the camera in the middle. Nothing on it is valid afterwards. */
  place(cam: Camera, width: number, height: number, dpr: number) {
    const w = Math.round(width * dpr) + 2 * Math.round(SPARE * dpr);
    const h = Math.round(height * dpr) + 2 * Math.round(SPARE * dpr);
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    this.dpr = dpr;
    this.width = w / dpr;
    this.height = h / dpr;
    this.cam.scale = cam.scale;
    const spare = Math.round(SPARE * dpr) / dpr / cam.scale;
    this.cam.x = cam.x - spare;
    this.cam.y = cam.y - spare;
  }

  /** Where the corner of the screen is on the canvas, in whole device pixels. */
  offset(cam: Camera): Point {
    const k = this.cam.scale * this.dpr;
    return { x: Math.round((cam.x - this.cam.x) * k), y: Math.round((cam.y - this.cam.y) * k) };
  }

  /** Whether the screen lies on it at the same zoom. */
  holds(cam: Camera, width: number, height: number, dpr: number): boolean {
    if (cam.scale !== this.cam.scale || dpr !== this.dpr) return false;
    const { x, y } = this.offset(cam);
    return x >= 0 && y >= 0 && x + Math.round(width * dpr) <= this.canvas.width && y + Math.round(height * dpr) <= this.canvas.height;
  }

  /** Whether it has all of the map (`bounds`) that the screen shows, also at another zoom. */
  covers(cam: Camera, width: number, height: number, { x0, y0, x1, y1 }: Rect): boolean {
    const { x, y, scale } = this.cam;
    return Math.max(cam.x, x0) >= x && Math.max(cam.y, y0) >= y
      && Math.min(cam.x + width / cam.scale, x1) <= x + this.width / scale
      && Math.min(cam.y + height / cam.scale, y1) <= y + this.height / scale;
  }

  /** Copies it to the screen. At another zoom it is stretched: the blur is for the moment the wheel turns. */
  show(to: CanvasRenderingContext2D, cam: Camera) {
    to.save();
    to.setTransform(1, 0, 0, 1, 0, 0);
    if (cam.scale === this.cam.scale) {
      const { x, y } = this.offset(cam);
      to.drawImage(this.canvas, -x, -y);
    } else {
      const zoom = cam.scale / this.cam.scale;
      const k = cam.scale * this.dpr;
      to.drawImage(this.canvas, (this.cam.x - cam.x) * k, (this.cam.y - cam.y) * k, this.canvas.width * zoom, this.canvas.height * zoom);
    }
    to.restore();
  }
}

/** The parts of a sheet that are to be painted again, in squares of BLOCK device pixels. */
export class Blocks {
  /** The marked ones, `cols` in a row. */
  private marked = new Uint8Array(0);
  cols = 0;
  private rows = 0;

  constructor(private readonly sheet: Sheet) {}

  /** How many there are. */
  get of(): number {
    return this.marked.length;
  }

  /** How many are marked. */
  get count(): number {
    return this.marked.reduce((n, d) => n + d, 0);
  }

  /** Marks all of the sheet, after it was placed. */
  all() {
    const { width, height } = this.sheet.canvas;
    this.cols = Math.ceil(width / BLOCK);
    this.rows = Math.ceil(height / BLOCK);
    this.marked = new Uint8Array(this.cols * this.rows).fill(1);
  }

  /** Once they are painted. */
  clear() {
    this.marked.fill(0);
  }

  /** Marks those under a rectangle of the sheet, in device pixels. */
  mark(x0: number, y0: number, x1: number, y1: number) {
    const c0 = Math.max(0, Math.floor(x0 / BLOCK)), c1 = Math.min(this.cols - 1, Math.floor(x1 / BLOCK));
    const r0 = Math.max(0, Math.floor(y0 / BLOCK)), r1 = Math.min(this.rows - 1, Math.floor(y1 / BLOCK));
    for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) this.marked[r * this.cols + c] = 1;
  }

  /** Marks those under a rectangle on the map, with `pad` pixels around it. */
  markMap(x0: number, y0: number, x1: number, y1: number, pad: number) {
    const { cam, dpr } = this.sheet;
    const k = cam.scale * dpr;
    this.mark((x0 - cam.x) * k - pad * dpr, (y0 - cam.y) * k - pad * dpr, (x1 - cam.x) * k + pad * dpr, (y1 - cam.y) * k + pad * dpr);
  }

  /** Whether a rectangle on the map, with `pad` pixels around it, touches a marked one. */
  touched(x0: number, y0: number, x1: number, y1: number, pad: number): boolean {
    const { cam, dpr } = this.sheet;
    const k = cam.scale * dpr;
    const c0 = Math.max(0, Math.floor(((x0 - cam.x) * k - pad * dpr) / BLOCK)), c1 = Math.min(this.cols - 1, Math.floor(((x1 - cam.x) * k + pad * dpr) / BLOCK));
    const r0 = Math.max(0, Math.floor(((y0 - cam.y) * k - pad * dpr) / BLOCK)), r1 = Math.min(this.rows - 1, Math.floor(((y1 - cam.y) * k + pad * dpr) / BLOCK));
    for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) if (this.marked[r * this.cols + c]) return true;
    return false;
  }

  /** Lets what is painted next reach the marked ones only. With all of them marked there is nothing to hold back. */
  clip() {
    if (this.count === this.of) return;
    const { ctx: c } = this.sheet;
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.beginPath();
    for (const [x, y, w, h] of this.areas()) c.rect(x, y, w, h);
    c.clip();
  }

  /** The marked ones as rectangles: runs in a row, and equal runs in the rows below joined. */
  private areas(): [number, number, number, number][] {
    const out: [number, number, number, number][] = [];
    let open = new Map<number, [number, number, number, number]>();
    for (let r = 0; r < this.rows; r++) {
      const next = new Map<number, [number, number, number, number]>();
      for (let c = 0; c < this.cols; c++) {
        if (!this.marked[r * this.cols + c]) continue;
        const from = c;
        while (c < this.cols && this.marked[r * this.cols + c]) c++;
        const key = from * this.cols + c;
        const above = open.get(key);
        if (above) above[3] += BLOCK;
        else out.push([from * BLOCK, r * BLOCK, (c - from) * BLOCK, BLOCK]);
        next.set(key, above ?? out.at(-1)!);
      }
      open = next;
    }
    return out;
  }
}

/** The shape of a map in flat arrays, for loops over thousands of cells. */
class Shape {
  /** x and y of every corner, cell by cell; cell i has those from `from[i]` to `from[i + 1]`. */
  readonly points: Float64Array;
  readonly from: Uint32Array;
  /** Left, top, right and bottom of every cell. */
  readonly box: Float64Array;
  /** Both ends of every border. */
  readonly ends: Float64Array;
  readonly p: Int32Array;
  readonly q: Int32Array;
  readonly side: Uint8Array;
  readonly river: Uint8Array;

  constructor(readonly geo: MapGeometry, readonly st: StaticInfo) {
    const { cells, borders } = geo;
    this.from = new Uint32Array(cells.length + 1);
    cells.forEach((cell, i) => (this.from[i + 1] = this.from[i] + cell.length));
    this.points = new Float64Array(2 * this.from[cells.length]);
    this.box = new Float64Array(4 * cells.length).fill(Infinity);
    cells.forEach((cell, i) => {
      let k = 2 * this.from[i];
      let x1 = -Infinity, y1 = -Infinity;
      for (const { x, y } of cell) {
        this.points[k++] = x;
        this.points[k++] = y;
        this.box[4 * i] = Math.min(this.box[4 * i], x);
        this.box[4 * i + 1] = Math.min(this.box[4 * i + 1], y);
        x1 = Math.max(x1, x);
        y1 = Math.max(y1, y);
      }
      this.box[4 * i + 2] = x1;
      this.box[4 * i + 3] = y1;
    });
    const n = borders.length;
    this.ends = new Float64Array(4 * n);
    this.p = new Int32Array(n);
    this.q = new Int32Array(n);
    this.side = new Uint8Array(n);
    this.river = new Uint8Array(n);
    const kind = (p: number) => st.terrains[st.provinces[p].terrain]?.key;
    borders.forEach(({ p, q, a, b }, i) => {
      this.ends.set([a.x, a.y, b.x, b.y], 4 * i);
      this.p[i] = p;
      this.q[i] = q;
      const land = st.passable(p);
      this.side[i] = q < 0 ? (land ? Side.Coast : Side.Hidden) // the open sea at the edge of the map
        : land !== st.passable(q) ? Side.Coast
        : land ? Side.Land
        : kind(p) === kind(q) ? Side.Hidden : Side.Coast; // between two waters only a lake shore against the sea shows
      this.river[i] = q < 0 ? RIVER_NONE : (st.edge(p, q)?.river ?? RIVER_NONE);
    });
  }
}

/** How a cell looks on the ground. Two that are equal are painted alike. */
interface Look {
  color: string;
  fog: boolean;
  holder: number;
}

export class Ground {
  private readonly sheet = new Sheet(true);
  private shape: Shape | null = null;
  private looks: Look[] = [];
  private rails = new Map<number, { rail: Rail; look: number }>();
  private mode: MapMode = "political";
  private readonly dirty = new Blocks(this.sheet);
  /** Set when nothing on the sheet can be kept. */
  private stale = true;
  /** What the last painting of everything took, in milliseconds, and when the sheet was last brought up to date. */
  private cost = 0;
  private fresh = 0;
  private stretching = false;

  /** How many blocks the last frame painted, and how many there are, for tests and measurements. */
  painted = { blocks: 0, of: 0 };

  constructor(private readonly palette: Palette) {}

  /** Whether the last frame stretched the sheet to another zoom. */
  get stretched(): boolean {
    return this.stretching;
  }

  /** Pixels to a kilometre, as last painted. */
  get scale(): number {
    return this.sheet.cam.scale;
  }

  get canvas(): HTMLCanvasElement {
    return this.sheet.canvas;
  }

  /** Paints everything anew in the next frame. */
  forget() {
    this.stale = true;
  }

  setMap(geo: MapGeometry, st: StaticInfo) {
    this.shape = new Shape(geo, st);
    this.stale = true;
  }

  /**
   * Brings the ground up to date and copies it to the screen. `hurry` is while the wheel turns: a
   * sheet that took long to paint is stretched for now, where it covers the screen.
   */
  draw(to: CanvasRenderingContext2D, store: Store, cam: Camera, mode: MapMode, width: number, height: number, dpr: number, hurry: boolean): void {
    const { sheet } = this;
    const now = performance.now();
    const known = !this.stale && mode === this.mode && dpr === sheet.dpr;
    this.painted = { blocks: 0, of: this.dirty.of };
    const stretch = cam.scale / sheet.cam.scale;
    this.stretching = hurry && known && stretch !== 1 && Math.max(stretch, 1 / stretch) < STRETCHED_BY && this.cost > SLOW
      && now - this.fresh < STRETCHED_FOR && sheet.covers(cam, width, height, this.shape!.geo.bounds);
    if (this.stretching) {
      sheet.show(to, cam);
      return;
    }
    const size = sheet.canvas.width === Math.round(width * dpr) + 2 * Math.round(SPARE * dpr)
      && sheet.canvas.height === Math.round(height * dpr) + 2 * Math.round(SPARE * dpr);
    const all = !known || !size || cam.scale !== sheet.cam.scale || !this.follow(cam, width, height);
    if (all) {
      this.mode = mode;
      sheet.place(cam, width, height, dpr);
      this.dirty.all();
      this.stale = false;
    }
    this.compare(store, all);
    this.paint();
    sheet.show(to, cam);
    // The browser may put off the painting until the sheet is copied.
    this.fresh = performance.now();
    if (all) this.cost = this.fresh - now;
  }

  /** The camera of the last frame, on whole pixels of the sheet: what is drawn over the ground lines up with it. */
  aligned(cam: Camera): Camera {
    const { sheet } = this;
    const out = Object.assign(new Camera(), cam);
    if (cam.scale !== sheet.cam.scale) return out;
    const { x, y } = sheet.offset(cam);
    out.x = sheet.cam.x + x / (cam.scale * sheet.dpr);
    out.y = sheet.cam.y + y / (cam.scale * sheet.dpr);
    return out;
  }

  /** Moves the sheet along when the screen has left it, keeping what both have. False when that is nothing. */
  private follow(cam: Camera, width: number, height: number): boolean {
    const { sheet } = this;
    if (sheet.holds(cam, width, height, sheet.dpr)) return true;
    const spare = Math.round(SPARE * sheet.dpr);
    const { x, y } = sheet.offset(cam);
    const [dx, dy] = [x - spare, y - spare];
    const { width: w, height: h } = sheet.canvas;
    if (Math.abs(dx) >= w || Math.abs(dy) >= h) return false;
    const c = sheet.ctx;
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.globalCompositeOperation = "copy";
    c.drawImage(sheet.canvas, -dx, -dy);
    c.globalCompositeOperation = "source-over";
    const k = sheet.cam.scale * sheet.dpr;
    sheet.cam.x += dx / k;
    sheet.cam.y += dy / k;
    if (dx > 0) this.dirty.mark(w - dx, 0, w, h);
    if (dx < 0) this.dirty.mark(0, 0, -dx, h);
    if (dy > 0) this.dirty.mark(0, h - dy, w, h);
    if (dy < 0) this.dirty.mark(0, 0, w, -dy);
    return true;
  }

  /** Finds the cells and railways that look different from how they were painted. */
  private compare(store: Store, all: boolean) {
    const { box, geo } = this.shape!;
    const economy = this.mode === "economy";
    for (let i = 0; i < geo.cells.length; i++) {
      const view = store.provinces[i];
      const color = this.palette.cell(store, i, this.mode);
      const fog = store.inFog(i);
      const holder = view?.controller ?? 0;
      const old = this.looks[i];
      if (!all && old && old.color === color && old.fog === fog && old.holder === holder) continue;
      this.looks[i] = { color, fog, holder };
      if (!all) this.dirty.markMap(box[4 * i], box[4 * i + 1], box[4 * i + 2], box[4 * i + 3], REACHES);
    }
    const { sites } = geo;
    const seen = new Map<number, { rail: Rail; look: number }>();
    const strip = ({ a, b }: Rail) => {
      const [s, t] = [sites[a], sites[b]];
      this.dirty.markMap(Math.min(s.x, t.x), Math.min(s.y, t.y), Math.max(s.x, t.x), Math.max(s.y, t.y), REACHES);
    };
    for (const rail of store.rails) {
      const look = railLook(store, rail, economy);
      if (look === 0) continue;
      const key = rail.a * sites.length + rail.b;
      if (!all && this.rails.get(key)?.look !== look) strip(rail);
      seen.set(key, { rail, look });
    }
    if (!all) for (const [key, { rail }] of this.rails) if (!seen.has(key)) strip(rail);
    this.rails = seen;
  }

  /** Paints the marked blocks. The same blocks come out the same whatever else is painted with them. */
  private paint() {
    this.painted = { blocks: this.dirty.count, of: this.dirty.of };
    if (!this.painted.blocks) return;
    const { sheet, mode, looks, palette } = this;
    const { points, from, box, ends, p, q, side, river, geo, st } = this.shape!;
    const { cam, dpr, ctx: c } = sheet;
    const { x: ox, y: oy, scale } = cam;
    const economy = mode === "economy";
    c.save();
    this.dirty.clip();
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.fillStyle = BACKGROUND;
    c.fillRect(0, 0, sheet.canvas.width, sheet.canvas.height);
    c.setTransform(dpr, 0, 0, dpr, 0, 0);

    // Cells: by mode the controller or terrain, or water; then the terrain pattern.
    // Over land out of sight lies the fog, lighter outside the political map: it is in the colour
    // and in the pattern already, as filling thousands of cells twice more would take as long as
    // everything else. They are grouped by fill so that a thousand cells take a few dozen fills, in
    // an order that does not depend on which cells are painted: where two meet, the later one has
    // the last word on the edge.
    const fills = new Map<string, Path2D>();
    const patterned = new Map<number, Path2D>(); // by terrain, those in the fog by `fogKey`
    const group = <K>(m: Map<K, Path2D>, k: K) => {
      let path = m.get(k);
      if (!path) m.set(k, (path = new Path2D()));
      return path;
    };
    const trace = (to: Path2D, i: number) => {
      const end = 2 * from[i + 1];
      for (let k = 2 * from[i]; k < end; k += 2) {
        const x = (points[k] - ox) * scale, y = (points[k + 1] - oy) * scale;
        if (k === 2 * from[i]) to.moveTo(x, y);
        else to.lineTo(x, y);
      }
      // Not closed: a fill closes it, and closePath takes longer the more cells there are on the path.
    };
    for (let i = 0; i < geo.cells.length; i++) {
      if (from[i + 1] === from[i] || !this.dirty.touched(box[4 * i], box[4 * i + 1], box[4 * i + 2], box[4 * i + 3], 1)) continue;
      const { color, fog } = looks[i];
      const { terrain } = st.provinces[i];
      trace(group(fills, fog ? palette.fogged(color, mode) : color), i);
      // The sea is dark in the fog and has no lines: on most of a map they take longer than they tell.
      if (fog && !st.isSea(i)) trace(group(patterned, fogKey(economy ? -1 : terrain)), i);
      else if (!fog && !economy && palette.patterns[terrain]) trace(group(patterned, terrain), i);
    }
    // Patterns are anchored to the map so that they pan with it.
    const anchor = new DOMMatrix().translateSelf(-ox * scale, -oy * scale);
    for (const color of [...fills.keys()].sort()) {
      c.fillStyle = color;
      c.fill(fills.get(color)!);
    }
    for (const terrain of [...patterned.keys()].sort((a, b) => a - b)) {
      const pattern = terrain < 0 ? palette.fogPattern(fogKey(terrain), mode) : palette.patterns[terrain]!;
      pattern.setTransform(anchor);
      c.fillStyle = pattern;
      c.fill(patterned.get(terrain)!);
    }

    // Rivers lie on borders: the province and coast lines go under them, the front line
    // over them, so that a front along a river shows.
    const thin = new Path2D(), coast = new Path2D(), front = new Path2D();
    const plain = [new Path2D(), new Path2D()], underFront = [new Path2D(), new Path2D()]; // small and large rivers
    for (let i = 0; i < p.length; i++) {
      if (side[i] === Side.Hidden) continue;
      const ax = ends[4 * i], ay = ends[4 * i + 1], bx = ends[4 * i + 2], by = ends[4 * i + 3];
      if (!this.dirty.touched(Math.min(ax, bx), Math.min(ay, by), Math.max(ax, bx), Math.max(ay, by), REACHES)) continue;
      const line = (to: Path2D) => {
        to.moveTo((ax - ox) * scale, (ay - oy) * scale);
        to.lineTo((bx - ox) * scale, (by - oy) * scale);
      };
      const land = side[i] === Side.Land;
      const [here, there] = [looks[p[i]], looks[q[i]]];
      const divided = land && here.holder !== there.holder;
      line(!land ? coast : divided ? front : thin);
      if (river[i] !== RIVER_NONE) line((divided ? underFront : plain)[river[i] === RIVER_LARGE ? 1 : 0]);
    }
    const net = networkWeights(geo.typical * scale);
    const stroke = (path: Path2D, color: string, width: number) => {
      c.strokeStyle = color;
      c.lineWidth = width;
      c.stroke(path);
    };
    stroke(thin, "rgba(20, 20, 25, 0.22)", 1);
    stroke(coast, "rgba(25, 45, 70, 0.7)", 1.5);
    c.lineCap = "round";
    // Along the front the line over the river is heavy, so the river is wide enough to leave a blue
    // band on either side of it, and a large river still wider than a small one: the front is where
    // an attack crosses it.
    stroke(plain[0], RIVER, net.river);
    stroke(plain[1], RIVER, net.river * 1.8);
    stroke(underFront[0], RIVER, Math.max(net.river, FRONT_WIDTH + 3));
    stroke(underFront[1], RIVER, Math.max(net.river * 1.8, FRONT_WIDTH + 6));
    stroke(front, INK, FRONT_WIDTH);
    this.paintRails(net);
    c.restore();
    this.dirty.clear();
  }

  /** Railways join the centres of the provinces they connect. The player's own on the economy map are drawn over the ground. */
  private paintRails(net: { zoom: number; sleepers: boolean }) {
    const { sheet: { ctx: c, cam }, mode } = this;
    const { sites } = this.shape!.geo;
    const { zoom } = net;
    const economy = mode === "economy";
    // By width: a thousand railways take a few strokes.
    const paths = new Map<number, Path2D>();
    const all = new Path2D();
    for (const { rail } of this.rails.values()) {
      const [from, to] = [sites[rail.a], sites[rail.b]];
      if (!this.dirty.touched(Math.min(from.x, to.x), Math.min(from.y, to.y), Math.max(from.x, to.x), Math.max(from.y, to.y), REACHES)) continue;
      const a = cam.toScreen(from);
      const z = cam.toScreen(to);
      let path = paths.get(rail.level);
      if (!path) paths.set(rail.level, (path = new Path2D()));
      for (const p of [path, all]) {
        p.moveTo(a.x, a.y);
        p.lineTo(z.x, z.y);
      }
    }
    c.save();
    // Quiet on the political map and when zoomed out, where the network would hide the map.
    c.globalAlpha = economy ? 1 : (mode === "political" ? 0.4 : 0.8) * (0.6 + 0.4 * zoom);
    c.lineCap = "round";
    c.strokeStyle = RAIL;
    for (const level of [...paths.keys()].sort()) {
      c.lineWidth = (1.2 + Math.min(level, 5) * 0.7) * zoom;
      c.stroke(paths.get(level)!);
    }
    // Sleepers, once there is room to see them.
    if (net.sleepers && !economy) {
      c.strokeStyle = "rgba(255, 250, 240, 0.8)";
      c.lineWidth = 1;
      c.setLineDash([2, 5]);
      c.stroke(all);
    }
    c.restore();
  }

  /**
   * For tests: how many pixels differ from the ground painted afresh, in the block that differs the
   * most. A change that did not show leaves a cell or a line there; along the edges of shapes a few
   * pixels always come out a little different when the shapes around them are painted or not. The
   * ground is as painted afresh afterwards.
   */
  wrong(store: Store): number {
    const { canvas: { width, height }, ctx } = this.sheet;
    const was = ctx.getImageData(0, 0, width, height).data;
    this.dirty.all();
    this.compare(store, true);
    this.paint();
    const is = ctx.getImageData(0, 0, width, height).data;
    const blocks = new Uint32Array(this.dirty.of);
    for (let i = 0; i < is.length; i += 4) {
      if (Math.max(Math.abs(was[i] - is[i]), Math.abs(was[i + 1] - is[i + 1]), Math.abs(was[i + 2] - is[i + 2])) <= 24) continue;
      const at = i / 4;
      blocks[Math.floor(at / width / BLOCK) * this.dirty.cols + Math.floor((at % width) / BLOCK)]++;
    }
    return Math.max(...blocks);
  }
}

/** A negative number for a terrain (-1 = none), and the terrain for that number. */
const fogKey = (terrain: number) => -2 - terrain;

/** A number for how a railway looks on the ground: equal numbers are painted alike. 0 for one that is not there: drawn with the works, or by itself. */
export const railLook = (store: Store, rail: Rail, economy: boolean): number =>
  economy && railShown(store, rail) ? 0 : rail.level;
