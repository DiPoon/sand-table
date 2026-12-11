// Draws the map on a Canvas 2D context from the store, the geometry and the
// camera. Everything is drawn in screen pixels so that lines and text keep
// their size at any zoom.

import {
  type Camera,
  type LabelBox,
  type MapGeometry,
  type Point,
  placeLabels,
  progressRatio,
  shownCounters,
  towards,
  networkWeights,
  stateHues,
  waterLabelCells,
} from "./geometry";
import type { Lines, Tool } from "./ops";
import { S } from "./strings";
import { type Division, RIVER_LARGE, RIVER_NONE, type StaticInfo, type Store } from "./store";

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
export type MapMode = "political" | "terrain" | "states";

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
/** The state borders' width on the state map, where they matter most. */
const STATE_WIDTH = 2;

// Army colours by army ID. They stand out on any faction's fill and differ from the red of attacks.
const ARMY_COLORS = ["#ffd23f", "#3ee6e0", "#ff7ad9", "#9cff57", "#ffa24c", "#b39dff", "#ffffff", "#4cc9ff"];

export function armyColor(id: number): string {
  return ARMY_COLORS[(Math.max(1, id) - 1) % ARMY_COLORS.length];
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
  /** Destinations of orders sent but not yet in the view: acknowledged with a ring, not a path. */
  pending: readonly number[];
  mode: MapMode;
  /** The player's armies and their lines: the view's, and those sent but not yet applied (drawn faint). */
  armies: readonly ArmyLines[];
  /** The selected army, 0 for none: its lines stand out, and its divisions show their posts. */
  army: number;
  /**
   * The stroke being drawn, if any. For an offensive line, `area` is the ground
   * it would take (null while its ends do not join: then the line is dashed).
   */
  stroke: { tool: Tool; army: number; provinces: readonly number[]; area?: readonly number[] | null } | null;
  /**
   * The pocket tool over a province: the trapped ground it would take, or null
   * with a note when the ground is not trapped.
   */
  pocket: { army: number; province: number; area: readonly number[] | null } | null;
}

/** The ground one stage would take, for drawing (docs/attack-lines-plan.md section 5.13). */
export interface StageArea {
  area: readonly number[];
  /** Worked out on the client (drawn fainter) rather than sent by the server. */
  computed: boolean;
}

/** One army's lines for drawing. */
export interface ArmyLines {
  id: number;
  faction: number;
  /** The lines in the view. */
  lines: Lines;
  /** Lines sent but not yet applied; they take the place of the view's of the same kind. */
  pending: Partial<Lines>;
  /** The ground of each stage of the lines as drawn (pending over the view). */
  areas: readonly StageArea[];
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

const BLINK_MS = 450;

export class Renderer {
  readonly ctx: CanvasRenderingContext2D;
  width = 0; // CSS pixels
  height = 0;
  private dpr = 1;
  private geo: MapGeometry | null = null;
  private st: StaticInfo | null = null;
  private terrainPatterns: (CanvasPattern | null)[] = [];
  private fog: CanvasPattern | null = null;
  /** Median distance between neighbouring provinces, in world units. */
  private typical = 1;
  /** Hue per state ID, apart from the neighbours' (see stateHues). */
  private stateHue: number[] = [];
  /** State indices, the largest first: the order their names claim room in. */
  private stateOrder: number[] = [];
  /** Water cells that carry their body of water's name; the other cells of a lake stay unlabelled. */
  private waterLabels = new Set<number>();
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
    const touching: [number, number][] = [];
    for (const b of geo.borders) {
      if (b.q < 0) continue;
      const s = st.provinces[b.p].state;
      const t = st.provinces[b.q].state;
      if (s && t && s !== t) touching.push([s, t]);
    }
    this.stateHue = stateHues(st.states.length, touching);
    const size = st.states.map(() => 0);
    for (const p of st.provinces) if (p.state) size[p.state - 1]++;
    this.stateOrder = st.states.map((_, k) => k).sort((a, b) => size[b] - size[a] || a - b);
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

  /** A state's colour on the state map. */
  stateFill(id: number): string {
    const hue = this.stateHue[id] ?? (id * 137.508) % 360;
    return `hsl(${hue.toFixed(1)}, 38%, ${id % 2 === 0 ? 66 : 74}%)`;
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

    // Cells: by mode the controller, terrain or state colour, or water; then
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
      else if (hl.mode === "states") color = prov.state ? this.stateFill(prov.state) : NEUTRAL;
      else color = fillColor(view?.controller ?? 0);
      const targets = [group(fills, color)];
      if (hl.mode !== "states" && this.terrainPatterns[prov.terrain]) targets.push(group(patterned, prov.terrain));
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
    // state and front lines over them, so that a front along a river shows.
    const borders = this.borderPaths(store, cam);
    this.strokeFineBorders(borders);
    const net = networkWeights(this.typical * cam.scale);
    this.drawRivers(store, cam, net.river, hl.mode);
    this.strokeStrongBorders(borders, hl.mode);
    this.drawRailways(cam, hl.mode, net);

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
    this.drawMarkers(cam);
    this.drawLabels(store, cam, hl.mode);
    this.drawPending(cam, hl.pending);
    this.drawOperations(store, cam, hl);
    this.drawDivisions(store, cam, hl);
    return battles;
  }

  // ---- The operational layer (docs/operations-plan.md section 5.14) ----

  /** Fronts on the border, offensive lines with their arrows, fallback lines, and the stroke being drawn. */
  private drawOperations(store: Store, cam: Camera, hl: Highlight) {
    const c = this.ctx;
    // The selected army last, so that it is on top.
    const order = [...hl.armies].sort((a, b) => Number(a.id === hl.army) - Number(b.id === hl.army) || a.id - b.id);
    // The ground the stages take first, under every line.
    for (const army of order) {
      const selected = army.id === hl.army;
      const quiet = selected || hl.army === 0 ? 1 : 0.55;
      for (const stage of army.areas) this.fillArea(cam, stage.area, armyColor(army.id), (stage.computed ? 0.16 : 0.3) * quiet);
    }
    for (const army of order) {
      const selected = army.id === hl.army;
      for (const kind of ["front", "stages", "fallback"] as const) {
        const pending = army.pending[kind] !== undefined;
        const lines: Lines = { ...army.lines, ...army.pending };
        c.save();
        // Sent but not applied: faint. Other armies than the selected one: quieter.
        c.globalAlpha = (pending ? 0.5 : 1) * (selected || hl.army === 0 ? 1 : 0.55);
        if (kind === "front") this.drawFront(store, cam, army.faction, lines.front, armyColor(army.id), selected);
        else if (kind === "stages") this.drawOffensives(cam, lines, armyColor(army.id), selected);
        else this.drawFallback(cam, lines.fallback, armyColor(army.id), selected);
        c.restore();
      }
    }
    if (hl.stroke && hl.stroke.provinces.length > 0) this.drawStroke(cam, hl.stroke, armyColor(hl.stroke.army));
    if (hl.pocket) this.drawPocketHover(cam, hl.pocket, armyColor(hl.pocket.army));
  }

  /** Cells filled faintly in a colour: the ground a stage takes. */
  private fillArea(cam: Camera, area: readonly number[], color: string, alpha: number) {
    if (area.length === 0) return;
    const geo = this.geo!;
    const c = this.ctx;
    c.save();
    c.globalAlpha = alpha;
    c.fillStyle = color;
    for (const p of area) {
      if (p < 0 || p >= geo.cells.length) continue;
      this.path(geo.cells[p], cam);
      c.fill();
    }
    c.restore();
  }

  /** A pocket's mark: a ring with a cross on the province pointed at. */
  private drawPocketMark(at: Point, color: string, selected: boolean) {
    const c = this.ctx;
    const r = selected ? 9 : 7;
    c.beginPath();
    c.arc(at.x, at.y, r, 0, Math.PI * 2);
    c.lineWidth = 4;
    c.strokeStyle = INK;
    c.stroke();
    c.lineWidth = 2.5;
    c.strokeStyle = color;
    c.stroke();
    c.beginPath();
    c.moveTo(at.x - r - 4, at.y);
    c.lineTo(at.x + r + 4, at.y);
    c.moveTo(at.x, at.y - r - 4);
    c.lineTo(at.x, at.y + r + 4);
    c.lineWidth = 2;
    c.stroke();
  }

  /** The pocket tool over a province: the trapped ground faint, or "not trapped" beside the pointer. */
  private drawPocketHover(cam: Camera, hover: NonNullable<Highlight["pocket"]>, color: string) {
    const geo = this.geo!;
    if (hover.area) {
      this.fillArea(cam, hover.area, color, 0.22);
      return;
    }
    if (hover.province < 0 || hover.province >= geo.sites.length) return;
    const at = cam.toScreen(geo.sites[hover.province]);
    const c = this.ctx;
    c.save();
    c.font = "12px system-ui, sans-serif";
    const text = S.notTrappedShort;
    const w = c.measureText(text).width + 10;
    c.fillStyle = "rgba(15, 18, 24, 0.85)";
    c.fillRect(at.x + 12, at.y - 22, w, 20);
    c.fillStyle = "#ffd27a";
    c.fillText(text, at.x + 17, at.y - 8);
    c.restore();
  }

  /** A front: thick lines on the borders between its provinces and ground the faction does not hold. */
  private drawFront(store: Store, cam: Camera, faction: number, front: readonly number[], color: string, selected: boolean) {
    if (front.length === 0) return;
    const geo = this.geo!;
    const set = new Set(front);
    const path = new Path2D();
    for (const b of geo.borders) {
      if (b.q < 0) continue;
      const along =
        (set.has(b.p) && store.provinces[b.q]?.controller !== faction && this.st!.passable(b.q)) ||
        (set.has(b.q) && store.provinces[b.p]?.controller !== faction && this.st!.passable(b.p));
      if (!along) continue;
      const a = cam.toScreen(b.a);
      const z = cam.toScreen(b.b);
      if (this.lineOff(a, z)) continue;
      path.moveTo(a.x, a.y);
      path.lineTo(z.x, z.y);
    }
    const c = this.ctx;
    c.lineCap = "round";
    c.lineJoin = "round";
    c.strokeStyle = INK;
    c.lineWidth = selected ? 10 : 7;
    c.stroke(path);
    c.strokeStyle = color;
    c.lineWidth = selected ? 6 : 4;
    c.stroke(path);
  }

  /** The sites of a line's provinces on the screen. */
  private linePoints(cam: Camera, line: readonly number[]): Point[] {
    const geo = this.geo!;
    return line.filter((p) => p >= 0 && p < geo.sites.length).map((p) => cam.toScreen(geo.sites[p]));
  }

  /**
   * Offensive lines: each a line through its provinces, and an arrow from
   * where the army stands (its front) to the first, then from each line to
   * the next.
   */
  private drawOffensives(cam: Camera, lines: Lines, color: string, selected: boolean) {
    if (lines.stages.length === 0) return;
    const geo = this.geo!;
    const c = this.ctx;
    let from = this.linePoints(cam, lines.front);
    lines.stages.forEach((stage) => {
      const pts = this.linePoints(cam, stage.provinces);
      if (pts.length === 0) return;
      if (stage.kind === "pocket") {
        if (from.length > 0) {
          const tail = nearest(from, pts[0]);
          this.drawArrow(tail, pts[0], color, selected, geo.typical * cam.scale);
        }
        this.drawPocketMark(pts[0], color, selected);
        from = pts;
        return;
      }
      const poly = new Path2D();
      pts.forEach((q, k) => (k === 0 ? poly.moveTo(q.x, q.y) : poly.lineTo(q.x, q.y)));
      c.lineCap = "round";
      c.lineJoin = "round";
      c.strokeStyle = INK;
      c.lineWidth = selected ? 7 : 5;
      c.stroke(poly);
      c.strokeStyle = color;
      c.lineWidth = selected ? 3.5 : 2.5;
      c.setLineDash([10, 6]);
      c.stroke(poly);
      c.setLineDash([]);
      for (const q of pts) {
        c.beginPath();
        c.arc(q.x, q.y, selected ? 4 : 3, 0, Math.PI * 2);
        c.fillStyle = color;
        c.fill();
      }
      // The arrow: from the start point nearest the line's middle to the line's point nearest that.
      const mid = pts[Math.floor(pts.length / 2)];
      if (from.length > 0) {
        const tail = nearest(from, mid);
        const head = nearest(pts, tail);
        this.drawArrow(tail, head, color, selected, geo.typical * cam.scale);
      }
      from = pts;
    });
  }

  private drawArrow(from: Point, to: Point, color: string, selected: boolean, cell: number) {
    const c = this.ctx;
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    const len = Math.hypot(dx, dy);
    if (len < 4) return;
    const ux = dx / len;
    const uy = dy / len;
    const width = Math.max(selected ? 10 : 7, Math.min(selected ? 22 : 15, cell * 0.18));
    const head = Math.min(len * 0.45, width * 1.8);
    const base = { x: to.x - ux * head, y: to.y - uy * head };
    const nx = -uy;
    const ny = ux;
    const shape = new Path2D();
    shape.moveTo(from.x + (nx * width) / 4, from.y + (ny * width) / 4);
    shape.lineTo(base.x + (nx * width) / 2, base.y + (ny * width) / 2);
    shape.lineTo(base.x + nx * width, base.y + ny * width);
    shape.lineTo(to.x, to.y);
    shape.lineTo(base.x - nx * width, base.y - ny * width);
    shape.lineTo(base.x - (nx * width) / 2, base.y - (ny * width) / 2);
    shape.lineTo(from.x - (nx * width) / 4, from.y - (ny * width) / 4);
    shape.closePath();
    c.lineJoin = "round";
    c.fillStyle = color;
    c.globalAlpha *= 0.85;
    c.fill(shape);
    c.globalAlpha /= 0.85;
    c.strokeStyle = INK;
    c.lineWidth = 2;
    c.stroke(shape);
  }

  /** A fallback line: a dashed line through its provinces with a bar at each end. */
  private drawFallback(cam: Camera, line: readonly number[], color: string, selected: boolean) {
    const pts = this.linePoints(cam, line);
    if (pts.length === 0) return;
    const c = this.ctx;
    const poly = new Path2D();
    pts.forEach((q, k) => (k === 0 ? poly.moveTo(q.x, q.y) : poly.lineTo(q.x, q.y)));
    c.lineCap = "butt";
    c.lineJoin = "round";
    c.strokeStyle = INK;
    c.lineWidth = selected ? 6 : 4.5;
    c.stroke(poly);
    c.strokeStyle = color;
    c.lineWidth = selected ? 3 : 2;
    c.setLineDash([3, 5]);
    c.stroke(poly);
    c.setLineDash([]);
    for (const q of [pts[0], pts[pts.length - 1]]) {
      c.beginPath();
      c.rect(q.x - 4, q.y - 4, 8, 8);
      c.fillStyle = color;
      c.fill();
      c.lineWidth = 1.5;
      c.strokeStyle = INK;
      c.stroke();
    }
  }

  /** The stroke being drawn: the picked cells, outlined in the army's colour. */
  private drawStroke(cam: Camera, stroke: NonNullable<Highlight["stroke"]>, color: string) {
    const geo = this.geo!;
    const c = this.ctx;
    c.save();
    for (const p of stroke.provinces) {
      if (p < 0 || p >= geo.cells.length) continue;
      this.path(geo.cells[p], cam);
      c.fillStyle = stroke.tool === "erase" ? "rgba(20, 20, 20, 0.35)" : "rgba(255, 255, 255, 0.22)";
      c.fill();
      c.lineWidth = 2;
      c.strokeStyle = stroke.tool === "erase" ? "#ff5a4c" : color;
      c.stroke();
    }
    if (stroke.tool === "offensive" || stroke.tool === "fallback") {
      const pts = this.linePoints(cam, stroke.provinces);
      const poly = new Path2D();
      pts.forEach((q, k) => (k === 0 ? poly.moveTo(q.x, q.y) : poly.lineTo(q.x, q.y)));
      c.lineWidth = 3;
      c.strokeStyle = color;
      // An offensive line whose ends do not join yet is dashed, and nothing is filled.
      if (stroke.tool === "offensive" && !stroke.area) c.setLineDash([8, 6]);
      c.stroke(poly);
      c.setLineDash([]);
    }
    c.restore();
    if (stroke.tool === "offensive" && stroke.area) this.fillArea(cam, stroke.area, color, 0.3);
  }

  private drawPending(cam: Camera, provinces: readonly number[]) {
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
    const placed: { d: Division; x: number; y: number; w: number; h: number }[] = [];
    const folded: { province: number; x: number; y: number; w: number; h: number; n: number }[] = [];
    for (const [prov, list] of by) {
      list.sort((a, b) => Number(b.own) - Number(a.own) || a.id - b.id);
      const cell = geo.spacing[prov] * cam.scale;
      const { w, h, gap } = this.counterSize(cell);
      const fit = Math.floor((cell * 0.92 + gap) / (w + gap));
      const shown = list.slice(0, shownCounters(list.length, fit));
      const items = shown.length + (shown.length < list.length ? 1 : 0);
      const site = geo.sites[prov];
      const s = cam.toScreen(site);
      let x = s.x - (items * w + (items - 1) * gap) / 2;
      const y = s.y - h / 2;
      for (const d of shown) {
        let ox = 0;
        let oy = 0;
        const r = progressRatio(st, d);
        if (r > 0) {
          const t = cam.toScreen(towards(site, geo.sites[d.path[0]], r));
          ox = t.x - s.x;
          oy = t.y - s.y;
        }
        placed.push({ d, x: x + ox, y: y + oy, w, h });
        x += w + gap;
      }
      if (items > shown.length) folded.push({ province: prov, x, y, w, h, n: list.length - shown.length });
    }

    // The selected army's divisions: a thin line to the post the server gave them, when they are not there.
    if (hl.army) for (const p of placed) if (p.d.own && p.d.army === hl.army) this.drawPost(cam, p);
    for (const p of placed) if (p.d.own && p.d.path.length > 0) this.drawPath(cam, p, hl.selected.has(p.d.id));
    for (const p of placed) {
      const target = store.attackTarget(p.d);
      if (target !== undefined) this.drawAttack(cam, p, target);
    }
    for (const p of placed) {
      if (hl.army && p.d.own && p.d.army === hl.army) this.drawArmyMark(p.x, p.y, p.w, p.h, armyColor(hl.army));
      this.drawCounter(p.d, p.x, p.y, p.w, p.h, hl.selected.has(p.d.id));
      this.boxes.push({ x: p.x, y: p.y, w: p.w, h: p.h, hit: { division: p.d.id } });
    }
    for (const f of folded) {
      this.drawFolded(f.x, f.y, f.w, f.h, f.n);
      this.boxes.push({ x: f.x, y: f.y, w: f.w, h: f.h, hit: { overflow: f.province } });
    }
  }

  /** A frame in the army's colour behind the counters of the selected army. */
  private drawArmyMark(x: number, y: number, w: number, h: number, color: string) {
    const c = this.ctx;
    c.fillStyle = color;
    roundRect(c, x - 3, y - 3, w + 6, h + 6, 5);
    c.fill();
  }

  /** From a division of the selected army to its post, if it is not there. */
  private drawPost(cam: Camera, p: { d: Division; x: number; y: number; w: number; h: number }) {
    const geo = this.geo!;
    if (p.d.post < 0 || p.d.post === p.d.province || p.d.post >= geo.sites.length) return;
    const c = this.ctx;
    const to = cam.toScreen(geo.sites[p.d.post]);
    c.beginPath();
    c.moveTo(p.x + p.w / 2, p.y + p.h / 2);
    c.lineTo(to.x, to.y);
    c.strokeStyle = armyColor(p.d.army);
    c.lineWidth = 1.5;
    c.setLineDash([2, 3]);
    c.stroke();
    c.setLineDash([]);
    c.beginPath();
    c.arc(to.x, to.y, 4, 0, Math.PI * 2);
    c.lineWidth = 1.5;
    c.stroke();
  }

  /** Remaining route of an own division: counter → next → ... → destination. */
  private drawPath(cam: Camera, p: { d: Division; x: number; y: number; w: number; h: number }, selected: boolean) {
    const c = this.ctx;
    const geo = this.geo!;
    const pts: Point[] = [{ x: p.x + p.w / 2, y: p.y + p.h / 2 }];
    for (const id of p.d.path) pts.push(cam.toScreen(geo.sites[id]));
    const line = new Path2D();
    pts.forEach((q, k) => (k === 0 ? line.moveTo(q.x, q.y) : line.lineTo(q.x, q.y)));
    c.lineCap = "round";
    c.lineJoin = "round";
    c.strokeStyle = "rgba(15, 18, 24, 0.55)";
    c.lineWidth = selected ? 5 : 4;
    c.stroke(line);
    c.strokeStyle = p.d.retreating ? "rgba(255, 255, 255, 0.6)" : selected ? "#fff6c8" : "rgba(255, 255, 255, 0.85)";
    c.lineWidth = selected ? 2.5 : 1.75;
    c.setLineDash([7, 5]);
    c.stroke(line);
    c.setLineDash([]);
    const end = pts[pts.length - 1];
    c.beginPath();
    c.arc(end.x, end.y, selected ? 6 : 5, 0, Math.PI * 2);
    c.fillStyle = factionColor(p.d.faction);
    c.fill();
    c.lineWidth = 2;
    c.strokeStyle = "#ffffff";
    c.stroke();
  }

  /** Arrow from an attacking own division into the province it attacks. */
  private drawAttack(cam: Camera, p: { d: Division; x: number; y: number; w: number; h: number }, target: number) {
    const c = this.ctx;
    const geo = this.geo!;
    const from = cam.toScreen(geo.sites[p.d.province]);
    const to = cam.toScreen(geo.sites[target]);
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    const len = Math.hypot(dx, dy);
    if (len < 1) return;
    const ux = dx / len;
    const uy = dy / len;
    // From the edge of the counter, which may already stand at the border, into the attacked province.
    const cx = p.x + p.w / 2;
    const cy = p.y + p.h / 2;
    const edge = Math.min(Math.abs(ux) > 1e-6 ? p.w / 2 / Math.abs(ux) : Infinity, Math.abs(uy) > 1e-6 ? p.h / 2 / Math.abs(uy) : Infinity);
    const start = { x: cx + ux * edge, y: cy + uy * edge };
    const head = Math.max(10, Math.min(18, len * 0.12));
    const along = (start.x - from.x) * ux + (start.y - from.y) * uy;
    const reach = Math.max(len * 0.68, along + head + 14);
    const tip = { x: from.x + ux * reach, y: from.y + uy * reach };
    const shaft = { x: tip.x - ux * head, y: tip.y - uy * head };
    const arrow = new Path2D();
    arrow.moveTo(start.x, start.y);
    arrow.lineTo(shaft.x, shaft.y);
    const head2 = new Path2D();
    head2.moveTo(tip.x, tip.y);
    head2.lineTo(shaft.x - uy * head * 0.6, shaft.y + ux * head * 0.6);
    head2.lineTo(shaft.x + uy * head * 0.6, shaft.y - ux * head * 0.6);
    head2.closePath();
    c.lineCap = "round";
    c.strokeStyle = INK;
    c.lineWidth = 8;
    c.stroke(arrow);
    c.lineWidth = 3;
    c.lineJoin = "round";
    c.stroke(head2);
    c.strokeStyle = "#e8392b";
    c.lineWidth = 5;
    c.stroke(arrow);
    c.fillStyle = "#e8392b";
    c.fill(head2);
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

  private drawFolded(x: number, y: number, w: number, h: number, n: number) {
    const c = this.ctx;
    c.fillStyle = "rgba(30, 34, 40, 0.88)";
    roundRect(c, x, y, w, h, 3);
    c.fill();
    c.lineWidth = 1.5;
    c.strokeStyle = "#e8ecf0";
    c.stroke();
    c.fillStyle = "#ffffff";
    c.font = `700 ${Math.round(h * 0.42)}px system-ui, "Malgun Gothic", sans-serif`;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.fillText(`+${n}`, x + w / 2, y + h / 2 + 1);
  }

  private borderPaths(store: Store, cam: Camera): { thin: Path2D; state: Path2D; coast: Path2D; thick: Path2D } {
    const geo = this.geo!;
    const st = this.st!;
    const thin = new Path2D();
    const state = new Path2D();
    const coast = new Path2D();
    const thick = new Path2D();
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
      } else if (store.provinces[b.p]?.controller !== store.provinces[b.q]?.controller) target = thick;
      else if (st.provinces[b.p].state !== st.provinces[b.q].state) target = state;
      else target = thin;
      target.moveTo(a.x, a.y);
      target.lineTo(z.x, z.y);
    }
    return { thin, state, coast, thick };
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

  private strokeStrongBorders(b: { state: Path2D; thick: Path2D }, mode: MapMode) {
    const c = this.ctx;
    c.lineCap = "round";
    c.strokeStyle = mode === "states" ? "rgba(20, 20, 25, 0.85)" : "rgba(20, 20, 25, 0.45)";
    c.lineWidth = mode === "states" ? STATE_WIDTH : 1.3;
    c.stroke(b.state);
    c.strokeStyle = INK;
    c.lineWidth = FRONT_WIDTH;
    c.stroke(b.thick);
  }

  /**
   * Rivers run along the borders of the two provinces they separate, under
   * the line that marks the border. Where that line is heavy — the front, or
   * on the state map a state border — the river is wide enough to leave a blue
   * band on either side of it, and a large river still wider than a small one:
   * the front is where an attack crosses it.
   */
  private drawRivers(store: Store, cam: Camera, w: number, mode: MapMode) {
    const c = this.ctx;
    const geo = this.geo!;
    const st = this.st!;
    const pair = () => [new Path2D(), new Path2D()]; // small, large
    const plain = pair();
    const underState = pair();
    const underFront = pair();
    for (const b of geo.borders) {
      if (b.q < 0) continue;
      const river = st.edge(b.p, b.q)?.river ?? RIVER_NONE;
      if (river === RIVER_NONE) continue;
      const a = cam.toScreen(b.a);
      const z = cam.toScreen(b.b);
      if (this.lineOff(a, z)) continue;
      const front = store.provinces[b.p]?.controller !== store.provinces[b.q]?.controller;
      const border = mode === "states" && st.provinces[b.p].state !== st.provinces[b.q].state;
      const path = (front ? underFront : border ? underState : plain)[river === RIVER_LARGE ? 1 : 0];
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
    stroke(underState, STATE_WIDTH + 2, STATE_WIDTH + 4);
    stroke(underFront, FRONT_WIDTH + 3, FRONT_WIDTH + 6);
  }

  /** Railways join the centres of the provinces they connect. */
  private drawRailways(cam: Camera, mode: MapMode, net: { zoom: number; sleepers: boolean }) {
    const c = this.ctx;
    const st = this.st!;
    const geo = this.geo!;
    const lines = [new Path2D(), new Path2D()];
    for (const e of st.edges) {
      if (e.rail <= 0) continue;
      const a = cam.toScreen(geo.sites[e.a]);
      const z = cam.toScreen(geo.sites[e.b]);
      if (this.lineOff(a, z)) continue;
      const path = lines[Math.min(1, e.rail - 1)];
      path.moveTo(a.x, a.y);
      path.lineTo(z.x, z.y);
    }
    c.save();
    // Quiet on the political map and when zoomed out, where the network would hide the map.
    const zoom = net.zoom;
    c.globalAlpha = (mode === "political" ? 0.4 : 0.8) * (0.6 + 0.4 * zoom);
    c.lineCap = "round";
    c.strokeStyle = RAIL;
    lines.forEach((path, level) => {
      c.lineWidth = (level === 0 ? 1.6 : 2.6) * zoom;
      c.stroke(path);
    });
    // Sleepers, once there is room to see them.
    if (net.sleepers) {
      c.strokeStyle = "rgba(255, 250, 240, 0.8)";
      c.lineWidth = 1;
      c.setLineDash([2, 5]);
      lines.forEach((path) => c.stroke(path));
      c.setLineDash([]);
    }
    c.restore();
  }

  /** Capitals, victory points and supply hubs, below the counters. */
  private drawMarkers(cam: Camera) {
    const c = this.ctx;
    const geo = this.geo!;
    const st = this.st!;
    st.provinces.forEach((prov, i) => {
      const capital = st.capitalOf(i);
      if (!capital && prov.vp <= 0 && !prov.hub) return;
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell + 32)) return; // markers reach about a cell from the site, plus the VP number
      const y = s.y + cell * 0.3;
      const r = Math.max(2.5, Math.min(7, cell * 0.06));
      const half = capital ? Math.max(5, Math.min(12, cell * 0.12)) : r; // of the star or the square
      if (capital) {
        drawStar(c, s.x, y, half);
      } else if (prov.vp > 0) {
        c.beginPath();
        c.rect(s.x - r, y - r, 2 * r, 2 * r);
        c.fillStyle = "#ffffff";
        c.fill();
        c.lineWidth = 1.2;
        c.strokeStyle = INK;
        c.stroke();
      }
      // The points, of a capital too: it is worth the most. With a halo, like
      // the names: they must read on fogged enemy land.
      if (prov.vp > 0 && cell >= 70) {
        const x = s.x + half + 3;
        c.font = `700 ${Math.max(10, Math.round(r * 1.6))}px system-ui, "Malgun Gothic", sans-serif`;
        c.textAlign = "left";
        c.textBaseline = "middle";
        c.lineJoin = "round";
        c.lineWidth = 3;
        c.strokeStyle = "rgba(255, 255, 255, 0.85)";
        c.strokeText(String(prov.vp), x, y);
        c.fillStyle = INK;
        c.fillText(String(prov.vp), x, y);
      }
      if (prov.hub && cell >= 24) {
        const r = Math.max(3, Math.min(6, cell * 0.05));
        const hx = s.x - cell * 0.22;
        c.beginPath();
        c.moveTo(hx, y - r);
        c.lineTo(hx + r, y);
        c.lineTo(hx, y + r);
        c.lineTo(hx - r, y);
        c.closePath();
        c.fillStyle = "#2f6f4f";
        c.fill();
        c.lineWidth = 1;
        c.strokeStyle = "#ffffff";
        c.stroke();
      }
    });
  }

  private drawLabels(store: Store, cam: Camera, mode: MapMode) {
    const c = this.ctx;
    const geo = this.geo!;
    const st = this.st!;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.lineJoin = "round";
    // On the state map, state names until provinces are big enough to name.
    const cell = this.typical * cam.scale;
    if (mode === "states" && st.states.length > 0 && cell < 70) {
      const size = Math.round(Math.max(10, Math.min(16, cell * 0.45)));
      c.font = `700 ${size}px system-ui, "Malgun Gothic", sans-serif`;
      c.lineWidth = 3;
      c.strokeStyle = "rgba(255, 255, 255, 0.8)";
      c.fillStyle = INK;
      // No name over a larger state's: zoomed out on a big map, fewer show.
      const names: string[] = [];
      const boxes: LabelBox[] = [];
      for (const k of this.stateOrder) {
        const state = st.states[k];
        const s = cam.toScreen(geo.sites[state.capital]);
        if (this.offScreen(s, 200)) continue; // wider than any state name at these sizes
        const name = state.name || state.key;
        const w = c.measureText(name).width + c.lineWidth; // with the halo
        names.push(name);
        boxes.push({ x: s.x, y: s.y, w, h: size * 1.3 });
      }
      placeLabels(boxes).forEach((shown, n) => {
        if (!shown) return;
        c.strokeText(names[n], boxes[n].x, boxes[n].y);
        c.fillText(names[n], boxes[n].x, boxes[n].y);
      });
      return;
    }
    st.provinces.forEach((prov, i) => {
      const cell = geo.spacing[i] * cam.scale;
      const passable = st.terrains[prov.terrain]?.passable !== false;
      if (!passable && !this.waterLabels.has(i)) return;
      const label = prov.name || (passable ? prov.key : "");
      if (cell < 44 || !label) return;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell)) return; // a label is at most a cell wide
      const y = s.y - cell * 0.3;
      const size = Math.round(Math.min(15, Math.max(10, cell / 9)));
      c.font = `600 ${size}px system-ui, "Malgun Gothic", sans-serif`;
      const name = label;
      const w = c.measureText(name).width;
      if (w > cell * 0.95) return; // too crowded at this zoom
      c.lineWidth = 3;
      c.strokeStyle = "rgba(255, 255, 255, 0.75)";
      c.strokeText(name, s.x, y);
      c.fillStyle = store.inFog(i) ? "#2a2d33" : INK;
      c.fillText(name, s.x, y);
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

function drawStar(c: CanvasRenderingContext2D, x: number, y: number, r: number) {
  c.beginPath();
  for (let k = 0; k < 10; k++) {
    const rr = k % 2 === 0 ? r : r * 0.45;
    const a = -Math.PI / 2 + (k * Math.PI) / 5;
    const px = x + Math.cos(a) * rr;
    const py = y + Math.sin(a) * rr;
    if (k === 0) c.moveTo(px, py);
    else c.lineTo(px, py);
  }
  c.closePath();
  c.fillStyle = "#f2c230";
  c.fill();
  c.lineWidth = 1.2;
  c.strokeStyle = INK;
  c.stroke();
}

/** The point of the list nearest to p. The list is not empty. */
function nearest(points: readonly Point[], p: Point): Point {
  let best = points[0];
  let bestDist = Infinity;
  for (const q of points) {
    const d = (q.x - p.x) ** 2 + (q.y - p.y) ** 2;
    if (d < bestDist) {
      bestDist = d;
      best = q;
    }
  }
  return best;
}
