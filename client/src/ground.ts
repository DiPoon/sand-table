// The ground of the map: cells, fog, borders, rivers and railways. They are kept on a canvas of
// their own, a little larger than the screen, and a frame only copies it. What changes is painted
// again where it changed and nowhere else.
//
// What is painted again, and when. This is the only list: whatever `paint` reads from the store
// has to be in `look` (a cell) or `railLook` (a railway), or its change would not show.
//
//   the map, the size of the window, the zoom, the map mode   everything
//   a cell: its colour (who holds it; on the economy map the  the cell and a few pixels around it,
//     zone), fog, and on the economy map its zone and         with the borders on its edge
//     whether supplies reach it and go beyond it
//   a railway: its level, and on the economy map its state    the strip it runs through
//     and which way the products go
//   the map is dragged further than the spare edge            the strips that come into sight
//
// Not here, because it is drawn on every frame: battles, the selection, facilities, divisions and
// names (render.ts). The areas of operations are on a layer of their own there (`Overlay`).

import { Camera, type MapGeometry, type Point, type Rect, networkWeights } from "./geometry";
import { type MapMode, RAIL_COLORS, type Palette } from "./palette";
import { type Rail, RIVER_LARGE, RIVER_NONE, type StaticInfo, type Store } from "./store";

/** The front line's width, in pixels. */
const FRONT_WIDTH = 3;
/** The width of the borders between gathering zones on the economy map. */
const ZONE_WIDTH = 2;
/** The edge of what hubs can supply. */
const REACH = "#7b1fa2";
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
  zone: number;
  /** Whether a hub supplies it, and the next step beyond it. */
  reached: boolean;
  beyond: boolean;
}

export class Ground {
  private readonly sheet = new Sheet(true);
  private shape: Shape | null = null;
  private looks: Look[] = [];
  private rails = new Map<number, { rail: Rail; look: number }>();
  private mode: MapMode = "political";
  /** The blocks to paint, `cols` in a row. */
  private dirty = new Uint8Array(0);
  private cols = 0;
  private rows = 0;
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
    this.painted = { blocks: 0, of: this.cols * this.rows };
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
      this.cols = Math.ceil(sheet.canvas.width / BLOCK);
      this.rows = Math.ceil(sheet.canvas.height / BLOCK);
      this.dirty = new Uint8Array(this.cols * this.rows).fill(1);
      this.stale = false;
    }
    this.compare(store, all);
    this.paint(store);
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
    if (dx > 0) this.soil(w - dx, 0, w, h);
    if (dx < 0) this.soil(0, 0, -dx, h);
    if (dy > 0) this.soil(0, h - dy, w, h);
    if (dy < 0) this.soil(0, 0, w, -dy);
    return true;
  }

  /** Marks the blocks under a rectangle of the sheet, in device pixels. */
  private soil(x0: number, y0: number, x1: number, y1: number) {
    const c0 = Math.max(0, Math.floor(x0 / BLOCK)), c1 = Math.min(this.cols - 1, Math.floor(x1 / BLOCK));
    const r0 = Math.max(0, Math.floor(y0 / BLOCK)), r1 = Math.min(this.rows - 1, Math.floor(y1 / BLOCK));
    for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) this.dirty[r * this.cols + c] = 1;
  }

  /** Whether a rectangle on the map, with `pad` pixels around it, touches a block to paint. */
  private touched(x0: number, y0: number, x1: number, y1: number, pad: number): boolean {
    const { cam, dpr } = this.sheet;
    const k = cam.scale * dpr;
    const c0 = Math.max(0, Math.floor(((x0 - cam.x) * k - pad * dpr) / BLOCK)), c1 = Math.min(this.cols - 1, Math.floor(((x1 - cam.x) * k + pad * dpr) / BLOCK));
    const r0 = Math.max(0, Math.floor(((y0 - cam.y) * k - pad * dpr) / BLOCK)), r1 = Math.min(this.rows - 1, Math.floor(((y1 - cam.y) * k + pad * dpr) / BLOCK));
    for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) if (this.dirty[r * this.cols + c]) return true;
    return false;
  }

  private soilMap(x0: number, y0: number, x1: number, y1: number) {
    const { cam, dpr } = this.sheet;
    const k = cam.scale * dpr, pad = REACHES * dpr;
    this.soil((x0 - cam.x) * k - pad, (y0 - cam.y) * k - pad, (x1 - cam.x) * k + pad, (y1 - cam.y) * k + pad);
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
      const own = economy ? view?.own : undefined;
      const zone = own ? own.zone : -2;
      const reached = !!own && own.delivery > 0;
      const beyond = !!own && own.beyond > 0;
      const old = this.looks[i];
      if (!all && old && old.color === color && old.fog === fog && old.holder === holder && old.zone === zone && old.reached === reached && old.beyond === beyond) continue;
      this.looks[i] = { color, fog, holder, zone, reached, beyond };
      if (!all) this.soilMap(box[4 * i], box[4 * i + 1], box[4 * i + 2], box[4 * i + 3]);
    }
    const { sites } = geo;
    const seen = new Map<number, { rail: Rail; look: number }>();
    const strip = ({ a, b }: Rail) => {
      const [s, t] = [sites[a], sites[b]];
      this.soilMap(Math.min(s.x, t.x), Math.min(s.y, t.y), Math.max(s.x, t.x), Math.max(s.y, t.y));
    };
    for (const rail of store.rails) {
      if (rail.level === 0) continue; // drawn with the works
      const key = rail.a * sites.length + rail.b;
      const look = railLook(store, rail, economy);
      if (!all && this.rails.get(key)?.look !== look) strip(rail);
      seen.set(key, { rail, look });
    }
    if (!all) for (const [key, { rail }] of this.rails) if (!seen.has(key)) strip(rail);
    this.rails = seen;
  }

  /** The marked blocks as rectangles: runs in a row, and equal runs in the rows below joined. */
  private areas(): [number, number, number, number][] {
    const out: [number, number, number, number][] = [];
    let open = new Map<number, [number, number, number, number]>();
    for (let r = 0; r < this.rows; r++) {
      const next = new Map<number, [number, number, number, number]>();
      for (let c = 0; c < this.cols; c++) {
        if (!this.dirty[r * this.cols + c]) continue;
        const from = c;
        while (c < this.cols && this.dirty[r * this.cols + c]) c++;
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

  /** Paints the marked blocks. The same blocks come out the same whatever else is painted with them. */
  private paint(store: Store) {
    const areas = this.areas();
    this.painted.blocks = this.dirty.reduce((n, d) => n + d, 0);
    this.painted.of = this.dirty.length;
    if (!areas.length) return;
    const { sheet, mode, looks, palette } = this;
    const { points, from, box, ends, p, q, side, river, geo, st } = this.shape!;
    const { cam, dpr, ctx: c } = sheet;
    const { x: ox, y: oy, scale } = cam;
    const economy = mode === "economy";
    c.save();
    c.setTransform(1, 0, 0, 1, 0, 0);
    if (this.painted.blocks < this.dirty.length) {
      c.beginPath();
      for (const [x, y, w, h] of areas) c.rect(x, y, w, h);
      c.clip();
    }
    c.fillStyle = BACKGROUND;
    c.fillRect(0, 0, sheet.canvas.width, sheet.canvas.height);
    c.setTransform(dpr, 0, 0, dpr, 0, 0);

    // Cells: by mode the controller, terrain or gathering zone, or water; then the terrain pattern.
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
      to.closePath();
    };
    for (let i = 0; i < geo.cells.length; i++) {
      if (from[i + 1] === from[i] || !this.touched(box[4 * i], box[4 * i + 1], box[4 * i + 2], box[4 * i + 3], 1)) continue;
      const { color, fog } = looks[i];
      const { terrain } = st.provinces[i];
      trace(group(fills, fog ? palette.fogged(color, mode) : color), i);
      if (fog) trace(group(patterned, fogKey(economy ? -1 : terrain)), i);
      else if (!economy && palette.patterns[terrain]) trace(group(patterned, terrain), i);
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

    // Rivers lie on borders: the province and coast lines go under them, the zone and front lines
    // over them, so that a front along a river shows.
    const thin = new Path2D(), coast = new Path2D(), zone = new Path2D(), front = new Path2D(), reach = new Path2D();
    const plain = [new Path2D(), new Path2D()], underFront = [new Path2D(), new Path2D()]; // small and large rivers
    for (let i = 0; i < p.length; i++) {
      if (side[i] === Side.Hidden) continue;
      const ax = ends[4 * i], ay = ends[4 * i + 1], bx = ends[4 * i + 2], by = ends[4 * i + 3];
      if (!this.touched(Math.min(ax, bx), Math.min(ay, by), Math.max(ax, bx), Math.max(ay, by), REACHES)) continue;
      const line = (to: Path2D) => {
        to.moveTo((ax - ox) * scale, (ay - oy) * scale);
        to.lineTo((bx - ox) * scale, (by - oy) * scale);
      };
      const land = side[i] === Side.Land;
      const [here, there] = [looks[p[i]], looks[q[i]]];
      const divided = land && here.holder !== there.holder;
      line(!land ? coast : divided ? front : economy && here.zone !== there.zone ? zone : thin);
      if (river[i] !== RIVER_NONE) line((divided ? underFront : plain)[river[i] === RIVER_LARGE ? 1 : 0]);
      // Where a division stops being supplied: between provinces in and out of reach, and where the
      // next step out of our land leads out of it.
      if (!economy || !land) continue;
      const [a, b] = [here.zone !== -2, there.zone !== -2]; // ours
      if (a && b ? here.reached !== there.reached : a ? here.reached && !here.beyond : b && there.reached && !there.beyond) line(reach);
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
    stroke(zone, "rgba(20, 20, 25, 0.6)", ZONE_WIDTH);
    stroke(front, INK, FRONT_WIDTH);
    if (economy) {
      stroke(reach, "rgba(255, 255, 255, 0.85)", 6);
      c.setLineDash([7, 6]);
      stroke(reach, REACH, 3);
      c.setLineDash([]);
    }
    this.paintRails(store, net);
    c.restore();
    this.dirty.fill(0);
  }

  /** Railways join the centres of the provinces they connect. */
  private paintRails(store: Store, net: { zoom: number; sleepers: boolean }) {
    const { sheet: { ctx: c, cam }, mode } = this;
    const { sites, typical } = this.shape!.geo;
    const zoom = net.zoom;
    const economy = mode === "economy";
    // By colour, width and dash: a thousand railways take a few strokes.
    const groups = new Map<string, { path: Path2D; color: string; width: number; cut: boolean }>();
    const arrows: { at: Point; angle: number; color: string }[] = [];
    const all = new Path2D();
    for (const { rail } of this.rails.values()) {
      const [from, to] = [sites[rail.a], sites[rail.b]];
      if (!this.touched(Math.min(from.x, to.x), Math.min(from.y, to.y), Math.max(from.x, to.x), Math.max(from.y, to.y), REACHES)) continue;
      const a = cam.toScreen(from);
      const z = cam.toScreen(to);
      const state = economy ? store.railState(rail) : undefined;
      const flow = rail.flow ?? 0;
      const color = state ? RAIL_COLORS[state === "open" && flow === 0 ? "idle" : state] : RAIL;
      const base = 1.2 + Math.min(rail.level, 5) * (economy && state ? 1 : 0.7);
      const width = base * (economy && state ? Math.max(0.6, zoom) : zoom);
      const key = `${color} ${rail.level} ${state === "cut"}`;
      let g = groups.get(key);
      if (!g) groups.set(key, (g = { path: new Path2D(), color, width, cut: state === "cut" }));
      for (const path of [g.path, all]) {
        path.moveTo(a.x, a.y);
        path.lineTo(z.x, z.y);
      }
      if (state && state !== "cut" && flow !== 0) {
        const angle = Math.atan2(z.y - a.y, z.x - a.x) + (flow < 0 ? Math.PI : 0);
        arrows.push({ at: { x: (a.x + z.x) / 2, y: (a.y + z.y) / 2 }, angle, color });
      }
    }
    c.save();
    // Quiet on the political map and when zoomed out, where the network would hide the map.
    c.globalAlpha = economy ? 1 : (mode === "political" ? 0.4 : 0.8) * (0.6 + 0.4 * zoom);
    c.lineCap = "round";
    for (const key of [...groups.keys()].sort()) {
      const g = groups.get(key)!;
      if (economy && g.color !== RAIL) {
        c.strokeStyle = "rgba(255, 255, 255, 0.75)";
        c.lineWidth = g.width + 2;
        c.stroke(g.path);
      }
      if (g.cut) c.setLineDash([2, 6]);
      c.strokeStyle = g.color;
      c.lineWidth = g.width;
      c.stroke(g.path);
      c.setLineDash([]);
    }
    // Sleepers, once there is room to see them.
    if (net.sleepers && !economy) {
      c.strokeStyle = "rgba(255, 250, 240, 0.8)";
      c.lineWidth = 1;
      c.setLineDash([2, 5]);
      c.stroke(all);
      c.setLineDash([]);
    }
    // Which way the products go, once there is room.
    if (typical * cam.scale >= 30) {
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
    this.dirty.fill(1);
    this.compare(store, true);
    this.paint(store);
    const is = ctx.getImageData(0, 0, width, height).data;
    const blocks = new Uint32Array(this.dirty.length);
    for (let i = 0; i < is.length; i += 4) {
      if (Math.max(Math.abs(was[i] - is[i]), Math.abs(was[i + 1] - is[i + 1]), Math.abs(was[i + 2] - is[i + 2])) <= 24) continue;
      const at = i / 4;
      blocks[Math.floor(at / width / BLOCK) * this.cols + Math.floor((at % width) / BLOCK)]++;
    }
    return Math.max(...blocks);
  }
}

/** A negative number for a terrain (-1 = none), and the terrain for that number. */
const fogKey = (terrain: number) => -2 - terrain;

/** A number for how a railway looks: equal numbers are painted alike. */
function railLook(store: Store, rail: Rail, economy: boolean): number {
  if (!economy) return rail.level;
  const state = ["open", "full", "cut", undefined].indexOf(store.railState(rail));
  return rail.level * 16 + state * 4 + Math.sign(rail.flow ?? 0) + 1;
}
