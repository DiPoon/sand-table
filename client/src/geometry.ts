// Province polygons, borders, hit testing, the camera and moving divisions.
// Maps with only province sites still get clipped Voronoi cells. No DOM.

import { Delaunay } from "d3-delaunay";
import { edgeKey, type Division, type StaticInfo } from "./store";

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** A border segment. q is -1 when the segment is on the outer edge of the map. */
export interface Border {
  p: number;
  q: number;
  a: Point;
  b: Point;
}

interface PolygonMap {
  spacing: number;
  vertices: Point[];
  polygons: number[][];
}

function extent(points: Point[], margin = 0): Rect {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const { x, y } of points) {
    x0 = Math.min(x0, x);
    y0 = Math.min(y0, y);
    x1 = Math.max(x1, x);
    y1 = Math.max(y1, y);
  }
  return { x0: x0 - margin, y0: y0 - margin, x1: x1 + margin, y1: y1 + margin };
}

/** Pair sides by their vertex IDs, including water borders absent from the movement graph. */
function polygonMap(sites: Point[], map: PolygonMap) {
  const { vertices, polygons } = map;
  const cells = polygons.map((ids) => ids.map((id) => vertices[id]));
  const unpaired = new Map<number, Border>();
  const borders: Border[] = [];
  const nearest = sites.map(() => Infinity);
  polygons.forEach((ids, p) => {
    for (let k = 0; k < ids.length; k++) {
      const i = ids[k], j = ids[(k + 1) % ids.length];
      const key = edgeKey(i, j, vertices.length);
      const side = unpaired.get(key);
      if (!side) {
        unpaired.set(key, { p, q: -1, a: vertices[i], b: vertices[j] });
        continue;
      }
      unpaired.delete(key);
      side.q = p;
      borders.push(side);
      const d = dist(sites[side.p], sites[p]);
      nearest[side.p] = Math.min(nearest[side.p], d);
      nearest[p] = Math.min(nearest[p], d);
    }
  });
  for (const side of unpaired.values()) borders.push(side);
  const spacing = nearest.map((d) => Number.isFinite(d) ? d : map.spacing);
  return { bounds: extent(vertices), cells, borders, spacing, typical: map.spacing };
}

/** Legacy maps, including the hand-authored sample, supply only province sites. */
function voronoiMap(sites: Point[]) {
  const delaunay = Delaunay.from(sites, (p) => p.x, (p) => p.y);
  // d3-delaunay reports odd indices for degenerate inputs such as a single point.
  const neighbors = (i: number) => [...delaunay.neighbors(i)].filter((j) => j >= 0 && j < sites.length && j !== i);
  const spacing = sites.map((s, i) => {
    let best = Infinity;
    for (const j of neighbors(i)) best = Math.min(best, dist(s, sites[j]));
    return Number.isFinite(best) ? best : 100;
  });
  const typical = [...spacing].sort((a, b) => a - b)[spacing.length >> 1];
  const bounds = extent(sites, typical / 2);
  const voronoi = delaunay.voronoi([bounds.x0, bounds.y0, bounds.x1, bounds.y1]);
  const cells = sites.map((_, i) => {
    const poly = voronoi.cellPolygon(i) as [number, number][] | null;
    if (!poly) return [];
    const pts = poly.map(([x, y]) => ({ x, y }));
    pts.pop(); // closing vertex
    return pts;
  });

  // For each cell edge, the cell on the other side is the neighbour whose
  // site is as far from the edge's midpoint as this cell's site is. The
  // candidates are the Delaunay neighbours, not voronoi.neighbors: that one
  // pairs cells only by bit-equal vertices, and four sites on one circle can
  // give two circumcentres a ulp apart, of which d3 keeps one per cell, so
  // it would miss two cells that share a whole edge.
  const shared: Border[] = [];
  const outer: Border[] = [];
  cells.forEach((cell, i) => {
    const nbrs = neighbors(i);
    for (let k = 0; k < cell.length; k++) {
      const a = cell[k];
      const b = cell[(k + 1) % cell.length];
      const len = dist(a, b);
      if (len < 1e-9) continue;
      const m = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
      const di = dist(m, sites[i]);
      let q = -1;
      let bestErr = 1e-6 * Math.max(1, di);
      for (const j of nbrs) {
        const err = Math.abs(dist(m, sites[j]) - di);
        if (err < bestErr) {
          bestErr = err;
          q = j;
        }
      }
      if (q < 0) outer.push({ p: i, q: -1, a, b });
      else if (i < q) shared.push({ p: i, q, a, b });
    }
  });
  return { bounds, cells, borders: shared.concat(outer), spacing, typical };
}

function side(a: Point, b: Point, p: Point): number {
  return (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
}

/** Even-odd rule, counting points on the boundary as inside. */
function contains(cell: Point[], p: Point): boolean {
  let inside = false;
  for (let i = 0, j = cell.length - 1; i < cell.length; j = i++) {
    const a = cell[j], b = cell[i];
    const d = side(a, b, p);
    if (d === 0 && (a.x - p.x) * (b.x - p.x) <= 0 && (a.y - p.y) * (b.y - p.y) <= 0) return true;
    if ((a.y > p.y) !== (b.y > p.y) && (d > 0) === (b.y > a.y)) inside = !inside;
  }
  return inside;
}

/** Index cell bounding boxes once. A pointer stroke visits only the bins it passes through. */
class CellGrid {
  private readonly size: number;
  private readonly rows: number[][][];

  constructor(private readonly bounds: Rect, cells: Point[][], typical: number) {
    const { x0, y0, x1, y1 } = bounds;
    // Keep the grid linear in the number of cells even for sparse maps.
    this.size = Math.max(typical, Math.max(x1 - x0, y1 - y0) / Math.ceil(Math.sqrt(cells.length)));
    this.rows = Array.from({ length: this.row(y1) + 1 }, () => Array.from({ length: this.col(x1) + 1 }, () => []));
    cells.forEach((cell, p) => {
      const r = extent(cell);
      for (let y = this.row(r.y0); y <= this.row(r.y1); y++) {
        for (let x = this.col(r.x0); x <= this.col(r.x1); x++) this.rows[y][x].push(p);
      }
    });
  }

  private col(x: number) { return Math.floor((x - this.bounds.x0) / this.size); }
  private row(y: number) { return Math.floor((y - this.bounds.y0) / this.size); }

  at(p: Point): number[] {
    return this.rows[this.row(p.y)]?.[this.col(p.x)] ?? [];
  }

  along(a: Point, b: Point): Set<number> {
    if (a.y > b.y) [a, b] = [b, a];
    const candidates = new Set<number>();
    const last = Math.min(this.row(b.y), this.rows.length - 1);
    let start = this.col(a.x);
    for (let y = Math.max(0, this.row(a.y)); y <= last; y++) {
      // From the column where the line enters this row to where it leaves.
      const bottom = this.bounds.y0 + (y + 1) * this.size;
      const end = this.col(y === last ? b.x : a.x + (b.x - a.x) * (bottom - a.y) / (b.y - a.y));
      const lo = Math.max(0, Math.min(start, end));
      const hi = Math.min(this.rows[y].length - 1, Math.max(start, end));
      for (let x = lo; x <= hi; x++) for (const p of this.rows[y][x]) candidates.add(p);
      start = end;
    }
    return candidates;
  }
}

export class MapGeometry {
  readonly sites: Point[];
  readonly bounds: Rect;
  /** Cell polygon per province, without the closing vertex. */
  readonly cells: Point[][];
  /** Every border once: shared ones with p < q, then the outer edge. */
  readonly borders: Border[];
  /** Distance to the closest neighbouring site, for fitting markers and labels. */
  readonly spacing: number[];
  /** Nominal spacing in km, estimated by the median on site-only maps. */
  readonly typical: number;
  private readonly grid: CellGrid;

  constructor(points: Point[], map?: PolygonMap) {
    if (points.length === 0) throw new Error("a map needs at least one province");
    this.sites = points.map(({ x, y }) => ({ x, y }));
    const geometry = map ? polygonMap(this.sites, map) : voronoiMap(this.sites);
    this.bounds = geometry.bounds;
    this.cells = geometry.cells;
    this.borders = geometry.borders;
    this.spacing = geometry.spacing;
    this.typical = geometry.typical;
    this.grid = new CellGrid(this.bounds, this.cells, this.typical);
  }

  /** On shared boundaries the lower province ID wins. Outside the map returns -1. */
  find(p: Point): number {
    for (const i of this.grid.at(p)) if (contains(this.cells[i], p)) return i;
    return -1;
  }

  /**
   * Split at every border intersection, testing the open intervals in pointer
   * order. A corner touch adds no visit, and a concave cell can be revisited.
   */
  crossed(a: Point, b: Point): number[] {
    const out = [this.find(a)];
    if (a.x === b.x && a.y === b.y) return out;
    const cuts = [1];
    for (const i of this.grid.along(a, b)) {
      const cell = this.cells[i];
      for (let k = 0, j = cell.length - 1; k < cell.length; j = k++) {
        const p = cell[j], q = cell[k];
        if (side(a, b, p) * side(a, b, q) > 0) continue;
        const u = side(p, q, a), v = side(p, q, b);
        if (u * v < 0) cuts.push(u / (u - v));
      }
    }
    cuts.sort((x, y) => x - y);
    const add = (p: number) => { if (p !== out.at(-1)) out.push(p); };
    let prev = 0;
    for (const cut of cuts) {
      if (cut - prev < 1e-12) continue; // one vertex can give several nearly identical cuts
      const t = (prev + cut) / 2;
      add(this.find({ x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t }));
      prev = cut;
    }
    add(this.find(b));
    return out;
  }
}

export function dist(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

export function geometryFor(st: StaticInfo): MapGeometry {
  const map = st.geometry && { ...st.geometry, polygons: st.provinces.map((p) => p.polygon) };
  return new MapGeometry(st.provinces, map);
}

/**
 * How far a division has come towards path[0], from 0 to 1. The server's
 * progress counts up to cost(current → next) = distance × move_cost(next).
 * Zero for divisions that are not moving or whose progress we cannot see.
 */
export function progressRatio(st: StaticInfo, d: Division): number {
  if (!d.own || d.path.length === 0 || d.progress <= 0) return 0;
  const cost = st.stepCost(d.province, d.path[0]);
  if (!cost) return 0;
  return Math.min(1, d.progress / cost);
}

/** The middle of the widest opening between two provinces, by the sides they share. These stay as long as the map does. */
const openings = new WeakMap<readonly Border[], Point>();

function opening(sides: readonly Border[]): Point {
  let mid = openings.get(sides);
  if (!mid) {
    // A pair can share several sides. Use the widest opening in either direction.
    const { a, b } = sides.reduce((best, s) => dist(s.a, s.b) > dist(best.a, best.b) ? s : best);
    openings.set(sides, (mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }));
  }
  return mid;
}

/** Follow each shared polygon side on the way to the next site. The first
 * crossing also anchors the counter and attack arrow. Site-only maps omit
 * segments and retain the straight route between sites. */
export function movementRoute(
  sites: readonly Point[], from: number, path: readonly number[],
  segments?: ReadonlyMap<number, readonly Border[]>,
): { points: Point[]; crossing?: Point } {
  const points: Point[] = [];
  let crossing: Point | undefined;
  for (const to of path) {
    const sides = segments?.get(edgeKey(from, to, sites.length));
    if (sides?.length) {
      const mid = opening(sides);
      if (!points.length) crossing = mid;
      points.push(mid);
    }
    points.push(sites[to]);
    from = to;
  }
  return { points, crossing };
}

/** The division stays on its side until arrival. Site-only maps approximate
 * the crossing with the midpoint between sites. */
export function towards(from: Point, to: Point, ratio: number, crossing?: Point): Point {
  const end = crossing ?? { x: (from.x + to.x) / 2, y: (from.y + to.y) / 2 };
  const t = Math.max(0, Math.min(1, ratio));
  return { x: from.x + (end.x - from.x) * t, y: from.y + (end.y - from.y) * t };
}

/**
 * The vertical centres, relative to the site, of the two rows of counters in a
 * province where a battle goes on: its defenders and the divisions that came
 * in. `entries` are the directions (dy of each known way in) the attackers came
 * from; their row stands on that side, so that the arrow through the border
 * does not cross the defenders. It is below when the side is not known.
 */
export function battleRows(h: number, gap: number, entries: readonly number[]): { defend: number; attack: number } {
  const half = (h + gap) / 2;
  const above = entries.reduce((sum, dy) => sum + dy, 0) < 0;
  return above ? { defend: half, attack: -half } : { defend: -half, attack: half };
}

/**
 * How many of `count` counters in one province to draw when `fit` fit side by
 * side; the rest fold into a "+N" box. One counter always shows, even when the
 * box does not fit beside it, so that a zoomed-out stack can still be clicked
 * and its first division still shows where it is going.
 */
export function shownCounters(count: number, fit: number): number {
  if (count <= Math.max(1, fit)) return count;
  return Math.max(1, fit - 1);
}

/** The name of a city on the screen: its middle and size in pixels, and the level of its factory. */
export interface CityName {
  id: number;
  level: number;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Other middles it can have, where the first is taken. */
  others?: readonly Point[];
}

/**
 * The names of cities that show, the largest factories first: a name is left
 * out where it would come within `gap` pixels of one of a larger city, and no
 * more than `most` are kept, so that they spread over the map. Given the cities
 * of the whole map, the answer depends on the zoom alone, so that names do not
 * come and go while the map is dragged. A city whose place is taken tries its
 * others before a smaller one gets its turn.
 *
 * The cities come in the order of their ids. Few of thousands get a name, on every
 * frame: only of those that get their turn does `name` work out where it goes.
 */
export function shownCities<C extends Pick<CityName, "id" | "level">>(
  cities: readonly C[], most: number, gap: number, name: (city: C) => CityName,
): CityName[] {
  const byLevel: C[][] = [];
  for (const city of cities) (byLevel[city.level] ??= []).push(city);
  const shown: CityName[] = [];
  for (const each of byLevel.reverse().flatMap((some) => some)) {
    if (shown.length >= most) break;
    const city = name(each);
    const free = [city, ...(city.others ?? [])].find(({ x, y }) => {
      const around = { x, y, w: city.w + 2 * gap, h: city.h + 2 * gap };
      return !shown.some((other) => overlap(around, other));
    });
    if (free) shown.push({ ...city, x: free.x, y: free.y });
  }
  return shown;
}

/** Whether two boxes, given by their middles and sizes, share any of the screen. */
export function overlap(a: Pick<CityName, "x" | "y" | "w" | "h">, b: Pick<CityName, "x" | "y" | "w" | "h">): boolean {
  return Math.abs(a.x - b.x) < (a.w + b.w) / 2 && Math.abs(a.y - b.y) < (a.h + b.h) / 2;
}

/**
 * The cells that carry the label of a named body of water: one per body, the
 * cell nearest the middle of its cells. A body is a run of water cells with
 * the same name that share borders, so a lake spanning several cells is named
 * once, and two lakes that happen to share a name are each named.
 */
export function waterLabelCells(
  provinces: readonly { name: string; x: number; y: number; terrain: number }[],
  passable: (terrain: number) => boolean,
  borders: readonly { p: number; q: number }[],
): Set<number> {
  const named = (i: number) => !!provinces[i].name && !passable(provinces[i].terrain);
  const root = provinces.map((_, i) => i);
  const find = (i: number): number => {
    while (root[i] !== i) i = root[i] = root[root[i]];
    return i;
  };
  for (const { p, q } of borders) {
    if (q < 0 || !named(p) || !named(q) || provinces[p].name !== provinces[q].name) continue;
    root[find(p)] = find(q);
  }
  const groups = new Map<number, number[]>();
  provinces.forEach((_, i) => {
    if (!named(i)) return;
    const r = find(i);
    let g = groups.get(r);
    if (!g) groups.set(r, (g = []));
    g.push(i);
  });
  const out = new Set<number>();
  for (const cells of groups.values()) {
    let cx = 0;
    let cy = 0;
    for (const i of cells) {
      cx += provinces[i].x;
      cy += provinces[i].y;
    }
    cx /= cells.length;
    cy /= cells.length;
    let best = cells[0];
    for (const i of cells) {
      const d = Math.hypot(provinces[i].x - cx, provinces[i].y - cy);
      if (d < Math.hypot(provinces[best].x - cx, provinces[best].y - cy)) best = i;
    }
    out.add(best);
  }
  return out;
}

/**
 * How to draw rivers and railways when a typical cell is `cell` pixels across,
 * so that a map looks the same at the same cell size whatever its spacing.
 * Tuned on the generated map, whose cells are about 42 km: 42 px a cell is
 * 1 px a km there. zoom thins and fades railways when zoomed out; sleepers
 * show once there is room for them.
 */
export function networkWeights(cell: number): { zoom: number; river: number; sleepers: boolean } {
  const k = cell / 42;
  return { zoom: Math.max(0.35, Math.min(1, k)), river: Math.max(1.2, Math.min(3, k * 1.6)), sleepers: k > 1.2 };
}

/** How large a cell can be zoomed to, at least, in pixels. */
export const maxCellPx = 150;

/** Maps world coordinates to screen pixels: screen = (world - origin) × scale. */
export class Camera {
  x = 0;
  y = 0;
  scale = 1;
  /** The zoom at which the whole map fits the screen. */
  whole = 1;
  minScale = 0.05;
  maxScale = 20;

  toScreen(p: Point): Point {
    return { x: (p.x - this.x) * this.scale, y: (p.y - this.y) * this.scale };
  }

  toWorld(p: Point): Point {
    return { x: p.x / this.scale + this.x, y: p.y / this.scale + this.y };
  }

  /**
   * Shows the whole rectangle centred in a viewport, and sets the zoom limits
   * around that. Zooming in goes to 12 times the whole view, and on a large
   * map further, until a typical cell (`typical` apart) is maxCellPx across:
   * names and railway sleepers show only on cells that big.
   */
  fit(r: Rect, width: number, height: number, padding = 16, typical = 0) {
    this.scale = 0; // no view to leave alone
    this.limit(r, width, height, padding, typical);
    this.scale = this.whole;
    this.minScale = this.whole / 2;
    this.x = r.x0 + Math.max(1, r.x1 - r.x0) / 2 - width / 2 / this.whole;
    this.y = r.y0 + Math.max(1, r.y1 - r.y0) / 2 - height / 2 / this.whole;
  }

  /**
   * Sets the zoom limits for a viewport of this size and leaves the view alone, also where it is
   * further out or closer than they would now let it go: the next turn of the wheel must not jump.
   */
  limit(r: Rect, width: number, height: number, padding = 16, typical = 0) {
    const w = Math.max(1, r.x1 - r.x0);
    const h = Math.max(1, r.y1 - r.y0);
    const s = Math.max(1e-6, Math.min((width - 2 * padding) / w, (height - 2 * padding) / h));
    this.whole = s;
    this.minScale = Math.min(s / 2, this.scale);
    this.maxScale = Math.max(s * 12, typical > 0 ? maxCellPx / typical : 0, this.scale);
  }

  /** Zooms by factor, keeping the world point under the screen point where it is. */
  zoomAt(screen: Point, factor: number) {
    const before = this.toWorld(screen);
    this.scale = Math.max(this.minScale, Math.min(this.maxScale, this.scale * factor));
    this.x = before.x - screen.x / this.scale;
    this.y = before.y - screen.y / this.scale;
  }

  /** Moves the view by a drag of (dx, dy) screen pixels. */
  pan(dx: number, dy: number) {
    this.x -= dx / this.scale;
    this.y -= dy / this.scale;
  }

  /**
   * Takes the view of this size so many pixels right and down, but its middle not off the rectangle,
   * or no further off it than it is: a key that is held down would lose the map.
   */
  glide(dx: number, dy: number, r: Rect, width: number, height: number) {
    const along = (from: number, by: number, low: number, high: number) => {
      const to = from + by;
      return by > 0 ? Math.min(to, Math.max(from, high)) : Math.max(to, Math.min(from, low));
    };
    const [w, h] = [width / 2 / this.scale, height / 2 / this.scale];
    this.x = along(this.x, dx / this.scale, r.x0 - w, r.x1 - w);
    this.y = along(this.y, dy / this.scale, r.y0 - h, r.y1 - h);
  }
}
