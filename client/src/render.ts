// Draws the map on a Canvas 2D context from the store, the geometry and the
// camera. Everything is drawn in screen pixels so that lines and text keep
// their size at any zoom.

import {
  type Border,
  type Camera,
  type MapGeometry,
  type Point,
  type Rect,
  battleRows,
  movementRoute,
  progressRatio,
  shownCounters,
  towards,
  networkWeights,
  zoneHues,
  type CityName,
  overlap,
  shownCities,
  waterLabelCells,
} from "./geometry";
import { BAR_FRAME, facilityLayout, facilityRow, HALO, hubMarker, ICON_LINE, NUMBER_CELL, NUMBER_GAP } from "./layout";
import { Halt, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind } from "./gen/sandtable/v1/staff_pb";
import { whole } from "./ui/dom";
import { type Move, orderMarkers, stopsOf, unmanned } from "./ops";
import { type Army, type Mission, type Division, edgeKey, RIVER_LARGE, RIVER_NONE, type StaticInfo, type Store } from "./store";

// ---- Colours ----

// Fixed palette indexed by faction ID. Neighbouring entries differ in hue so
// that factions 1 and 2, 2 and 3, ... never look alike.
const FACTION_COLORS = [
  "#3567c4", // blue
  "#c8433a", // red
  "#3a8f4c", // green
  "#d8962a", // amber
  "#7e52bd", // purple
  "#23999b", // teal
  "#9a663a", // brown
  "#cc4f98", // magenta
  "#7b8a25", // olive
  "#56687f", // slate
];
const NEUTRAL = "#b5ad9c";
const WATER = "#a7cbe0";
const SEA = "#8fb6d3";
const RIVER = "#3b7cc2";
const RAIL = "#463d35";

/** What the cells are coloured by. */
export type MapMode = "political" | "terrain" | "economy";

// Terrain mode colours, by terrain key. Keys not listed get NEUTRAL.
const TERRAIN_COLORS: Record<string, string> = {
  plains: "#b9cf8a",
  forest: "#6f9a5c",
  hills: "#c2ab7e",
  mountain: "#958a7e",
  marsh: "#86a088",
  urban: "#a9a5a0",
};

const BACKGROUND = "#1d2228";
const INK = "#1b1d21";
/** The front line's width, in pixels. */
const FRONT_WIDTH = 3;
/** The width of the borders between gathering zones on the economy map. */
const ZONE_WIDTH = 2;

// Railways on the economy map, by what the player can do with them.
/** The hubs that can raise a division, while the player chooses one. */
const OFFERED = "#8dff7a";
const FACTORY = "#3d3a52";
/** Work in progress on the economy map. */
const BUILDING = "#ff9d1f";
/** The same, ordered by the production list and not by the player. */
const BY_LIST = "#18a7b5";
const WORK_COLORS: Record<number, string> = { [WorkKind.FACTORY]: "#3d3a52", [WorkKind.HUB]: "#2f6f4f", [WorkKind.RAISE]: "#2c5fae" };
/** The edge of what hubs can supply. */
const REACH = "#7b1fa2";

const RAIL_COLORS = { open: "#2b6b4c", idle: "#5b534a", full: "#e2571e", cut: "#a3262b" };

// Corps colours by the number of the corps. They stand out on any faction's fill and differ from the red of attacks.
const ARMY_COLORS = ["#ffd23f", "#3ee6e0", "#ff7ad9", "#9cff57", "#ffa24c", "#b39dff", "#ffffff", "#4cc9ff", "#e0b07a"];
const FIELD_COLOR = "#cdd7e2";

/** The colour of a corps, by its number. Field armies share one: their corps show in their own. */
export function armyColor(store: Store, id: number): string {
  return ARMY_COLORS[store.corpsNumber(id) - 1] ?? FIELD_COLOR;
}

export function factionColor(id: number): string {
  return id >= 1 ? FACTION_COLORS[(id - 1) % FACTION_COLORS.length] : NEUTRAL;
}

function mix(hex: string, other: string, t: number): string {
  const a = parseInt(hex.slice(1), 16);
  const b = parseInt(other.slice(1), 16);
  const ch = (s: number) => Math.round(((a >> s) & 255) * (1 - t) + ((b >> s) & 255) * t);
  return `rgb(${ch(16)}, ${ch(8)}, ${ch(0)})`;
}

/** Map fill for a controller: the faction colour lightened so that names stay readable. */
function fillColor(controller: number): string {
  return controller >= 1 ? mix(factionColor(controller), "#ffffff", 0.28) : NEUTRAL;
}

// ---- Terrain patterns ----

type PatternPainter = (c: CanvasRenderingContext2D, size: number) => void;

// Keyed by terrain key from the data. Plains are left plain on purpose;
// keys not listed here are named in small letters on the map instead.
const TERRAIN_PATTERNS: Record<string, PatternPainter | null> = {
  plains: null,
  forest(c) {
    c.fillStyle = "rgba(20, 60, 25, 0.28)";
    for (const [x, y] of [
      [5, 6],
      [17, 15],
    ]) {
      c.beginPath();
      c.moveTo(x, y - 4);
      c.lineTo(x + 3.5, y + 3);
      c.lineTo(x - 3.5, y + 3);
      c.closePath();
      c.fill();
    }
  },
  hills(c) {
    c.strokeStyle = "rgba(70, 45, 20, 0.32)";
    c.lineWidth = 1.2;
    for (const [x, y] of [
      [6, 9],
      [18, 20],
    ]) {
      c.beginPath();
      c.arc(x, y, 4, Math.PI * 1.1, Math.PI * 1.9);
      c.stroke();
    }
  },
  mountain(c) {
    c.strokeStyle = "rgba(50, 40, 35, 0.4)";
    c.lineWidth = 1.3;
    for (const [x, y] of [
      [6, 10],
      [18, 21],
    ]) {
      c.beginPath();
      c.moveTo(x - 5, y + 3);
      c.lineTo(x, y - 4);
      c.lineTo(x + 5, y + 3);
      c.stroke();
    }
  },
  urban(c) {
    c.fillStyle = "rgba(40, 40, 50, 0.22)";
    c.fillRect(3, 3, 4, 4);
    c.fillRect(9, 4, 3, 3);
    c.fillRect(15, 14, 4, 4);
    c.fillRect(21, 15, 3, 3);
  },
  sea: null,
  marsh(c) {
    c.strokeStyle = "rgba(40, 70, 50, 0.35)";
    c.lineWidth = 1;
    for (const [x, y] of [
      [5, 8],
      [16, 19],
    ]) {
      c.beginPath();
      c.moveTo(x - 4, y);
      c.lineTo(x + 4, y);
      c.moveTo(x - 2, y - 3);
      c.lineTo(x - 2, y);
      c.moveTo(x + 1, y - 4);
      c.lineTo(x + 1, y);
      c.stroke();
    }
  },
  lake(c, n) {
    c.strokeStyle = "rgba(30, 80, 130, 0.35)";
    c.lineWidth = 1.2;
    for (const y of [7, 19]) {
      c.beginPath();
      for (let x = 0; x <= n; x += 2) {
        const yy = y + Math.sin((x / n) * Math.PI * 2 + (y > 10 ? Math.PI : 0)) * 1.8;
        if (x === 0) c.moveTo(x, yy);
        else c.lineTo(x, yy);
      }
      c.stroke();
    }
  },
};

function makePattern(ctx: CanvasRenderingContext2D, paint: PatternPainter, size: number): CanvasPattern | null {
  const tile = document.createElement("canvas");
  tile.width = tile.height = size;
  const c = tile.getContext("2d")!;
  paint(c, size);
  return ctx.createPattern(tile, "repeat");
}

function fogPattern(ctx: CanvasRenderingContext2D): CanvasPattern | null {
  return makePattern(
    ctx,
    (c, n) => {
      c.strokeStyle = "rgba(0, 0, 0, 0.22)";
      c.lineWidth = 1;
      c.beginPath();
      c.moveTo(0, n);
      c.lineTo(n, 0);
      c.stroke();
    },
    8,
  );
}

// ---- Renderer ----

export interface Highlight {
  /** Province whose panel is open, or -1. */
  province: number;
  /** Province under the mouse, or -1. */
  hover: number;
  /** Selected divisions. */
  selected: ReadonlySet<number>;
  /** Moves sent but not yet in the view. */
  pending: readonly Move[];
  /** Where they lead: acknowledged with a ring, not a path. */
  rings: ReadonlySet<number>;
  mode: MapMode;
  /** Own armies, with any outstanding orders applied only to this overlay. */
  armies: readonly Army[];
  army: number;
  /** Corps picked together, to make a field army of them. */
  picked: ReadonlySet<number>;
  /** The hovered or painted mission. index is the order it would replace, or -1. */
  stroke: { mission: Mission | null; invalid: boolean; index: number } | null;
  /** What the building tool would build on: provinces, or the route of a railway. */
  site: { cells: readonly number[]; route: readonly number[]; invalid: boolean } | null;
  /** The hubs to choose from for a new division. */
  offered: readonly number[];
}

/** What is under a screen point: a division counter, or the "+N" box of a crowded province. */
export type Hit = { division: number } | { overflow: number };

interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
  hit: Hit;
}

interface PlacedCounter {
  d: Division;
  x: number;
  y: number;
  w: number;
  h: number;
  route?: ReturnType<typeof movementRoute>;
}

/** Smallest cell whose name is drawn. From further out only the largest cities have theirs. */
const NAMED_CELL = 44;
/** How many of them, on a screen that shows the whole map. */
const CITIES = 12;
/** Pixels between two of them, so that they do not crowd in one corner. */
const CITY_GAP = 16;

const BLINK_MS = 450;
/** Pixels between the rows of defenders and attackers in one province. */
const FIGHT_GAP = 12;

export class Renderer {
  readonly ctx: CanvasRenderingContext2D;
  width = 0; // CSS pixels
  height = 0;
  private dpr = 1;
  private geo: MapGeometry | null = null;
  private st: StaticInfo | null = null;
  private terrainPatterns: (CanvasPattern | null)[] = [];
  private fog: CanvasPattern | null = null;
  private readonly segments = new Map<number, Border[]>();
  /** Typical distance between neighbouring provinces, in world units. */
  private typical = 1;
  /** The gathering zones of the view they were last worked out for. */
  private zones: { provinces: unknown; tick: number; hue: Map<number, number> } | null = null;
  /** Water cells that carry their body of water's name; the other cells of a lake stay unlabelled. */
  private waterLabels = new Set<number>();
  /** Widths of names, by font and text. */
  private readonly widths = new Map<string, number>();
  /** Counters drawn in the last frame, bottom to top, for hit testing. */
  private boxes: Box[] = [];

  constructor(readonly canvas: HTMLCanvasElement) {
    this.ctx = canvas.getContext("2d")!;
    this.fog = fogPattern(this.ctx);
  }

  setMap(geo: MapGeometry, st: StaticInfo) {
    this.geo = geo;
    this.st = st;
    this.typical = geo.typical || 1;
    this.zones = null;
    this.widths.clear();
    this.segments.clear();
    for (const b of geo.borders) {
      if (b.q < 0) continue;
      const key = edgeKey(b.p, b.q, geo.cells.length);
      const segments = this.segments.get(key);
      if (segments) segments.push(b);
      else this.segments.set(key, [b]);
    }
    this.waterLabels = waterLabelCells(st.provinces, (t) => st.terrains[t]?.passable !== false, geo.borders);
    this.terrainPatterns = st.terrains.map((t) => {
      const p = TERRAIN_PATTERNS[t.key];
      return p ? makePattern(this.ctx, p, 24) : null;
    });
  }

  /** Matches the backing store to the element size. Returns true if it changed. */
  resize(): boolean {
    const r = this.canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(r.width));
    const h = Math.max(1, Math.round(r.height));
    if (w === this.width && h === this.height && dpr === this.dpr) return false;
    this.width = w;
    this.height = h;
    this.dpr = dpr;
    this.canvas.width = Math.round(w * dpr);
    this.canvas.height = Math.round(h * dpr);
    return true;
  }

  /**
   * The colour of the zone that gathers at a hub, apart from its neighbours'.
   * Zones change with the front, so they are worked out again once per view;
   * a hub keeps its place in the order, and so mostly its colour.
   */
  private zoneFill(store: Store, hub: number): string {
    if (this.zones?.provinces !== store.provinces || this.zones.tick !== store.tick) {
      const hubs = store.provinces.flatMap((p, i) => (p.hub > 0 ? [i] : []));
      const order = new Map(hubs.map((h, k) => [h, k + 1]));
      const zone = (i: number) => order.get(store.provinces[i].own?.zone ?? -1) ?? 0;
      const touching = this.geo!.borders.flatMap((b): [number, number][] => (b.q < 0 ? [] : [[zone(b.p), zone(b.q)]]));
      const hues = zoneHues(hubs.length, touching);
      this.zones = {
        provinces: store.provinces,
        tick: store.tick,
        hue: new Map(hubs.map((h, k) => [h, hues[k + 1]])),
      };
    }
    return `hsl(${(this.zones.hue.get(hub) ?? 0).toFixed(1)}, 42%, 72%)`;
  }

  /** Whether a screen point lies more than pad pixels outside the canvas. */
  private offScreen(s: Point, pad: number): boolean {
    return s.x < -pad || s.y < -pad || s.x > this.width + pad || s.y > this.height + pad;
  }

  /** Whether a line lies wholly beyond one side of the screen, so that none of it shows. */
  private lineOff(a: Point, z: Point): boolean {
    const pad = 12; // half the widest line, and its cap
    return (
      (a.x < -pad && z.x < -pad) ||
      (a.y < -pad && z.y < -pad) ||
      (a.x > this.width + pad && z.x > this.width + pad) ||
      (a.y > this.height + pad && z.y > this.height + pad)
    );
  }

  private path(poly: Point[], cam: Camera) {
    const c = this.ctx;
    c.beginPath();
    poly.forEach((p, k) => {
      const s = cam.toScreen(p);
      if (k === 0) c.moveTo(s.x, s.y);
      else c.lineTo(s.x, s.y);
    });
    c.closePath();
  }

  /** Draws one frame. Returns true while something animates and wants another frame soon. */
  draw(store: Store, cam: Camera, hl: Highlight, now: number): boolean {
    const c = this.ctx;
    c.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    c.fillStyle = BACKGROUND;
    c.fillRect(0, 0, this.width, this.height);
    const geo = this.geo;
    const st = this.st;
    if (!geo || !st || store.provinces.length !== geo.cells.length) return false;

    // Patterns are anchored to the map so that they pan with it.
    const anchor = new DOMMatrix().translateSelf(-cam.x * cam.scale, -cam.y * cam.scale);

    // Cells: by mode the controller, terrain or gathering zone, or water; then
    // the terrain pattern; then the fog over land out of sight, lighter outside the political map.
    // Cells are grouped by fill so that a thousand cells take a few dozen fills.
    const fills = new Map<string, Path2D>();
    const patterned = new Map<number, Path2D>();
    const fogged = new Path2D();
    const group = <K>(m: Map<K, Path2D>, k: K) => {
      let p = m.get(k);
      if (!p) m.set(k, (p = new Path2D()));
      return p;
    };
    const margin = 4;
    geo.cells.forEach((poly, i) => {
      if (poly.length === 0) return;
      const pts = poly.map((p) => cam.toScreen(p));
      let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      for (const p of pts) {
        x0 = Math.min(x0, p.x);
        y0 = Math.min(y0, p.y);
        x1 = Math.max(x1, p.x);
        y1 = Math.max(y1, p.y);
      }
      if (x1 < -margin || y1 < -margin || x0 > this.width + margin || y0 > this.height + margin) return;
      const prov = st.provinces[i];
      const terrain = st.terrains[prov.terrain];
      const view = store.provinces[i];
      let color: string;
      if (terrain?.passable === false) color = terrain.key === "sea" ? SEA : WATER;
      else if (hl.mode === "terrain") color = TERRAIN_COLORS[terrain?.key ?? ""] ?? NEUTRAL;
      else if (hl.mode === "economy") {
        const zone = view?.own?.zone ?? -1;
        if (view?.own) color = zone >= 0 ? this.zoneFill(store, zone) : "#8d877c";
        else color = mix(factionColor(view?.controller ?? 0), "#8a8a8a", 0.55);
      }
      else color = fillColor(view?.controller ?? 0);
      const targets = [group(fills, color)];
      if (hl.mode !== "economy" && this.terrainPatterns[prov.terrain]) targets.push(group(patterned, prov.terrain));
      if (store.inFog(i)) targets.push(fogged);
      for (const t of targets) {
        pts.forEach((p, k) => (k === 0 ? t.moveTo(p.x, p.y) : t.lineTo(p.x, p.y)));
        t.closePath();
      }
    });
    for (const [color, path] of fills) {
      c.fillStyle = color;
      c.fill(path);
    }
    for (const [terrain, path] of patterned) {
      const pat = this.terrainPatterns[terrain]!;
      pat.setTransform(anchor);
      c.fillStyle = pat;
      c.fill(path);
    }
    c.fillStyle = hl.mode === "political" ? "rgba(12, 16, 24, 0.42)" : "rgba(12, 16, 24, 0.26)";
    c.fill(fogged);
    if (this.fog) {
      this.fog.setTransform(anchor);
      c.fillStyle = this.fog;
      c.fill(fogged);
    }

    // Rivers lie on borders: the province and coast lines go under them, the
    // zone and front lines over them, so that a front along a river shows.
    const borders = this.borderPaths(store, cam, hl.mode);
    this.strokeFineBorders(borders);
    const net = networkWeights(this.typical * cam.scale);
    this.drawRivers(store, cam, net.river);
    this.strokeStrongBorders(borders);
    if (hl.mode === "economy") this.drawReach(store, cam);
    this.drawRailways(store, cam, hl.mode, net);

    if (hl.hover >= 0 && hl.hover < geo.cells.length) {
      this.path(geo.cells[hl.hover], cam);
      c.fillStyle = "rgba(255, 255, 255, 0.12)";
      c.fill();
    }
    if (hl.province >= 0 && hl.province < geo.cells.length) {
      this.path(geo.cells[hl.province], cam);
      c.strokeStyle = "#fff6c8";
      c.lineWidth = 2.5;
      c.setLineDash([6, 4]);
      c.stroke();
      c.setLineDash([]);
    }

    const battles = this.drawBattles(store, cam, now);
    this.drawMarkers(store, cam, hl.mode);
    const cities = this.namedCities(store, cam);
    const far = this.typical * cam.scale < NAMED_CELL;
    if (!far) this.drawCities(cities);
    this.drawLabels(store, cam, cities.shown);
    this.drawPending(cam, hl.rings);
    this.drawOperations(store, cam, hl);
    this.drawDivisions(store, cam, hl);
    if (hl.mode === "economy") {
      this.drawFacilities(store, cam);
      this.drawWorks(store, cam);
    }
    // From far the divisions lie in heaps that would bury the cities near a border.
    if (far) this.drawCities(cities);
    if (hl.offered.length) this.markCells(cam, [...hl.offered], OFFERED, 0.42, 2.5);
    if (hl.site) this.drawSite(cam, hl.site);
    return battles;
  }

  // ---- Building ----

  /** Where a division stops being supplied: between provinces in and out of reach, and where the next step out of our land leads out of it. */
  private drawReach(store: Store, cam: Camera) {
    const c = this.ctx;
    const edge = new Path2D();
    const reached = (p: number) => (store.provinces[p]?.own?.delivery ?? 0) > 0;
    const passable = (p: number) => this.st!.passable(p);
    for (const b of this.geo!.borders) {
      if (b.q < 0 || !passable(b.p) || !passable(b.q)) continue;
      const [p, q] = [store.provinces[b.p], store.provinces[b.q]];
      if (!p?.own && !q?.own) continue;
      const ends = p?.own && q?.own ? reached(b.p) !== reached(b.q)
        : p?.own ? reached(b.p) && p.own.beyond === 0 : reached(b.q) && q!.own!.beyond === 0;
      if (!ends) continue;
      const a = cam.toScreen(b.a), z = cam.toScreen(b.b);
      if (this.lineOff(a, z)) continue;
      edge.moveTo(a.x, a.y);
      edge.lineTo(z.x, z.y);
    }
    c.save();
    c.lineCap = "round";
    c.strokeStyle = "rgba(255, 255, 255, 0.85)";
    c.lineWidth = 6;
    c.stroke(edge);
    c.strokeStyle = REACH;
    c.lineWidth = 3;
    c.setLineDash([7, 6]);
    c.stroke(edge);
    c.restore();
  }

  /** Railways being built, from one end as far as they have got, and a dial for each other work. */
  private drawWorks(store: Store, cam: Camera) {
    const c = this.ctx;
    const geo = this.geo!;
    const { building } = store;
    const works = [...building.current(), ...building.leftovers()];
    c.save();
    c.lineCap = "round";
    for (const w of works) {
      if (w.kind !== WorkKind.RAIL) continue;
      const a = cam.toScreen(geo.sites[w.province]);
      const z = cam.toScreen(geo.sites[w.other]);
      if (this.lineOff(a, z)) continue;
      const [{ done, total }] = building.jobs([w]);
      const t = total > 0 ? done / total : 0;
      const line = (to: number, color: string, width: number, dash: number[]) => {
        c.beginPath();
        c.moveTo(a.x, a.y);
        c.lineTo(a.x + (z.x - a.x) * to, a.y + (z.y - a.y) * to);
        c.strokeStyle = color;
        c.lineWidth = width;
        c.setLineDash(dash);
        c.stroke();
      };
      const color = w.paused ? "#c8c2b8" : building.byList(w) ? BY_LIST : BUILDING;
      line(1, INK, 5, [2, 7]);
      line(1, color, 3, [2, 7]);
      if (t > 0) {
        line(t, INK, 5, []);
        line(t, color, 3, []);
      }
    }
    c.setLineDash([]);
    // One dial for all works of a kind in a province, on its left. Those of the player and those of the
    // production list stand apart.
    const dials = new Map<number, Map<string, typeof works>>();
    for (const w of works) {
      if (w.kind === WorkKind.RAIL) continue;
      let kinds = dials.get(w.province);
      if (!kinds) dials.set(w.province, (kinds = new Map()));
      const key = `${w.kind}${building.byList(w) ? "+" : ""}`;
      kinds.set(key, [...(kinds.get(key) ?? []), w]);
    }
    for (const [province, kinds] of dials) {
      const cell = geo.spacing[province] * cam.scale;
      const s = cam.toScreen(geo.sites[province]);
      if (cell < 18 || this.offScreen(s, cell)) continue;
      const r = Math.max(4, Math.min(9, cell * 0.09));
      let x = s.x - cell * 0.5 + r + 4;
      const y = s.y - cell * 0.13;
      for (const group of kinds.values()) {
        const [{ kind }] = group;
        const color = building.byList(group[0]) ? BY_LIST : BUILDING;
        const jobs = building.jobs(group);
        const sum = (f: (j: (typeof jobs)[number]) => number) => jobs.reduce((n, j) => n + f(j), 0);
        const t = sum((j) => j.total) > 0 ? sum((j) => j.done) / sum((j) => j.total) : 0;
        c.beginPath();
        c.arc(x, y, r + 1.5, 0, Math.PI * 2);
        c.fillStyle = "#ffffff";
        c.fill();
        c.beginPath();
        c.arc(x, y, r, 0, Math.PI * 2);
        c.fillStyle = group.every((w) => w.paused) ? "#c8c2b8" : color === BY_LIST ? "#bfe6ea" : "#f3d9b4";
        c.fill();
        c.beginPath();
        c.moveTo(x, y);
        c.arc(x, y, r, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * t);
        c.closePath();
        c.fillStyle = color;
        c.fill();
        c.beginPath();
        c.arc(x, y, r, 0, Math.PI * 2);
        c.lineWidth = 2;
        c.strokeStyle = WORK_COLORS[kind] ?? INK;
        c.stroke();
        if (group.length > 1 && r >= 7) {
          c.font = `700 ${Math.round(r * 1.2)}px system-ui, sans-serif`;
          c.textAlign = "center";
          c.textBaseline = "middle";
          c.fillStyle = INK;
          c.fillText(String(group.length), x, y + 0.5);
        }
        x += 2 * r + 5;
      }
    }
    c.restore();
  }

  private drawSite(cam: Camera, site: NonNullable<Highlight["site"]>) {
    const color = site.invalid ? "#ff4d40" : "#ffffff";
    this.markCells(cam, site.cells.filter((p) => p >= 0), color, site.invalid ? 0.44 : 0.3, 2);
    if (site.route.length > 1) {
      const c = this.ctx;
      const line = new Path2D();
      site.route.forEach((p, i) => {
        const s = cam.toScreen(this.geo!.sites[p]);
        if (i) line.lineTo(s.x, s.y);
        else line.moveTo(s.x, s.y);
      });
      c.save();
      c.lineCap = c.lineJoin = "round";
      for (const [width, style] of [[10, INK], [7, color]] as const) {
        c.lineWidth = width;
        c.strokeStyle = style;
        c.stroke(line);
      }
      c.restore();
    } else if (site.route.length) this.markCells(cam, [...site.route], color, 0.3, 2);
  }

  // ---- Army orders ----

  private drawOperations(store: Store, cam: Camera, hl: Highlight) {
    const c = this.ctx;
    for (const army of hl.armies) {
      const selected = army.id === hl.army;
      if (hl.mode === "economy" && !hl.army) continue; // the targets of all would cover the zones
      if (hl.army && !selected && !hl.picked.has(army.id)) continue;
      c.save();
      if (!selected) c.globalAlpha = 0.75;
      if (army.destination !== undefined) {
        this.drawPending(cam, [army.destination, ...army.waypoints]);
        this.drawLegs(cam, [army.destination, ...army.waypoints], armyColor(store, army.id), selected);
      }
      const hidden = selected && hl.stroke && !hl.stroke.invalid ? hl.stroke.index : -1;
      const tint = (i: number) => selected ? (i ? "#e1bfff" : "#ffce67") : armyColor(store, army.id);
      // Draw the current order over queued areas, then draw the numbers above both.
      for (let i = (selected ? army.queue.length : Math.min(1, army.queue.length)) - 1; i >= 0; i--) {
        if (i === hidden) continue;
        const mission = army.queue[i];
        const color = tint(i);
        if (mission.kind === MissionKind.FRONT) {
          this.drawFront(store, cam, mission.borders, color, selected ? 5 : 3, i > 0,
            i ? undefined : army, !i && selected ? unmanned(store, army) : undefined);
        } else {
          if (mission.territory.length) this.markCells(cam, mission.territory, color, 0.1, 0);
          this.markCells(cam, mission.targets, color, i ? 0.2 : 0.34, selected ? 2 : 1, i > 0);
        }
      }
      if (selected) {
        for (const { province, index, offset } of orderMarkers(army.queue, hidden)) {
          this.numberOrder(cam, province, index + 1, tint(index), offset);
        }
      }
      c.restore();
    }
    if (hl.stroke) {
      const { mission, invalid } = hl.stroke;
      if (invalid || !mission) this.markCells(cam, [hl.hover], "#ff4d40", 0.44, 2);
      else if (mission.kind === MissionKind.FRONT) this.drawFront(store, cam, mission.borders, "#ffffff", 3, false);
      else {
        if (mission.territory.length) this.markCells(cam, mission.territory, "#ffffff", 0.12, 0);
        this.markCells(cam, mission.targets, "#ffffff", 0.27, 2);
      }
    }
  }

  /** Dashed lines between the stops of a direct order, and their numbers if it is selected. The route is only found when a leg begins. */
  private drawLegs(cam: Camera, stops: readonly number[], color: string, numbered: boolean, from?: Point) {
    const c = this.ctx;
    const points = stops.map((p) => cam.toScreen(this.geo!.sites[p]));
    if (from) points.unshift(from);
    if (points.length > 1) {
      c.save();
      c.lineCap = "round";
      c.beginPath();
      points.forEach((p, i) => (i ? c.lineTo(p.x, p.y) : c.moveTo(p.x, p.y)));
      c.strokeStyle = "rgba(15, 18, 24, 0.55)";
      c.lineWidth = numbered ? 4 : 3;
      c.stroke();
      c.setLineDash([2, 6]);
      c.strokeStyle = color;
      c.lineWidth = numbered ? 2.5 : 1.5;
      c.stroke();
      c.restore();
    }
    if (numbered && stops.length > 1) {
      const at = new Map<number, number[]>();
      stops.forEach((p, i) => at.set(p, [...(at.get(p) ?? []), i + 1]));
      for (const [p, orders] of at) {
        const { x, y } = cam.toScreen(this.geo!.sites[p]);
        const cell = this.geo!.spacing[p] * cam.scale;
        // Right below the counters, clear of the name.
        orders.forEach((order, i) => this.numberDot({ x: x + Math.min(34, cell * 0.3) - i * 24, y: y + Math.min(34, cell * 0.33) }, order, color));
      }
    }
  }

  private numberOrder(cam: Camera, p: number, order: number, color: string, offset: number) {
    const s = cam.toScreen(this.geo!.sites[p]);
    this.numberDot({ x: s.x + offset, y: s.y - Math.min(34, this.geo!.spacing[p] * cam.scale * 0.29) }, order, color);
  }

  private numberDot(s: Point, order: number, color: string) {
    if (this.offScreen(s, 40)) return;
    const { y } = s;
    const c = this.ctx;
    c.save();
    c.beginPath();
    c.arc(s.x, y, 10, 0, Math.PI * 2);
    c.fillStyle = INK;
    c.fill();
    c.strokeStyle = color;
    c.lineWidth = 2;
    c.stroke();
    c.fillStyle = color;
    c.font = "bold 12px system-ui, sans-serif";
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.fillText(String(order), s.x, y);
    c.restore();
  }

  private markCells(cam: Camera, cells: number[], color: string, alpha: number, width: number, dashed = false) {
    const c = this.ctx;
    const geo = this.geo!;
    const path = new Path2D();
    for (const p of cells) {
      if (!geo.cells[p]?.length) continue;
      geo.cells[p].forEach((v, i) => {
        const s = cam.toScreen(v);
        if (i === 0) path.moveTo(s.x, s.y);
        else path.lineTo(s.x, s.y);
      });
      path.closePath();
    }
    c.save();
    c.fillStyle = color;
    c.globalAlpha *= alpha;
    c.fill(path);
    c.restore();
    if (!width) return;
    c.save();
    c.lineJoin = "round";
    if (dashed) c.setLineDash([5, 4]);
    c.strokeStyle = color;
    c.lineWidth = width;
    c.stroke(path);
    c.restore();
  }

  /** Draw only the mission's friendly-hostile edges. Corps colours show the
   * field army's actual allocation. Dots mark positions without troops. */
  private drawFront(
    store: Store, cam: Camera, borders: Mission["borders"], color: string, width: number, dashed: boolean,
    army?: Army, empty?: Set<number>,
  ) {
    const sectors = new Map(army?.sectors.map(({ province, corps }) => [province, corps]));
    const pins = new Set(army?.pins.map((pin) => pin.province));
    const paths = new Map<string, Path2D>();
    const vacant = new Path2D();
    const pinned = new Path2D();
    for (const { friendly, hostile } of borders) {
      const key = edgeKey(friendly, hostile, this.geo!.cells.length);
      const corps = sectors.get(friendly);
      const tint = army?.field && corps ? armyColor(store, corps) : color;
      let path = paths.get(tint);
      if (!path) paths.set(tint, (path = new Path2D()));
      for (const b of this.segments.get(key) ?? []) {
        const a = cam.toScreen(b.a), z = cam.toScreen(b.b);
        if (this.lineOff(a, z)) continue;
        path.moveTo(a.x, a.y);
        path.lineTo(z.x, z.y);
        if (empty?.has(friendly)) {
          vacant.moveTo(a.x, a.y);
          vacant.lineTo(z.x, z.y);
        }
        if (pins.has(friendly)) pinned.rect((a.x + z.x) / 2 - 3, (a.y + z.y) / 2 - 3, 6, 6);
      }
    }
    const c = this.ctx;
    c.save();
    c.lineCap = "round";
    if (dashed) c.setLineDash([5, 6]);
    for (const [tint, path] of paths) {
      c.strokeStyle = INK;
      c.lineWidth = width + 2.5;
      c.stroke(path);
      c.strokeStyle = tint;
      c.lineWidth = width;
      c.stroke(path);
    }
    if (empty?.size) {
      c.setLineDash([1, 5]);
      c.lineWidth = 2;
      c.strokeStyle = INK;
      c.stroke(vacant);
    }
    if (pins.size) {
      c.setLineDash([]);
      c.lineWidth = 2;
      c.strokeStyle = INK;
      c.stroke(pinned);
      c.fillStyle = "#ffffff";
      c.fill(pinned);
    }
    c.restore();
  }

  private drawPending(cam: Camera, provinces: Iterable<number>) {
    const c = this.ctx;
    const geo = this.geo!;
    for (const id of provinces) {
      if (id < 0 || id >= geo.sites.length) continue;
      const s = cam.toScreen(geo.sites[id]);
      const r = Math.max(10, Math.min(26, geo.spacing[id] * cam.scale * 0.16));
      c.beginPath();
      c.arc(s.x, s.y, r, 0, Math.PI * 2);
      c.lineWidth = 4;
      c.strokeStyle = "rgba(15, 18, 24, 0.5)";
      c.stroke();
      c.setLineDash([5, 4]);
      c.lineWidth = 2;
      c.strokeStyle = "#fff6c8";
      c.stroke();
      c.setLineDash([]);
    }
  }

  /** The counter of a division as drawn in the last frame. */
  boxOf(division: number): { x: number; y: number; w: number; h: number } | null {
    const b = this.boxes.find((x) => "division" in x.hit && x.hit.division === division);
    return b ? { x: b.x, y: b.y, w: b.w, h: b.h } : null;
  }

  /** The counter or "+N" box under a screen point, if any. */
  hit(p: Point): Hit | null {
    for (let k = this.boxes.length - 1; k >= 0; k--) {
      const b = this.boxes[k];
      if (p.x >= b.x && p.x <= b.x + b.w && p.y >= b.y && p.y <= b.y + b.h) return b.hit;
    }
    return null;
  }

  /** Blinking outline and crossed swords on visible provinces in battle. Returns whether any. */
  private drawBattles(store: Store, cam: Camera, now: number): boolean {
    const c = this.ctx;
    const geo = this.geo!;
    const on = Math.floor(now / BLINK_MS) % 2 === 0;
    let any = false;
    store.provinces.forEach((p, i) => {
      if (!p.visible || !p.inBattle) return;
      any = true;
      this.path(geo.cells[i], cam);
      c.lineJoin = "round";
      c.strokeStyle = on ? "#ff4632" : "rgba(150, 20, 10, 0.85)";
      c.lineWidth = on ? 4 : 2.5;
      c.stroke();
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      drawSwords(c, s.x + cell * 0.33, s.y - cell * 0.3, Math.max(7, Math.min(13, cell * 0.08)), on);
    });
    return any;
  }

  /** Counter size for a province cell of the given size in pixels. */
  private counterSize(cell: number): { w: number; h: number; gap: number } {
    const w = Math.round(Math.max(26, Math.min(46, cell * 0.3)));
    return { w, h: Math.round(w * 0.74), gap: 4 };
  }

  private drawDivisions(store: Store, cam: Camera, hl: Highlight) {
    const geo = this.geo!;
    const st = this.st!;
    this.boxes = [];

    // Group by province; own divisions first, so that they are the last to be folded away.
    const by = new Map<number, Division[]>();
    for (const d of store.divisions) {
      if (d.province < 0 || d.province >= geo.sites.length) continue;
      let list = by.get(d.province);
      if (!list) by.set(d.province, (list = []));
      list.push(d);
    }

    // Where each shown counter goes, before drawing anything, so that paths go under counters.
    const placed: PlacedCounter[] = [];
    const folded: { province: number; x: number; y: number; w: number; h: number; n: number; selected: boolean }[] = [];
    const entries: { from: number; to: number; row: Rect }[] = [];
    const fights: { x: number; from: number; to: number }[] = [];
    const segments = st.geometry ? this.segments : undefined;
    for (const [prov, list] of by) {
      list.sort((a, b) => Number(b.own) - Number(a.own) || a.enteredFrom - b.enteredFrom || a.id - b.id);
      const cell = geo.spacing[prov] * cam.scale;
      const { w, h, gap } = this.counterSize(cell);
      const fit = Math.floor((cell * 0.92 + gap) / (w + gap));
      const site = geo.sites[prov];
      const s = cam.toScreen(site);
      // While they fight, those that came in stand apart from the province's own, on the side
      // they came from. One that retreats stays with its side.
      const owner = store.provinces[prov]?.controller;
      const attackers = list.filter((d) => d.faction !== owner);
      const defenders = list.filter((d) => d.faction === owner);
      const ways = attackers.filter((d) => d.enteredFrom >= 0).map((d) => {
        const { crossing } = movementRoute(geo.sites, d.enteredFrom, [prov], segments);
        return (crossing ?? geo.sites[d.enteredFrom]).y - site.y;
      });
      const at = battleRows(h, FIGHT_GAP, ways);
      const rows = list.some((d) => store.attacks(d)) && defenders.length
        ? [{ list: defenders, dy: at.defend }, { list: attackers, dy: at.attack }]
        : [{ list, dy: 0 }];
      if (rows.length > 1) fights.push({ x: s.x, from: s.y + Math.sign(at.attack) * FIGHT_GAP / 2, to: s.y - Math.sign(at.attack) * FIGHT_GAP / 2 });
      for (const { list, dy } of rows) {
        const shown = list.slice(0, shownCounters(list.length, fit));
        const items = shown.length + (shown.length < list.length ? 1 : 0);
        let x = s.x - (items * w + (items - 1) * gap) / 2;
        const y = s.y - h / 2 + dy;
        for (const d of shown) {
          let ox = 0;
          let oy = 0;
          const route = d.own && d.path.length ? movementRoute(geo.sites, prov, d.path, segments) : undefined;
          const r = progressRatio(st, d);
          if (r > 0) {
            const t = cam.toScreen(towards(site, geo.sites[d.path[0]], r, route?.crossing));
            ox = t.x - s.x;
            oy = t.y - s.y;
          }
          placed.push({ d, x: x + ox, y: y + oy, w, h, route });
          if (store.attacks(d) && d.enteredFrom >= 0 && r === 0) {
            // One arrow for all that came in the same way. One on its way out has none.
            const entry = entries.at(-1);
            if (entry?.to === prov && entry.from === d.enteredFrom) entry.row.x1 = x + w;
            else entries.push({ from: d.enteredFrom, to: prov, row: { x0: x, y0: y, x1: x + w, y1: y + h } });
          }
          x += w + gap;
        }
        if (items > shown.length) {
          const rest = list.slice(shown.length);
          folded.push({ province: prov, x, y, w, h, n: rest.length, selected: rest.some((d) => hl.selected.has(d.id)) });
        }
      }
    }

    // The selected army's divisions: a thin line to the post they were given, when they are not there.
    const members = new Set(hl.armies.filter((a) => a.id === hl.army || (hl.army && a.parent === hl.army) || hl.picked.has(a.id)).map((a) => a.id));
    if (hl.army) for (const p of placed) if (p.d.own && members.has(p.d.army)) this.drawPost(store, cam, p);
    for (const p of placed) if (p.route) this.drawPath(cam, p, hl.selected.has(p.d.id));
    // What is queued after the path, with the numbers of the selected divisions' stops.
    const numbered = new Set<string>();
    for (const p of placed) {
      if (!p.d.own) continue;
      const stops = stopsOf(store, p.d, hl.pending);
      const selected = hl.selected.has(p.d.id);
      const key = stops.join(",");
      const known = !!p.route && stops[0] === p.d.path.at(-1);
      const from = known || stops[0] === p.d.province ? undefined : { x: p.x + p.w / 2, y: p.y + p.h / 2 };
      if (stops.length > 1 || (from && stops.length)) {
        this.drawLegs(cam, stops, selected ? "#fff6c8" : "rgba(255, 255, 255, 0.7)", selected && !numbered.has(key), from);
        if (selected) numbered.add(key);
      }
    }
    for (const e of entries) this.drawEntry(cam, e.from, e.to, e.row);
    for (const f of fights) this.drawClash(f.x, f.from, f.to);
    const draw = (p: PlacedCounter) => {
      if (p.d.own && members.has(p.d.army)) this.drawArmyMark(p.x, p.y, p.w, p.h, armyColor(store, p.d.army));
      this.drawCounter(p.d, p.x, p.y, p.w, p.h, hl.selected.has(p.d.id));
      this.boxes.push({ x: p.x, y: p.y, w: p.w, h: p.h, hit: { division: p.d.id } });
    };
    for (const p of placed) if (!hl.selected.has(p.d.id)) draw(p);
    for (const f of folded) {
      this.drawFolded(f.x, f.y, f.w, f.h, f.n, f.selected);
      this.boxes.push({ x: f.x, y: f.y, w: f.w, h: f.h, hit: { overflow: f.province } });
    }
    // Far out the provinces overlap: the selected ones stay in sight, and under the pointer.
    for (const p of placed) if (hl.selected.has(p.d.id)) draw(p);
  }

  /** A frame in the army's colour behind the counters of the selected army. */
  private drawArmyMark(x: number, y: number, w: number, h: number, color: string) {
    const c = this.ctx;
    c.fillStyle = color;
    roundRect(c, x - 3, y - 3, w + 6, h + 6, 5);
    c.fill();
  }

  /** From a division of the selected army to its post, if it is not there. */
  private drawPost(store: Store, cam: Camera, p: PlacedCounter) {
    const geo = this.geo!;
    if (p.d.post < 0 || p.d.post === p.d.province || p.d.post >= geo.sites.length) return;
    const c = this.ctx;
    const to = cam.toScreen(geo.sites[p.d.post]);
    c.strokeStyle = armyColor(store, p.d.army);
    c.lineWidth = 1.5;
    c.setLineDash([2, 3]);
    if (p.route?.crossing && p.d.path.at(-1) === p.d.post) {
      c.stroke(this.routeLine(cam, p));
    } else {
      c.beginPath();
      c.moveTo(p.x + p.w / 2, p.y + p.h / 2);
      c.lineTo(to.x, to.y);
      c.stroke();
    }
    c.setLineDash([]);
    c.beginPath();
    c.arc(to.x, to.y, 4, 0, Math.PI * 2);
    c.lineWidth = 1.5;
    c.stroke();
  }

  private routeLine(cam: Camera, p: PlacedCounter) {
    const line = new Path2D();
    line.moveTo(p.x + p.w / 2, p.y + p.h / 2);
    for (const point of p.route!.points) {
      const q = cam.toScreen(point);
      line.lineTo(q.x, q.y);
    }
    return line;
  }

  /** Remaining route from the counter to its destination. */
  private drawPath(cam: Camera, p: PlacedCounter, selected: boolean) {
    const c = this.ctx;
    const line = this.routeLine(cam, p);
    c.lineCap = "round";
    c.lineJoin = "round";
    c.strokeStyle = "rgba(15, 18, 24, 0.55)";
    c.lineWidth = selected ? 5 : 4;
    c.stroke(line);
    c.strokeStyle = p.d.retreating || p.d.halt !== Halt.UNSPECIFIED ? "rgba(255, 255, 255, 0.6)" : selected ? "#fff6c8" : "rgba(255, 255, 255, 0.85)";
    c.lineWidth = selected ? 2.5 : 1.75;
    c.setLineDash([7, 5]);
    c.stroke(line);
    c.setLineDash([]);
    const end = cam.toScreen(p.route!.points.at(-1)!);
    c.beginPath();
    c.arc(end.x, end.y, selected ? 6 : 5, 0, Math.PI * 2);
    c.fillStyle = factionColor(p.d.faction);
    c.fill();
    c.lineWidth = 2;
    c.strokeStyle = "#ffffff";
    c.stroke();
  }

  /** Arrow across the border own attackers came in by, up to their counters. */
  private drawEntry(cam: Camera, from: number, to: number, row: Rect) {
    const geo = this.geo!;
    const home = cam.toScreen(geo.sites[from]);
    const { crossing } = movementRoute(geo.sites, from, [to], this.st!.geometry ? this.segments : undefined);
    const middle = { x: (geo.sites[from].x + geo.sites[to].x) / 2, y: (geo.sites[from].y + geo.sites[to].y) / 2 };
    const border = cam.toScreen(crossing ?? middle);
    // It starts a little before the border and ends at the nearest edge of the row.
    const back = Math.hypot(home.x - border.x, home.y - border.y) || 1;
    const lead = Math.min(16, back / 3);
    const start = { x: border.x + ((home.x - border.x) / back) * lead, y: border.y + ((home.y - border.y) / back) * lead };
    const tip = {
      x: Math.max(row.x0 - 2, Math.min(row.x1 + 2, start.x)),
      y: Math.max(row.y0 - 2, Math.min(row.y1 + 2, start.y)),
    };
    const len = Math.hypot(tip.x - start.x, tip.y - start.y);
    if (len < 4) return; // the counters already stand at the border
    this.drawArrow(start, tip, Math.min(len, 12), 5);
  }

  /** The arrowhead between the two rows of a battle. It points at the defenders. */
  private drawClash(x: number, from: number, to: number) {
    this.drawArrow({ x, y: from }, { x, y: to }, Math.abs(to - from) - 2, 0);
  }

  /** A red arrow with an ink outline. Without a width it is the head alone. */
  private drawArrow(start: Point, tip: Point, head: number, width: number) {
    const c = this.ctx;
    const len = Math.hypot(tip.x - start.x, tip.y - start.y);
    const ux = (tip.x - start.x) / len;
    const uy = (tip.y - start.y) / len;
    const neck = { x: tip.x - ux * head, y: tip.y - uy * head };
    const shaft = new Path2D();
    shaft.moveTo(start.x, start.y);
    shaft.lineTo(neck.x, neck.y);
    const point = new Path2D();
    point.moveTo(tip.x, tip.y);
    point.lineTo(neck.x - uy * head * 0.7, neck.y + ux * head * 0.7);
    point.lineTo(neck.x + uy * head * 0.7, neck.y - ux * head * 0.7);
    point.closePath();
    c.save();
    c.lineCap = "round";
    c.lineJoin = "round";
    c.strokeStyle = INK;
    c.lineWidth = width + 3;
    if (width) c.stroke(shaft);
    c.lineWidth = 3;
    c.stroke(point);
    c.strokeStyle = "#e8392b";
    c.lineWidth = width;
    if (width) c.stroke(shaft);
    c.fillStyle = "#e8392b";
    c.fill(point);
    c.restore();
  }

  private drawCounter(d: Division, x: number, y: number, w: number, h: number, selected: boolean) {
    const c = this.ctx;
    const st = this.st!;
    const type = st.unitTypes[d.type];
    const color = factionColor(d.faction);
    c.save();
    // A retreating division is drawn see-through.
    c.globalAlpha = d.retreating ? 0.45 : 1;
    if (selected) {
      c.fillStyle = "#fff6c8";
      roundRect(c, x - 4, y - 4, w + 8, h + 8, 6);
      c.fill();
    }
    c.shadowColor = "rgba(0, 0, 0, 0.45)";
    c.shadowBlur = 4;
    c.shadowOffsetY = 1;
    c.fillStyle = "#f4f1e9";
    roundRect(c, x, y, w, h, 3);
    c.fill();
    c.shadowColor = "transparent";
    c.lineWidth = 2.5;
    c.strokeStyle = color;
    c.stroke();

    // Unit type letter.
    const letter = (type?.name || type?.key || "?").charAt(0).toUpperCase();
    const pad = 3;
    const barH = Math.max(2, Math.round(h * 0.1));
    const textH = h - 2 * pad - 2 * barH - 2;
    c.fillStyle = color;
    c.font = `700 ${Math.round(textH * 0.9)}px system-ui, "Malgun Gothic", sans-serif`;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.fillText(letter, x + w / 2, y + pad + textH / 2 + 1);

    // Strength and organization bars.
    const bw = w - 2 * pad;
    const by1 = y + h - pad - 2 * barH - 1;
    const by2 = y + h - pad - barH;
    const ratio = (v: number, max: number | undefined) => (max && max > 0 ? Math.max(0, Math.min(1, v / max)) : 0);
    c.fillStyle = "#cbc4b4";
    c.fillRect(x + pad, by1, bw, barH);
    c.fillRect(x + pad, by2, bw, barH);
    c.fillStyle = "#3d9a46";
    c.fillRect(x + pad, by1, bw * ratio(d.strength, type?.maxStrength), barH);
    c.fillStyle = "#d9a21f";
    c.fillRect(x + pad, by2, bw * ratio(d.org, type?.maxOrg), barH);
    c.restore();
  }

  /** `selected` is for one of those folded away. */
  private drawFolded(x: number, y: number, w: number, h: number, n: number, selected: boolean) {
    const c = this.ctx;
    c.fillStyle = "rgba(30, 34, 40, 0.88)";
    roundRect(c, x, y, w, h, 3);
    c.fill();
    c.lineWidth = selected ? 3 : 1.5;
    c.strokeStyle = selected ? "#fff6c8" : "#e8ecf0";
    c.stroke();
    c.fillStyle = "#ffffff";
    c.font = `700 ${Math.round(h * 0.42)}px system-ui, "Malgun Gothic", sans-serif`;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.fillText(`+${n}`, x + w / 2, y + h / 2 + 1);
  }

  private borderPaths(store: Store, cam: Camera, mode: MapMode): { thin: Path2D; zone: Path2D; coast: Path2D; thick: Path2D } {
    const geo = this.geo!;
    const st = this.st!;
    const holder = (p: number) => store.provinces[p]?.controller;
    const thin = new Path2D();
    const zone = new Path2D();
    const coast = new Path2D();
    const thick = new Path2D();
    const zoneOf = (i: number) => store.provinces[i]?.own?.zone;
    const passable = (i: number) => st.terrains[st.provinces[i].terrain]?.passable !== false;
    for (const b of geo.borders) {
      const a = cam.toScreen(b.a);
      const z = cam.toScreen(b.b);
      if (this.lineOff(a, z)) continue;
      let target: Path2D;
      if (b.q < 0) {
        if (!passable(b.p)) continue; // the open sea at the edge of the map
        target = coast;
      } else if (passable(b.p) !== passable(b.q)) target = coast;
      else if (!passable(b.p)) {
        // Between two water cells: only a lake shore against the sea shows.
        if (st.terrains[st.provinces[b.p].terrain]?.key === st.terrains[st.provinces[b.q].terrain]?.key) continue;
        target = coast;
      } else if (holder(b.p) !== holder(b.q)) target = thick;
      else if (mode === "economy" && zoneOf(b.p) !== zoneOf(b.q)) target = zone;
      else target = thin;
      target.moveTo(a.x, a.y);
      target.lineTo(z.x, z.y);
    }
    return { thin, zone, coast, thick };
  }

  private strokeFineBorders(b: { thin: Path2D; coast: Path2D }) {
    const c = this.ctx;
    c.lineCap = "round";
    c.strokeStyle = "rgba(20, 20, 25, 0.22)";
    c.lineWidth = 1;
    c.stroke(b.thin);
    c.strokeStyle = "rgba(25, 45, 70, 0.7)";
    c.lineWidth = 1.5;
    c.stroke(b.coast);
  }

  private strokeStrongBorders(b: { zone: Path2D; thick: Path2D }) {
    const c = this.ctx;
    c.lineCap = "round";
    c.strokeStyle = "rgba(20, 20, 25, 0.6)";
    c.lineWidth = ZONE_WIDTH;
    c.stroke(b.zone);
    c.strokeStyle = INK;
    c.lineWidth = FRONT_WIDTH;
    c.stroke(b.thick);
  }

  /**
   * Rivers run along the borders of the two provinces they separate, under
   * the line that marks the border. Along the front that line is heavy, so the
   * river is wide enough to leave a blue band on either side of it, and a large
   * river still wider than a small one: the front is where an attack crosses it.
   */
  private drawRivers(store: Store, cam: Camera, w: number) {
    const c = this.ctx;
    const geo = this.geo!;
    const st = this.st!;
    const pair = () => [new Path2D(), new Path2D()]; // small, large
    const plain = pair();
    const underFront = pair();
    for (const b of geo.borders) {
      if (b.q < 0) continue;
      const river = st.edge(b.p, b.q)?.river ?? RIVER_NONE;
      if (river === RIVER_NONE) continue;
      const a = cam.toScreen(b.a);
      const z = cam.toScreen(b.b);
      if (this.lineOff(a, z)) continue;
      const front = store.provinces[b.p]?.controller !== store.provinces[b.q]?.controller;
      const path = (front ? underFront : plain)[river === RIVER_LARGE ? 1 : 0];
      path.moveTo(a.x, a.y);
      path.lineTo(z.x, z.y);
    }
    c.lineCap = "round";
    c.strokeStyle = RIVER;
    const stroke = ([small, large]: Path2D[], atLeast: number, atLeastLarge: number) => {
      c.lineWidth = Math.max(w, atLeast);
      c.stroke(small);
      c.lineWidth = Math.max(w * 1.8, atLeastLarge);
      c.stroke(large);
    };
    stroke(plain, 0, 0);
    stroke(underFront, FRONT_WIDTH + 3, FRONT_WIDTH + 6);
  }

  /** Railways join the centres of the provinces they connect. */
  private drawRailways(store: Store, cam: Camera, mode: MapMode, net: { zoom: number; sleepers: boolean }) {
    const c = this.ctx;
    const geo = this.geo!;
    const zoom = net.zoom;
    const economy = mode === "economy";
    // By colour, width and dash: a thousand railways take a few strokes.
    const groups = new Map<string, { path: Path2D; color: string; width: number; cut: boolean }>();
    const arrows: { at: Point; angle: number; color: string }[] = [];
    const all = new Path2D();
    for (const rail of store.rails) {
      const a = cam.toScreen(geo.sites[rail.a]);
      const z = cam.toScreen(geo.sites[rail.b]);
      if (this.lineOff(a, z)) continue;
      const state = economy ? store.railState(rail) : undefined;
      if (rail.level === 0) continue; // drawn with the works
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
    for (const g of groups.values()) {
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
    if (this.typical * cam.scale >= 30) {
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
   * What the economy map shows of hubs and factories, over the counters: how
   * full each of the player's hubs is, and which ones a battle has stopped.
   * Other factions' hubs show only that they are there, like on every map.
   */
  private drawFacilities(store: Store, cam: Camera) {
    const c = this.ctx;
    const geo = this.geo!;
    const storage = this.st!.economy.hubStorage;
    store.provinces.forEach((p, i) => {
      if (p.hub <= 0 && p.factory <= 0) return;
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell + 32)) return;
      const halted = p.inBattle;
      const { top, h, middle } = facilityRow(cell, halted);
      const y = s.y + top;
      const stock = p.hub > 0 && !!p.own;
      const { bar, factory, dot } = facilityLayout(cell, stock, p.factory);
      if (dot) {
        c.fillStyle = halted ? "#b9b2a6" : FACTORY;
        c.strokeStyle = "#ffffff";
        c.lineWidth = 1;
        c.beginPath();
        c.rect(s.x + dot.x - dot.r, s.y + middle + dot.y - dot.r, 2 * dot.r, 2 * dot.r);
        c.fill();
        c.stroke();
      }
      if (factory) this.drawFactory(s.x + factory.x, s.y + middle, factory, p.factory, halted);
      if (!bar) return;
      const [x, w] = [s.x + bar.left, bar.right - bar.left];
      const most = storage[p.hub - 1] ?? 0;
      const share = most > 0 ? Math.max(0, Math.min(1, p.own!.stock / most)) : 0;
      c.fillStyle = "#14181d";
      c.fillRect(x - 1.5, y - 1.5, w + 3, h + 3);
      // A hub below a tenth is orange all over: a sliver of it would not show.
      const low = !halted && share < 0.1;
      c.fillStyle = low ? "#e2571e" : "#59616b";
      c.fillRect(x, y, w, h);
      c.fillStyle = halted ? "#9aa3ad" : "#f0c14b";
      if (!low) c.fillRect(x, y, w * share, h);
      if (halted) {
        c.strokeStyle = RAIL_COLORS.cut;
        c.lineWidth = 2.5;
        const out = BAR_FRAME - c.lineWidth / 2;
        c.strokeRect(x - out, y - out, w + 2 * out, h + 2 * out);
      }
      if (cell < NUMBER_CELL) return;
      const text = `${whole(p.own!.stock)} / ${whole(most)}`;
      c.font = `700 ${Math.round(Math.max(10, Math.min(13, cell * 0.13)))}px system-ui, "Malgun Gothic", sans-serif`;
      // Only where a full hub's numbers fit: they would cover the names next to it.
      if (c.measureText(`${whole(most)} / ${whole(most)}`).width > cell * 1.2) return;
      c.textAlign = "center";
      c.textBaseline = "top";
      c.lineJoin = "round";
      c.lineWidth = 3;
      c.strokeStyle = "rgba(255, 255, 255, 0.9)";
      c.strokeText(text, s.x, y + h + 3);
      c.fillStyle = halted ? RAIL_COLORS.cut : INK;
      c.fillText(text, s.x, y + h + 3);
    });
  }

  /** A factory: a wall under a saw-tooth roof, with its level. Pale while a battle has stopped it. */
  private drawFactory(x: number, y: number, at: { r: number; font: number; numbered: boolean }, level: number, halted: boolean) {
    const c = this.ctx;
    const { r, font, numbered } = at;
    c.beginPath();
    c.moveTo(x - r, y + r);
    c.lineTo(x - r, y - r * 0.8);
    c.lineTo(x, y);
    c.lineTo(x, y - r * 0.8);
    c.lineTo(x + r, y);
    c.lineTo(x + r, y + r);
    c.closePath();
    c.fillStyle = halted ? "#b9b2a6" : FACTORY;
    c.fill();
    c.lineWidth = 2 * ICON_LINE;
    c.strokeStyle = "#ffffff";
    c.stroke();
    if (!numbered) return; // on small cells it would run into the next one
    c.font = `700 ${font}px system-ui, "Malgun Gothic", sans-serif`;
    c.textAlign = "left";
    c.textBaseline = "middle";
    c.lineJoin = "round";
    c.lineWidth = 2 * HALO;
    c.strokeStyle = "rgba(255, 255, 255, 0.85)";
    c.strokeText(String(level), x + r + NUMBER_GAP, y);
    c.fillStyle = INK;
    c.fillText(String(level), x + r + NUMBER_GAP, y);
  }

  /** Supply hubs, below the counters. */
  private drawMarkers(store: Store, cam: Camera, mode: MapMode) {
    const c = this.ctx;
    const geo = this.geo!;
    const economy = mode === "economy";
    store.provinces.forEach((view, i) => {
      // The economy map draws the player's own hubs itself, with what they hold.
      if (view.hub <= 0 || (economy && view.own)) return;
      const cell = geo.spacing[i] * cam.scale;
      if (cell < 24 && !economy) return;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell + 32)) return; // markers reach about a cell from the site
      const r = Math.max(3, Math.min(6, cell * 0.05));
      const at = hubMarker(cell, economy ? view.factory : 0, view.inBattle, r);
      const [x, y] = [s.x + at.x, s.y + at.y];
      c.beginPath();
      c.moveTo(x, y - r);
      c.lineTo(x + r, y);
      c.lineTo(x, y + r);
      c.lineTo(x - r, y);
      c.closePath();
      c.fillStyle = "#2f6f4f";
      c.fill();
      c.lineWidth = 1;
      c.strokeStyle = "#ffffff";
      c.stroke();
    });
  }

  /** How wide a text is in a font. Names are measured once, not on every frame. */
  private widthOf(text: string, font: string): number {
    const key = `${font}|${text}`;
    let w = this.widths.get(key);
    if (w === undefined) {
      this.ctx.font = font;
      this.widths.set(key, (w = this.ctx.measureText(text).width));
    }
    return w;
  }

  /** The largest cities, and where their names go. They show at every zoom, to read the map by. */
  private namedCities(store: Store, cam: Camera): { shown: CityName[]; font: string } {
    const geo = this.geo!;
    const st = this.st!;
    const cell = this.typical * cam.scale;
    const size = Math.round(Math.min(16, Math.max(12, cell / 8)));
    const font = `700 ${size}px system-ui, "Malgun Gothic", sans-serif`;
    // The zoom out goes to a quarter of the whole map.
    const closer = cam.scale / (4 * cam.minScale);
    const cities = store.provinces.flatMap((view, id): CityName[] => {
      const name = st.provinces[id].name;
      if (view.factory <= 0 || !name) return [];
      const s = cam.toScreen(geo.sites[id]);
      const off = Math.max(size, geo.spacing[id] * cam.scale * 0.3);
      const [w, h] = [this.widthOf(name, font) + 8, size + 4];
      // With the whole map in a corner of the screen, the great cities stand within a name of each
      // other: they go around each other rather than leave the room to small ones.
      const others = closer < 0.9 ? [{ x: s.x, y: s.y + off }, { x: s.x + w / 2, y: s.y }, { x: s.x - w / 2, y: s.y }] : [];
      return [{ id, level: view.factory, x: s.x, y: s.y - off, w, h, others }];
    });
    // As many to a screen at every zoom, and fewer on a map smaller than the screen.
    const most = Math.ceil(CITIES * Math.max(0.5, closer, closer ** 2));
    return { font, shown: shownCities(cities, most, CITY_GAP * Math.min(1, closer ** 2)) };
  }

  private drawCities({ shown, font }: { shown: readonly CityName[]; font: string }) {
    const c = this.ctx;
    const st = this.st!;
    c.font = font;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.lineJoin = "round";
    c.lineWidth = 3.5;
    for (const { id, x, y, w } of shown) {
      if (this.offScreen({ x, y }, w)) continue;
      c.strokeStyle = "rgba(255, 255, 255, 0.85)";
      c.strokeText(st.provinces[id].name, x, y);
      c.fillStyle = INK;
      c.fillText(st.provinces[id].name, x, y);
    }
  }

  /** The names of provinces where there is room, around those of the cities. */
  private drawLabels(store: Store, cam: Camera, cities: readonly CityName[]) {
    const c = this.ctx;
    const geo = this.geo!;
    const st = this.st!;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.lineJoin = "round";
    const named = new Set(cities.map((city) => city.id));
    st.provinces.forEach((prov, i) => {
      const cell = geo.spacing[i] * cam.scale;
      const passable = st.terrains[prov.terrain]?.passable !== false;
      if (!passable && !this.waterLabels.has(i)) return;
      const label = prov.name || (passable ? prov.key : "");
      if (cell < NAMED_CELL || !label) return;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell)) return; // a label is at most a cell wide
      const y = s.y - cell * 0.3;
      const size = Math.round(Math.min(15, Math.max(10, cell / 9)));
      c.font = `600 ${size}px system-ui, "Malgun Gothic", sans-serif`;
      const name = label;
      const w = c.measureText(name).width;
      if (!named.has(i)) {
        if (w > cell * 0.95) return; // too crowded at this zoom
        if (cities.some((city) => overlap({ x: s.x, y, w, h: size }, city))) return;
        c.lineWidth = 3;
        c.strokeStyle = "rgba(255, 255, 255, 0.75)";
        c.strokeText(name, s.x, y);
        c.fillStyle = store.inFog(i) ? "#2a2d33" : INK;
        c.fillText(name, s.x, y);
      }
      // Terrain without a pattern is named in small letters instead.
      const t = st.terrains[prov.terrain];
      if (t && !(t.key in TERRAIN_PATTERNS) && cell >= 70) {
        c.font = `${Math.max(9, size - 3)}px system-ui, "Malgun Gothic", sans-serif`;
        c.fillStyle = "rgba(30, 30, 30, 0.55)";
        c.fillText(t.name || t.key, s.x, y + size);
      }
    });
  }
}

function roundRect(c: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  c.beginPath();
  c.roundRect(x, y, w, h, r);
}

function drawSwords(c: CanvasRenderingContext2D, x: number, y: number, r: number, on: boolean) {
  c.beginPath();
  c.arc(x, y, r + 4, 0, Math.PI * 2);
  c.fillStyle = on ? "#e8392b" : "#8f1d14";
  c.fill();
  c.lineWidth = 1.5;
  c.strokeStyle = INK;
  c.stroke();
  c.strokeStyle = "#ffffff";
  c.lineCap = "round";
  for (const sgn of [1, -1]) {
    c.lineWidth = 2;
    c.beginPath();
    c.moveTo(x - sgn * r * 0.75, y + r * 0.75);
    c.lineTo(x + sgn * r * 0.75, y - r * 0.75);
    c.stroke();
    // Cross guard.
    c.lineWidth = 1.5;
    c.beginPath();
    const gx = x - sgn * r * 0.35;
    const gy = y + r * 0.35;
    c.moveTo(gx - r * 0.3, gy - sgn * r * 0.3);
    c.lineTo(gx + r * 0.3, gy + sgn * r * 0.3);
    c.stroke();
  }
}
