// Draws the map on a Canvas 2D context from the store, the geometry and the
// camera. Everything is drawn in screen pixels so that lines and text keep
// their size at any zoom.
//
// A frame is put together from three kinds of things, by how often they change:
//   the ground           kept on a canvas and painted again where it changed (ground.ts)
//   areas of operations  kept on another, painted again whole when an order, the plan of the staff
//                        or the preview under the pointer changes (`ordersKey`)
//   the rest             drawn on every frame: battles, facilities, divisions and their ways, names,
//                        the selection, works. Names and counters are stamps (stamps.ts)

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
  type CityName,
  overlap,
  shownCities,
  waterLabelCells,
} from "./geometry";
import { Halt, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind } from "./gen/sandtable/v1/staff_pb";
import type { Crossing } from "./crossing";
import { Ground, Sheet } from "./ground";
import { ARROW_CELL, Rails } from "./rails";
import { BAR_FRAME, DOT_CELL, FACTORY_CELL, facilityLayout, facilityRow, HALO, hubMarker, ICON_LINE, industrySide, NUMBER_CELL, NUMBER_GAP } from "./layout";
import { type Move, orderMarkers, stopsOf, unmanned } from "./ops";
import { factionColor, type MapMode, Palette, RAIL_COLORS, STRIPES, stripes, TERRAIN_PATTERNS } from "./palette";
import { doing, groupOf } from "./roster";
import { type Box, freePlace, Places, separate, type Stack, stacks, stackSize } from "./stacks";
import { Stamps } from "./stamps";
import { type Army, type Mission, type Division, edgeKey, isFullWay, type ProvinceState, type Segment, type Send, type StaticInfo, type Store, tearsDown } from "./store";
import { S } from "./strings";
import { whole } from "./ui/dom";
import { byCorps, crosses, IN_FULL, isCrowd, roads, type Route, Routes, shows } from "./ways";

export { factionColor, type MapMode } from "./palette";

// ---- Colours ----

const BACKGROUND = "#1d2228";
const PORT = "#1d4f7c";
const HAVEN = "#7fe0c8";
const CLOSED = "#d8323c"; // a sea closed to supplies
const WATCHED = "#ffffff";
/** From this width of a cell on, in pixels, every port shows. */
const PORT_CELL = 24;
const INK = "#1b1d21";
/** What is selected. */
const CHOSEN = "#fff6c8";
/** Half the widest line that is drawn along a way, with the circle at its end. */
const PATH_PAD = 12;
/** How strong the operations are drawn of those who lead the nation with the player: they are there, and not the player's to change. */
const THEIRS = 0.35;
/** What the counters of their divisions are made of, and the edge and the number of a marker with none but theirs. */
const THEIR_PAPER = "#b9b3a5";
/** The hubs that can raise a division, while the player chooses one. */
const OFFERED = "#8dff7a";
const FACTORY = "#3d3a52";
/** Work in progress on the economy map. */
const BUILDING = "#ff9d1f";
/** The same, ordered by the production list and not by the player. */
const BY_LIST = "#18a7b5";
/** Something being torn down. */
const RAZING = "#c62f3b";
/** What the chosen province of the player's gets, and what leaves it. */
const COMING = "#1f9d55";
const GOING = "#2f6fd6";
/** Smallest cell with the amounts along its ways. */
const AMOUNT_CELL = 64;
/** Below this a stock outside a hub is not worth a mark: what a division leaves behind. */
const LEAST_PILE = 1;
const WORK_COLORS: Record<number, string> = { [WorkKind.FACTORY]: "#3d3a52", [WorkKind.HUB]: "#2f6f4f", [WorkKind.RAISE]: "#2c5fae", [WorkKind.DEMOLISH_FACTORY]: "#3d3a52", [WorkKind.DEMOLISH_HUB]: "#2f6f4f" };

// Corps colours by the place of the corps, which stays when another one is dissolved. They stand out on any faction's fill and differ from the red of attacks.
const ARMY_COLORS = ["#ffd23f", "#3ee6e0", "#ff7ad9", "#9cff57", "#ffa24c", "#b39dff", "#ffffff", "#4cc9ff", "#e0b07a"];
const FIELD_COLOR = "#cdd7e2";

/** The colour of a corps, by its place. Field armies share one: their corps show in their own. */
export function armyColor(store: Store, id: number): string {
  return ARMY_COLORS[(store.army(id)?.place ?? 0) - 1] ?? FIELD_COLOR;
}

// ---- Renderer ----

export interface Highlight {
  /** Province whose panel is open, or -1. */
  province: number;
  /** More of them, whose divisions are listed together: those of a marker of a match watched again. */
  listed?: readonly number[];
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
  /** The seas where warships in hand would be mended. */
  havens: readonly number[];
  /** The seas that the fleets in hand go out to on their own. */
  watched: readonly number[];
  /** The divisions in no corps are listed: the map marks the hubs they stand at. */
  loose: boolean;
  /** The ways that the units in hand would take over the sea if they were sent where the pointer is. */
  crossing?: readonly Crossing[] | null;
  /** The seas on them where supplies were sunk of late. */
  lost?: readonly number[];
  /** The seas closed to supplies as they would be, while the brush is over them. */
  closed?: ReadonlySet<number> | null;
}

/**
 * What is under a screen point: a division counter, the "+N" box of a crowded province, or from far
 * the marker of divisions that stand together.
 */
export type Hit = { division: number } | { overflow: number } | { stack: readonly number[]; own: boolean };

interface HitBox {
  x: number; // the corner
  y: number;
  w: number;
  h: number;
  hit: Hit;
  /** The divisions it stands for. */
  ids: readonly number[];
}

interface PlacedCounter {
  d: Division;
  x: number;
  y: number;
  w: number;
  h: number;
  route?: Route;
}

/** The counters of one frame, with where each goes. Worked out before anything is drawn, so that ways go under counters and names around them. */
interface Field {
  placed: PlacedCounter[];
  folded: { province: number; x: number; y: number; w: number; h: number; ids: number[]; selected: boolean }[];
  entries: { from: number; to: number; row: Rect }[];
  fights: { x: number; from: number; to: number }[];
  /** Top and bottom of the rows in each province with divisions. */
  rows: Map<number, { top: number; bottom: number }>;
}

/** A marker for divisions that stand together, as it is drawn: the middle and the size. */
interface PlacedStack extends Box {
  stack: Stack<Division & { province: number }>;
  text: string;
  /** The size of the text. */
  size: number;
  selected: boolean;
  /** The colour of the corps in hand, if any of its divisions is here. */
  mark: string | null;
  /** Of the player's nation, and led by others all of them. */
  theirs: boolean;
}

/** A name on the map as last drawn, with the crossed swords of a battle beside it, or those alone. */
export interface PlacedName extends Box {
  id: number;
  text: string;
  font: string;
  city: boolean;
  /** Where the swords are and their radius, if there is a battle. */
  swords?: { x: number; y: number; r: number };
  /** Over the counters rather than under them: it had to make way for one. */
  over: boolean;
}

/**
 * Smallest cell, in pixels, whose name is drawn and whose divisions have counters of their own. From
 * further out only the largest cities have their names, and divisions that stand together are one
 * marker with their number.
 */
const NAMED_CELL = 44;
/** How far apart such markers are, in pixels: between this and 1.4 times as far. */
const STACK_APART = 52;
/** The level from which a factory is not to disappear under such a marker. */
const GREAT_FACTORY = 5;
/** How far such a marker can be moved off another one or off the name of a city, in pixels. */
const STACK_SLIDE = 40;
/** How many of them, on a screen that shows the whole map. */
const CITIES = 12;
/** Pixels between two of them, so that they do not crowd in one corner. */
const CITY_GAP = 16;

const FONT = 'system-ui, "Malgun Gothic", sans-serif';

const BLINK_MS = 450;
/** Pixels between the rows of defenders and attackers in one province. */
const FIGHT_GAP = 12;

export class Renderer {
  /** Where the drawing goes: the screen, and the sheet of the operations while that is painted. */
  ctx: CanvasRenderingContext2D;
  width = 0; // CSS pixels
  height = 0;
  private dpr = 1;
  private geo: MapGeometry | null = null;
  private st: StaticInfo | null = null;
  private readonly palette: Palette;
  readonly ground: Ground;
  private readonly stamps: Stamps;
  /** The areas of operations, and what they were painted from. */
  private readonly orders = new Sheet(false);
  private ordersOf: number[] = [];
  private places = new Places([]);
  /** How far each marker of divisions that stand together was moved in the last frame, at that zoom. */
  private slid: { scale: number; by: Map<string, Point> } = { scale: 0, by: new Map() };
  /** From the site of each province to its furthest corner, on the map. */
  private extents: number[] = [];
  private readonly segments = new Map<number, Border[]>();
  private routes = new Routes([]);
  /** Which ways the last frame drew as those of a crowd. */
  private crowds = { held: false, others: false, posts: false };
  /** The provinces whose ports the last picture shows. */
  private ports: number[] = [];
  private readonly rails = new Rails();
  /** Typical distance between neighbouring provinces, in world units. */
  private typical = 1;
  /** Water cells that carry their body of water's name; the other cells of a lake stay unlabelled. */
  private waterLabels = new Set<number>();
  /** Widths of names, by font and text. */
  private readonly widths = new Map<string, number>();
  /** Counters drawn in the last frame, bottom to top, for hit testing. */
  private boxes: HitBox[] = [];
  /** Names drawn in the last frame, for tests. */
  names: PlacedName[] = [];
  /** Marks of divisions in no corps drawn in the last frame, for tests. */
  loose: (Box & { province: number })[] = [];

  /** `again` asks for a frame: the pictures are back after the graphics were lost. */
  constructor(readonly canvas: HTMLCanvasElement, again: () => void = () => {}) {
    this.ctx = canvas.getContext("2d")!;
    this.palette = new Palette(this.ctx);
    this.ground = new Ground(this.palette);
    this.stamps = new Stamps(this.ctx);
    // The graphics of the machine can go for a moment: a driver that starts again, a computer that
    // wakes up. Every canvas is blank after that, the kept ones too, and each comes back on its own.
    for (const c of [canvas, this.ground.canvas, this.rails.canvas, this.orders.canvas]) {
      c.addEventListener("contextrestored", () => {
        this.forget();
        again();
      });
    }
  }

  setMap(geo: MapGeometry, st: StaticInfo) {
    this.geo = geo;
    this.st = st;
    this.typical = geo.typical || 1;
    this.palette.setMap(st);
    this.ground.setMap(geo, st);
    this.rails.forget();
    this.stamps.clear();
    this.places = new Places(geo.sites);
    this.extents = geo.cells.map((cell, i) => Math.max(0, ...cell.map((p) => Math.hypot(p.x - geo.sites[i].x, p.y - geo.sites[i].y))));
    this.ordersOf = [];
    this.widths.clear();
    this.segments.clear();
    for (const b of geo.borders) {
      if (b.q < 0) continue;
      const key = edgeKey(b.p, b.q, geo.cells.length);
      const segments = this.segments.get(key);
      if (segments) segments.push(b);
      else this.segments.set(key, [b]);
    }
    this.routes = new Routes(geo.sites, st.geometry ? this.segments : undefined);
    this.waterLabels = waterLabelCells(st.provinces, (t) => st.terrains[t]?.passable !== false, geo.borders);
  }

  /** Drops all that is kept from one frame to the next. The next one paints it anew. */
  private forget() {
    if (!this.geo || !this.st) return;
    this.palette.setMap(this.st);
    this.ground.forget();
    this.rails.forget();
    this.stamps.clear();
    this.ordersOf = [];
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

  /** Whether a screen point lies more than pad pixels outside the canvas. */
  private offScreen(s: Point, pad: number): boolean {
    return s.x < -pad || s.y < -pad || s.x > this.width + pad || s.y > this.height + pad;
  }

  /** Whether a line lies wholly beyond one side of the screen, so that none of it shows. */
  private lineOff(a: Point, z: Point): boolean {
    const pad = PATH_PAD;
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

  /**
   * Draws one frame. Returns true while something animates and wants another frame soon. `hurry` is
   * while the wheel turns: what takes long to paint is stretched for the moment.
   */
  draw(store: Store, camera: Camera, hl: Highlight, now: number, hurry = false): boolean {
    const c = this.ctx;
    const geo = this.geo;
    const st = this.st;
    c.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    if (!geo || !st || store.provinces.length !== geo.cells.length) {
      c.fillStyle = BACKGROUND;
      c.fillRect(0, 0, this.width, this.height);
      return false;
    }
    this.stamps.ready(this.dpr);
    this.ground.draw(c, store, camera, hl.mode, this.width, this.height, this.dpr, hurry);
    const cam = this.ground.aligned(camera);

    if (hl.mode === "economy") {
      this.rails.draw(c, store, cam, this.width, this.height, this.dpr, geo, this.ground.stretched);
    }
    if (hl.mode === "economy") this.markTargets(cam, [...(hl.closed ?? store.supply.forbidden)], CLOSED, 0.8, 1);
    if (hl.hover >= 0 && hl.hover < geo.cells.length) {
      this.path(geo.cells[hl.hover], cam);
      c.fillStyle = "rgba(255, 255, 255, 0.12)";
      c.fill();
    }
    for (const province of [hl.province, ...(hl.listed ?? [])]) {
      if (province < 0 || province >= geo.cells.length) continue;
      this.path(geo.cells[province], cam);
      c.strokeStyle = CHOSEN;
      c.lineWidth = 2.5;
      c.setLineDash([6, 4]);
      c.stroke();
      c.setLineDash([]);
    }

    if (hl.mode === "economy") {
      this.drawRoads(store, cam);
      this.drawSends(store, cam, hl.province);
    }

    const far = this.typical * cam.scale < NAMED_CELL;
    const cities = this.namedCities(store, cam, far);
    this.boxes = [];
    const field = far ? null : this.placeCounters(store, cam, hl);
    const marks = far ? this.placeStacks(store, cam, hl, cities.shown) : [];
    this.names = far ? cities.shown.map((city) => ({ ...city, text: st.provinces[city.id].name, font: cities.font, city: true, over: true }))
      : this.placeNames(store, cam, cities, field!, hl.mode === "economy");

    const on = Math.floor(now / BLINK_MS) % 2 === 0;
    const battles = this.drawBattles(store, cam, on);
    if (hl.watched.length) this.markCells(cam, [...new Set(hl.watched)], WATCHED, 0.16, 0);
    if (hl.havens.length) this.markCells(cam, [...hl.havens], HAVEN, 0.45, 1.5);
    this.drawMarkers(store, cam, hl.mode);
    this.drawPorts(store, cam);
    this.drawNames(store, this.names.filter((n) => !n.over), on);
    this.drawPending(cam, hl.rings);
    // Over the areas of operations, as what is worth taking lies in them, but under their numbers.
    const industry = (p: number) => hl.mode !== "economy" || geo.spacing[p] * cam.scale < DOT_CELL;
    const numbered = this.numberedCells(hl);
    const bars = hl.mode === "economy";
    this.drawIndustry(store, cam, (p) => industry(p) && numbered.has(p), bars);
    this.drawOrders(store, cam, hl);
    this.drawIndustry(store, cam, (p) => industry(p) && !numbered.has(p), bars);
    if (hl.mode === "economy") this.drawLosses(cam, store.lostSeas());
    if (hl.crossing) this.drawCrossing(cam, hl.crossing, hl.lost ?? []);
    if (field) this.drawCounters(store, cam, hl, field);
    else this.drawStacks(store, cam, hl, marks);
    const last = () => this.drawNames(store, this.names.filter((n) => n.over), on);
    if (!far) last();
    if (hl.mode === "economy") {
      this.drawFacilities(store, cam);
      this.drawAmounts(store, cam);
      this.drawWorks(store, cam);
      this.drawRallies(store, cam);
    }
    this.loose = [];
    if (hl.loose) this.drawLoose(store, cam, hl.mode);
    if (far) last(); // the bars of small cells would bury the names of the cities
    if (hl.offered.length) this.markCells(cam, [...hl.offered], OFFERED, 0.42, 2.5);
    if (hl.site) this.drawSite(cam, hl.site);
    return battles;
  }

  // ---- What is on the way ----

  /** Ways without a railway that products went along in the last tick. The railways are under them (rails.ts). */
  private drawRoads(store: Store, cam: Camera) {
    const c = this.ctx;
    const { sites } = this.geo!;
    const paths = { open: new Path2D(), full: new Path2D() };
    const arrows: { x: number; y: number; angle: number; color: string }[] = [];
    let any = false;
    for (const s of store.segments) {
      if (s.railway) continue;
      const [a, z] = [cam.toScreen(sites[s.a]), cam.toScreen(sites[s.b])];
      if (this.lineOff(a, z)) continue;
      any = true;
      const state = isFullWay(s.flow, s.capacity) ? "full" : "open";
      paths[state].moveTo(a.x, a.y);
      paths[state].lineTo(z.x, z.y);
      const angle = Math.atan2(z.y - a.y, z.x - a.x) + (s.flow < 0 ? Math.PI : 0);
      arrows.push({ x: (a.x + z.x) / 2, y: (a.y + z.y) / 2, angle, color: RAIL_COLORS[state] });
    }
    if (!any) return;
    c.save();
    c.lineCap = "butt";
    for (const state of ["open", "full"] as const) {
      c.strokeStyle = "rgba(255, 255, 255, 0.75)";
      c.lineWidth = 3.5;
      c.stroke(paths[state]);
      c.setLineDash([5, 3]);
      c.strokeStyle = RAIL_COLORS[state];
      c.lineWidth = 2;
      c.stroke(paths[state]);
      c.setLineDash([]);
    }
    c.restore();
    if (this.typical * cam.scale >= ARROW_CELL) for (const { x, y, angle, color } of arrows) this.arrow(x, y, angle, 5, color);
  }

  private arrow(x: number, y: number, angle: number, size: number, color: string) {
    const c = this.ctx;
    c.save();
    c.translate(x, y);
    c.rotate(angle);
    c.beginPath();
    c.moveTo(size, 0);
    c.lineTo(-size * 0.7, size * 0.85);
    c.lineTo(-size * 0.7, -size * 0.85);
    c.closePath();
    c.fillStyle = color;
    c.fill();
    c.lineWidth = 1;
    c.strokeStyle = "#ffffff";
    c.stroke();
    c.restore();
  }

  /** The whole way of everything that comes to the chosen province of the player's, and that leaves it. */
  private drawSends(store: Store, cam: Camera, province: number) {
    if (province < 0 || !store.provinces[province]?.own) return;
    const ends = (s: Send) => [s.path[0], s.path[s.path.length - 1]];
    for (const [color, mine] of [[GOING, (s: Send) => ends(s)[0] === province], [COMING, (s: Send) => ends(s)[1] === province]] as const) {
      const c = this.ctx;
      const sends = store.sends.filter(mine);
      if (!sends.length) continue;
      // Those that stand still are dashed, and lie below those that move.
      for (const moves of [false, true]) {
        const way = new Path2D();
        for (const { path } of sends.filter((s) => s.moved > 0 === moves)) {
          path.forEach((p, i) => {
            const s = cam.toScreen(this.geo!.sites[p]);
            if (i) way.lineTo(s.x, s.y);
            else way.moveTo(s.x, s.y);
          });
        }
        c.save();
        c.lineCap = moves ? "round" : "butt";
        c.lineJoin = "round";
        if (!moves) c.setLineDash([6, 8]);
        for (const [width, style] of [[9, "rgba(255, 255, 255, 0.85)"], [5, color]] as const) {
          c.lineWidth = moves ? width : width - 2;
          c.strokeStyle = style;
          c.stroke(way);
        }
        c.restore();
      }
      // Where each of them ends.
      for (const { path, moved } of sends) {
        if (moved <= 0) continue;
        const [from, to] = [path[path.length - 2], path[path.length - 1]].map((p) => cam.toScreen(this.geo!.sites[p]));
        const at = 0.7;
        this.arrow(from.x + (to.x - from.x) * at, from.y + (to.y - from.y) * at, Math.atan2(to.y - from.y, to.x - from.x), 9, color);
      }
    }
  }

  /** How much goes along a way, of how much it carries, once there is room between its provinces. */
  private drawAmounts(store: Store, cam: Camera) {
    const c = this.ctx;
    const { sites, spacing } = this.geo!;
    c.save();
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.lineJoin = "round";
    c.lineWidth = 3;
    c.strokeStyle = "rgba(255, 255, 255, 0.92)";
    // Clear of the numbers of the hubs and of each other: a full way has the first pick.
    const taken: Box[] = [];
    store.provinces.forEach((p, i) => {
      const cell = spacing[i] * cam.scale;
      if (p.hub <= 0 || !p.own || cell < AMOUNT_CELL) return;
      const s = cam.toScreen(sites[i]);
      if (!this.offScreen(s, cell)) taken.push({ x: s.x, y: s.y + facilityRow(cell, p.inBattle).middle + 6, w: cell * 0.9, h: 28 });
    });
    const full = (s: Segment) => isFullWay(s.flow, s.capacity);
    const near = store.segments.filter((s) => Math.min(spacing[s.a], spacing[s.b]) * cam.scale >= AMOUNT_CELL);
    for (const s of near.sort((x, y) => Number(full(y)) - Number(full(x)) || x.a - y.a || x.b - y.b)) {
      const cell = Math.min(spacing[s.a], spacing[s.b]) * cam.scale;
      const [a, z] = [cam.toScreen(sites[s.a]), cam.toScreen(sites[s.b])];
      if (this.lineOff(a, z)) continue;
      const text = `${whole(Math.abs(s.flow))}/${whole(s.capacity)}`;
      c.font = `700 ${Math.round(Math.max(10, Math.min(12, cell * 0.11)))}px ${FONT}`;
      // Beside the line, so that its arrow stays in sight.
      const flat = Math.abs(z.x - a.x) >= Math.abs(z.y - a.y);
      const [x, y] = [(a.x + z.x) / 2 + (flat ? 0 : c.measureText(text).width / 2 + 7), (a.y + z.y) / 2 - (flat ? 11 : 0)];
      const box = { x, y, w: c.measureText(text).width + 2, h: 12 };
      if (taken.some((other) => overlap(box, other))) continue;
      taken.push(box);
      c.strokeText(text, x, y);
      c.fillStyle = full(s) ? RAIL_COLORS.full : INK;
      c.fillText(text, x, y);
    }
    c.restore();
  }

  /** A flag on each province where products pile up first. */
  private drawRallies(store: Store, cam: Camera) {
    const c = this.ctx;
    for (const p of store.supply.rally) {
      const cell = this.geo!.spacing[p] * cam.scale;
      const s = cam.toScreen(this.geo!.sites[p]);
      if (this.offScreen(s, cell)) continue;
      const r = Math.max(7, Math.min(14, cell * 0.16));
      const x = s.x + Math.min(cell * 0.3, 30);
      const y = s.y - Math.min(cell * 0.1, 8);
      c.save();
      c.lineJoin = c.lineCap = "round";
      c.beginPath();
      c.moveTo(x, y + r);
      c.lineTo(x, y - r);
      c.lineTo(x + r * 1.2, y - r * 0.5);
      c.lineTo(x, y);
      c.strokeStyle = "#ffffff";
      c.lineWidth = 5;
      c.stroke();
      c.fillStyle = COMING;
      c.fill();
      c.strokeStyle = INK;
      c.lineWidth = 1.8;
      c.stroke();
      c.restore();
    }
  }

  // ---- Building ----

  /** Railways being built, from one end as far as they have got, and a dial for each other work. */
  private drawWorks(store: Store, cam: Camera) {
    const c = this.ctx;
    const geo = this.geo!;
    const { building } = store;
    const works = [...building.current(), ...building.leftovers()];
    c.save();
    c.lineCap = "round";
    for (const w of works) {
      if (w.kind !== WorkKind.RAIL && w.kind !== WorkKind.DEMOLISH_RAIL) continue;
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
      const color = w.paused ? "#c8c2b8" : tearsDown(w.kind) ? RAZING : building.byList(w) ? BY_LIST : BUILDING;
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
      if (w.kind === WorkKind.RAIL || w.kind === WorkKind.DEMOLISH_RAIL) continue;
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
        const razes = tearsDown(kind);
        const color = razes ? RAZING : building.byList(group[0]) ? BY_LIST : BUILDING;
        const jobs = building.jobs(group);
        const sum = (f: (j: (typeof jobs)[number]) => number) => jobs.reduce((n, j) => n + f(j), 0);
        const t = sum((j) => j.total) > 0 ? sum((j) => j.done) / sum((j) => j.total) : 0;
        c.beginPath();
        c.arc(x, y, r + 1.5, 0, Math.PI * 2);
        c.fillStyle = "#ffffff";
        c.fill();
        c.beginPath();
        c.arc(x, y, r, 0, Math.PI * 2);
        c.fillStyle = group.every((w) => w.paused) ? "#c8c2b8" : razes ? "#f3c4c6" : color === BY_LIST ? "#bfe6ea" : "#f3d9b4";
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

  /**
   * The areas of operations, the direct moves of armies and the preview of an order, on a sheet of
   * their own: they cover hundreds of cells and change with the orders, not with every frame.
   */
  private drawOrders(store: Store, cam: Camera, hl: Highlight) {
    const key = this.ordersKey(store, hl);
    if (!key) {
      this.ordersOf = [];
      return;
    }
    const { orders, width, height, dpr, ctx } = this;
    const same = key.length === this.ordersOf.length && key.every((n, i) => n === this.ordersOf[i]);
    const held = same && orders.holds(cam, width, height, dpr);
    // Stretched along with the ground, where it covers the screen.
    if (!held && !(same && this.ground.stretched && dpr === orders.dpr && orders.covers(cam, width, height, this.geo!.bounds))) {
      orders.place(cam, width, height, dpr);
      this.ordersOf = key;
      orders.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      orders.ctx.clearRect(0, 0, orders.width, orders.height);
      [this.ctx, this.width, this.height] = [orders.ctx, orders.width, orders.height];
      try {
        this.drawOperations(store, orders.cam, hl);
      } finally {
        [this.ctx, this.width, this.height] = [ctx, width, height];
      }
    }
    orders.show(ctx, cam);
  }

  /** Everything `drawOperations` draws from, as numbers: the sheet is painted again when one differs. Null when there is nothing to draw. */
  private ordersKey(store: Store, hl: Highlight): number[] | null {
    const key = [["political", "terrain", "economy"].indexOf(hl.mode), hl.army, hl.picked.size, ...hl.picked];
    const list = (ids: readonly number[]) => {
      key.push(ids.length);
      for (const id of ids) key.push(id);
    };
    const mission = (m: Mission) => {
      key.push(m.kind, m.borders.length);
      for (const { friendly, hostile } of m.borders) key.push(friendly, hostile);
      list(m.targets);
      list(m.territory);
      list(m.ports);
      list(m.coast);
    };
    const start = key.length;
    for (const army of hl.armies) {
      if (!army.queue.length && army.destination === undefined) continue;
      key.push(army.id, store.corpsNumber(army.id), Number(army.field), Number(!!store.holderOf(army)), army.destination ?? -1, army.queue.length);
      list(army.waypoints);
      army.queue.forEach(mission);
      for (const sectors of [army.sectors, army.pins]) {
        key.push(sectors.length);
        for (const { province, corps } of sectors) key.push(province, corps, store.corpsNumber(corps));
      }
      if (army.id === hl.army && army.queue[0]?.kind === MissionKind.FRONT) list([...unmanned(store, army)]);
    }
    if (hl.stroke) {
      key.push(-2, Number(hl.stroke.invalid), hl.stroke.index, hl.stroke.mission && !hl.stroke.invalid ? -1 : hl.hover);
      if (hl.stroke.mission) mission(hl.stroke.mission);
    }
    return key.length > start ? key : null;
  }

  private drawOperations(store: Store, cam: Camera, hl: Highlight) {
    const c = this.ctx;
    for (const army of hl.armies) {
      const selected = army.id === hl.army;
      if (hl.mode === "economy" && !hl.army) continue; // the targets of all would cover the railways
      if (hl.army && !selected && !hl.picked.has(army.id)) continue;
      c.save();
      if (!selected) c.globalAlpha = store.holderOf(army) ? THEIRS : 0.75;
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
          this.drawFront(store, cam, mission, color, selected ? 5 : 3, i > 0,
            i ? undefined : army, !i && selected ? unmanned(store, army) : undefined);
        } else {
          if (mission.territory.length) this.markCells(cam, mission.territory, color, 0.1, 0);
          this.markTargets(cam, mission.targets, color, (selected ? 0.75 : 0.5) * (i ? 0.6 : 1), selected ? 2 : 1, i > 0);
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
      else if (mission.kind === MissionKind.FRONT) this.drawFront(store, cam, mission, "#ffffff", 3, false);
      else {
        if (mission.territory.length) this.markCells(cam, mission.territory, "#ffffff", 0.12, 0);
        this.markTargets(cam, mission.targets, "#ffffff", 0.85, 2);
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

  /** Land to be taken or held, striped so that whose it is still shows. */
  private markTargets(cam: Camera, cells: number[], color: string, alpha: number, width: number, dashed = false) {
    const pattern = stripes(this.ctx, color);
    // The stripes lie on the map and move along with it.
    const o = cam.toScreen({ x: 0, y: 0 });
    pattern.setTransform(new DOMMatrix().translate(o.x % STRIPES, o.y % STRIPES));
    this.markCells(cam, cells, color, alpha, width, dashed, pattern);
  }

  private markCells(
    cam: Camera, cells: number[], color: string, alpha: number, width: number, dashed = false, fill: string | CanvasPattern = color,
  ) {
    const c = this.ctx;
    const geo = this.geo!;
    const path = new Path2D();
    for (const p of cells) {
      if (!geo.cells[p]?.length) continue;
      // Each cell is closed on a path of its own: to close one, the browser measures the whole path it
      // is on, so that a thousand cells closed on one path take some fifteen times as long.
      const cell = new Path2D();
      geo.cells[p].forEach((v, i) => {
        const s = cam.toScreen(v);
        if (i === 0) cell.moveTo(s.x, s.y);
        else cell.lineTo(s.x, s.y);
      });
      cell.closePath();
      path.addPath(cell);
    }
    c.save();
    c.fillStyle = fill;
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

  /** Draw the mission's friendly-hostile edges, and the shore of the ports and the coast it guards: a line for a port, a thin one
   * for the rest. Corps colours show the field army's actual allocation. Dots mark positions without troops. */
  private drawFront(
    store: Store, cam: Camera, { borders, ports, coast }: Mission, color: string, width: number, dashed: boolean,
    army?: Army, empty?: Set<number>,
  ) {
    const sectors = new Map(army?.sectors.map(({ province, corps }) => [province, corps]));
    const pins = new Set(army?.pins.map((pin) => pin.province));
    const paths = new Map<string, Path2D>();
    const thin = new Map<string, Path2D>();
    const pathOf = (all: Map<string, Path2D>, friendly: number) => {
      const corps = sectors.get(friendly);
      const tint = army?.field && corps ? armyColor(store, corps) : color;
      let path = all.get(tint);
      if (!path) all.set(tint, (path = new Path2D()));
      return path;
    };
    const vacant = new Path2D();
    const pinned = new Path2D();
    const shores = (cells: readonly number[]) => cells.flatMap((friendly) =>
      (store.static!.lanes[friendly] ?? []).map((hostile) => ({ friendly, hostile })));
    for (const { friendly, hostile } of shores(coast)) {
      for (const b of this.segments.get(edgeKey(friendly, hostile, this.geo!.cells.length)) ?? []) {
        const a = cam.toScreen(b.a), z = cam.toScreen(b.b);
        if (this.lineOff(a, z)) continue;
        const path = pathOf(thin, friendly);
        path.moveTo(a.x, a.y);
        path.lineTo(z.x, z.y);
        if (pins.has(friendly)) pinned.rect((a.x + z.x) / 2 - 3, (a.y + z.y) / 2 - 3, 6, 6);
      }
    }
    for (const { friendly, hostile } of [...borders, ...shores(ports)]) {
      const key = edgeKey(friendly, hostile, this.geo!.cells.length);
      const path = pathOf(paths, friendly);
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
    c.lineWidth = Math.max(1, width / 3);
    for (const [tint, path] of thin) {
      c.strokeStyle = tint;
      c.stroke(path);
    }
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

  /** The counter of a division as drawn in the last frame, if it has one of its own. */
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

  /**
   * Every counter, "+N" box and marker whose middle is in a rectangle on the screen.
   * One that is drawn on a single one of them, without its middle, is about that one.
   */
  within({ x0, y0, x1, y1 }: Rect): Pick<HitBox, "hit" | "ids">[] {
    const inside = this.boxes.filter(({ x, y, w, h }) => x + w / 2 >= x0 && x + w / 2 <= x1 && y + h / 2 >= y0 && y + h / 2 <= y1);
    if (inside.length) return inside;
    const on = this.hit({ x: x0, y: y0 });
    return on && on === this.hit({ x: x1, y: y1 }) ? [this.boxes.find((b) => b.hit === on)!] : [];
  }

  /** Blinking outline of visible provinces in battle. Returns whether there are any. The swords are with the names. */
  private drawBattles(store: Store, cam: Camera, on: boolean): boolean {
    const c = this.ctx;
    const geo = this.geo!;
    let any = false;
    store.provinces.forEach((p, i) => {
      if (!p.visible || !p.inBattle) return;
      any = true;
      const cell = geo.spacing[i] * cam.scale;
      if (this.offScreen(cam.toScreen(geo.sites[i]), this.extents[i] * cam.scale + 4)) return;
      this.path(geo.cells[i], cam);
      c.lineJoin = "round";
      c.strokeStyle = on ? "#ff4632" : "rgba(150, 20, 10, 0.85)";
      // On the cells of a map seen whole, a line as heavy as close up would fill them.
      c.lineWidth = Math.min(1, Math.max(0.4, cell / NAMED_CELL)) * (on ? 4 : 2.5);
      c.stroke();
    });
    return any;
  }

  /** Counter size for a province cell of the given size in pixels. */
  private counterSize(cell: number): { w: number; h: number; gap: number } {
    const w = Math.round(Math.max(26, Math.min(46, cell * 0.3)));
    return { w, h: Math.round(w * 0.74), gap: 4 };
  }

  /** Where the counters go, and what they can be clicked by. */
  private placeCounters(store: Store, cam: Camera, hl: Highlight): Field {
    const geo = this.geo!;
    const st = this.st!;

    // Group by province; own divisions first, so that they are the last to be folded away.
    const by = new Map<number, Division[]>();
    for (const d of store.divisions) {
      if (d.province < 0 || d.province >= geo.sites.length) continue;
      let list = by.get(d.province);
      if (!list) by.set(d.province, (list = []));
      list.push(d);
    }

    const field: Field = { placed: [], folded: [], entries: [], fights: [], rows: new Map() };
    const { placed, folded, entries, fights } = field;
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
      const span = { top: s.y - h / 2 + Math.min(...rows.map((r) => r.dy)), bottom: s.y + h / 2 + Math.max(...rows.map((r) => r.dy)) };
      field.rows.set(prov, span);
      for (const { list, dy } of rows) {
        const shown = list.slice(0, shownCounters(list.length, fit));
        const items = shown.length + (shown.length < list.length ? 1 : 0);
        let x = s.x - (items * w + (items - 1) * gap) / 2;
        const y = s.y - h / 2 + dy;
        for (const d of shown) {
          let ox = 0;
          let oy = 0;
          const route = d.own ? this.routes.of(d) : undefined;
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
          folded.push({ province: prov, x, y, w, h, ids: rest.map((d) => d.id), selected: rest.some((d) => hl.selected.has(d.id)) });
        }
      }
    }

    // Far out the provinces overlap: the selected ones stay in sight, and under the pointer.
    const box = (p: PlacedCounter) => this.boxes.push({ x: p.x, y: p.y, w: p.w, h: p.h, hit: { division: p.d.id }, ids: [p.d.id] });
    for (const p of placed) if (!hl.selected.has(p.d.id)) box(p);
    for (const f of folded) this.boxes.push({ x: f.x, y: f.y, w: f.w, h: f.h, hit: { overflow: f.province }, ids: f.ids });
    for (const p of placed) if (hl.selected.has(p.d.id)) box(p);
    return field;
  }

  /** The corps in hand: the selected one, those of the selected field army, and the picked ones. */
  private inHand(hl: Highlight): Set<number> {
    return new Set(hl.armies.filter((a) => a.id === hl.army || (hl.army && a.parent === hl.army) || hl.picked.has(a.id)).map((a) => a.id));
  }

  private drawCounters(store: Store, cam: Camera, hl: Highlight, { placed, folded, entries, fights }: Field) {
    const members = this.inHand(hl);
    this.drawWays(store, cam, hl, placed, members);
    for (const e of entries) this.drawEntry(cam, e.from, e.to, e.row);
    for (const f of fights) this.drawClash(f.x, f.from, f.to);
    const draw = (p: PlacedCounter) => {
      if (this.offScreen({ x: p.x + p.w / 2, y: p.y + p.h / 2 }, p.w)) return;
      if (p.d.own && members.has(p.d.army)) this.drawArmyMark(p.x, p.y, p.w, p.h, armyColor(store, p.d.army));
      this.drawCounter(p.d, p.x, p.y, p.w, p.h, hl.selected.has(p.d.id), store.afloat(p.d), p.d.own && !store.isMine(p.d));
      this.drawState(this.stateOf(store, p.d), p.x + p.w - 2, p.y + 1, Math.round(Math.max(6, p.w * 0.21)));
    };
    for (const p of placed) if (!hl.selected.has(p.d.id)) draw(p);
    for (const f of folded) if (!this.offScreen(f, f.w)) this.drawFolded(f.x, f.y, f.w, f.h, f.ids.length, f.selected);
    for (const p of placed) if (hl.selected.has(p.d.id)) draw(p);
  }

  /**
   * Where the divisions go: their posts, the ways they walk and what is queued after those. Of a crowd only the roads
   * that it takes: those in hand and the others are told apart, so that a few selected ones are drawn in full among many.
   */
  private drawWays(store: Store, cam: Camera, hl: Highlight, placed: readonly PlacedCounter[], members: ReadonlySet<number>) {
    const inHand = placed.filter((p) => this.isHeld(hl, members, p.d));
    const rest = placed.filter((p) => p.d.own && !this.isHeld(hl, members, p.d));
    // Only what crosses the screen counts: who comes closer sees each way again, though the corps walks all over the land.
    const beyond = new Map<Route, boolean>();
    const held = inHand.filter((p) => this.wayShows(cam, p, beyond));
    const others = rest.filter((p) => this.wayShows(cam, p, beyond));
    // The lines to their posts are not among the ways: many of them do not keep a few ways from being drawn in full.
    const posted = hl.army ? inHand.filter((p) => members.has(p.d.army) && this.postShows(cam, p)) : [];
    this.crowds = {
      held: isCrowd(this.crowds.held, held.length),
      others: isCrowd(this.crowds.others, others.length),
      posts: isCrowd(this.crowds.posts, posted.length),
    };
    const { crowds } = this;
    if (crowds.others) this.drawRoadsOf(cam, others, "rgba(255, 255, 255, 0.85)", 1.5);
    if (crowds.held) {
      // The selected ones last, over the others of their corps. Corps by their number: as they were placed, the colour
      // of a road that two of them share would change while they walk.
      for (const [army, some] of byCorps(held, (p) => (hl.selected.has(p.d.id) ? Infinity : p.d.army))) {
        this.drawRoadsOf(cam, some, army === Infinity ? CHOSEN : armyColor(store, army), army === Infinity ? 3 : 1.5);
      }
    }
    // The selected army's divisions: a thin line to the post they were given, when they are not there.
    if (!crowds.held && !crowds.posts) for (const p of posted) this.drawPost(store, cam, p);
    const full = [...(crowds.others ? [] : others), ...(crowds.held ? [] : held)];
    for (const selected of [false, true]) this.drawPaths(cam, full.filter((p) => hl.selected.has(p.d.id) === selected), selected);
    // What is queued after the path, with the numbers of the selected divisions' stops.
    const numbered = new Set<string>();
    const moves = new Map<number, Move[]>(); // of each division: a crowd may be ordered at once
    for (const m of hl.pending) moves.set(m.division, [...(moves.get(m.division) ?? []), m]);
    const queued = new Set<string>(); // those of a crowd that stand together and go on together have one line
    for (const p of placed) {
      if (!p.d.own) continue;
      const more = moves.get(p.d.id);
      if (p.route && !more && !p.d.waypoints.length) continue; // nothing after its path
      const stops = stopsOf(store, p.d, more);
      const selected = hl.selected.has(p.d.id);
      const key = stops.join(",");
      const known = !!p.route && stops[0] === p.d.path.at(-1);
      const from = known || stops[0] === p.d.province ? undefined : { x: p.x + p.w / 2, y: p.y + p.h / 2 };
      if (stops.length > 1 || (from && stops.length)) {
        if ((this.isHeld(hl, members, p.d) ? inHand : rest).length > IN_FULL) {
          const same = `${from ? p.d.province : ""} ${key} ${selected}`;
          if (queued.has(same)) continue;
          queued.add(same);
        }
        this.drawLegs(cam, stops, selected ? CHOSEN : "rgba(255, 255, 255, 0.7)", selected && !numbered.has(key), from);
        if (selected) numbered.add(key);
      }
    }
  }

  /** Whether any of the way that a division walks is on the screen. */
  private wayShows(cam: Camera, p: PlacedCounter, beyond: Map<Route, boolean>): boolean {
    const from = { x: p.x + p.w / 2, y: p.y + p.h / 2 };
    return !!p.route && shows(from, p.route, (point) => cam.toScreen(point), this.width, this.height, PATH_PAD, beyond);
  }

  /** Whether any of the line from a division to its post is on the screen. It has none where it stands at it. */
  private postShows(cam: Camera, { x, y, w, h, d }: PlacedCounter): boolean {
    const post = d.post === d.province ? undefined : this.geo!.sites[d.post];
    return !!post && crosses({ x: x + w / 2, y: y + h / 2 }, cam.toScreen(post), this.width, this.height, PATH_PAD);
  }

  private isHeld(hl: Highlight, members: ReadonlySet<number>, d: Division): boolean {
    return hl.selected.has(d.id) || (!!hl.army && d.own && members.has(d.army));
  }

  /** The roads that these divisions walk, each once however many are on it, and a dot where they end with a head that points at it. */
  private drawRoadsOf(cam: Camera, placed: readonly PlacedCounter[], color: string, wide: number) {
    const { sites } = this.geo!;
    const segments = this.st!.geometry ? this.segments : undefined;
    // Once for each way: those that share one share the route.
    const ways = new Map(placed.map((p) => [p.route, p.d]));
    const { steps, arrivals } = roads(ways.values(), sites.length);
    const lines = new Path2D();
    for (const [from, to] of steps) {
      const a = cam.toScreen(sites[from]);
      const rest = movementRoute(sites, from, [to], segments).points.map((p) => cam.toScreen(p));
      if ([a, ...rest].slice(1).every((q, i) => this.lineOff([a, ...rest][i], q))) continue;
      lines.moveTo(a.x, a.y);
      for (const q of rest) lines.lineTo(q.x, q.y);
    }
    const c = this.ctx;
    c.lineCap = "round";
    c.lineJoin = "round";
    for (const [width, style] of [[wide + 2, "rgba(15, 18, 24, 0.55)"], [wide, color]] as const) {
      c.lineWidth = width;
      c.strokeStyle = style;
      c.stroke(lines);
    }
    const dots = new Path2D();
    const dotted = new Set<number>();
    for (const [from, to] of arrivals) {
      const { x, y } = cam.toScreen(sites[to]);
      if (this.offScreen({ x, y }, PATH_PAD)) continue;
      // A small head that points at the dot: along a road there is no telling which way they walk.
      const { crossing } = movementRoute(sites, from, [to], segments);
      const back = cam.toScreen(crossing ?? sites[from]);
      const far = Math.hypot(back.x - x, back.y - y) || 1;
      const [ux, uy] = [(back.x - x) / far, (back.y - y) / far];
      dots.moveTo(x + 5 * ux, y + 5 * uy);
      dots.lineTo(x + 12 * ux - 5 * uy, y + 12 * uy + 5 * ux);
      dots.lineTo(x + 12 * ux + 5 * uy, y + 12 * uy - 5 * ux);
      dots.closePath();
      if (dotted.has(to)) continue;
      dotted.add(to);
      dots.moveTo(x + 4, y);
      dots.arc(x, y, 4, 0, Math.PI * 2);
    }
    c.lineWidth = 2;
    c.strokeStyle = INK;
    c.stroke(dots);
    c.fillStyle = color;
    c.fill(dots);
  }

  // ---- Divisions from far ----

  /** One marker for the divisions of a faction that stand together, off the names of the cities and off each other. */
  private placeStacks(store: Store, cam: Camera, hl: Highlight, cities: readonly CityName[]): PlacedStack[] {
    const geo = this.geo!;
    const members = this.inHand(hl);
    // With the whole map in a corner of the screen, a few markers have to do.
    const closer = Math.min(1, cam.scale / cam.whole);
    const apart = STACK_APART / closer;
    const font = Math.round(12 * Math.max(0.75, closer));
    const known = store.divisions.filter((d) => d.province >= 0 && d.province < geo.sites.length);
    const marks = stacks(known, this.places.at(apart / cam.scale), geo.sites, (d) => store.isShip(d)).map((stack): PlacedStack => {
      const n = stack.members.length;
      const chosen = stack.members.filter((d) => hl.selected.has(d.id)).length;
      const text = chosen && chosen < n ? `${chosen}/${n}` : String(n);
      const size = stackSize(n, this.widthOf(text, stackFont(font)), font);
      if (stack.apart) size.w += size.h; // room for the bow and the stern
      const marked = stack.members.find((d) => d.own && members.has(d.army));
      return {
        ...cam.toScreen(stack.at), ...size, size: font, stack, text,
        selected: chosen > 0,
        mark: marked ? armyColor(store, marked.army) : null,
        theirs: !!store.charge && stack.members.every((d) => d.own && !store.isMine(d)),
      };
    });
    // Off the great factories too: they are what a march is for. In a corner of the screen there is
    // no room for that.
    const works = closer < 0.9 ? [] : store.provinces.flatMap((p, i): Box[] => {
      if (p.factory < GREAT_FACTORY) return [];
      const side = industrySide(geo.spacing[i] * cam.scale, p.factory) + 2;
      return [{ ...cam.toScreen(geo.sites[i]), w: side, h: side }];
    });
    const home = marks.map(({ x, y }) => ({ x, y }));
    if (this.slid.scale !== cam.scale) this.slid = { scale: cam.scale, by: new Map() };
    separate(marks, [...cities, ...works], STACK_SLIDE, marks.map((m) => this.slid.by.get(m.stack.key)));
    this.slid.by = new Map(marks.map((m, i) => [m.stack.key, { x: m.x - home[i].x, y: m.y - home[i].y }]));
    // The small ones over the large ones, and the selected ones last: over all others, and under the pointer.
    marks.sort((a, b) => Number(a.selected) - Number(b.selected) || b.w - a.w);
    for (const m of marks) {
      const own = m.stack.members[0].own;
      const ids = m.stack.members.map((d) => d.id);
      this.boxes.push({ x: m.x - m.w / 2, y: m.y - m.h / 2, w: m.w, h: m.h, hit: { stack: ids, own }, ids });
    }
    return marks;
  }

  private drawStacks(store: Store, cam: Camera, hl: Highlight, marks: readonly PlacedStack[]) {
    const geo = this.geo!;
    const c = this.ctx;
    const members = this.inHand(hl);
    // Ways start where a counter would be. In full only for what the player has in hand: of the
    // others a thin line shows that they walk, and where to.
    const inHand: PlacedCounter[] = [];
    const others = new Path2D();
    for (const d of store.divisions) {
      if (!d.own || d.province < 0 || d.province >= geo.sites.length) continue;
      const site = geo.sites[d.province];
      const route = this.routes.of(d);
      const at = cam.toScreen(route ? towards(site, geo.sites[d.path[0]], progressRatio(this.st!, d), route.crossing) : site);
      if (this.isHeld(hl, members, d)) inHand.push({ d, x: at.x, y: at.y, w: 0, h: 0, route });
      else if (route) {
        others.moveTo(at.x, at.y);
        for (const point of route.points) {
          const q = cam.toScreen(point);
          others.lineTo(q.x, q.y);
        }
      }
    }
    c.strokeStyle = "rgba(255, 255, 255, 0.75)";
    c.lineWidth = 1;
    c.stroke(others);
    this.drawWays(store, cam, hl, inHand, members);
    for (const m of marks) {
      if (this.offScreen(m, m.w)) continue;
      if (m.mark) this.drawArmyMark(m.x - m.w / 2, m.y - m.h / 2, m.w, m.h, m.mark);
      const key = `stack ${m.stack.faction} ${m.stack.apart} ${m.w} ${m.h} ${m.text} ${m.selected} ${m.theirs}`;
      this.stamps.put(key, m.x, m.y, m.w + 16, m.h + 16, (to) => paintStack(to, m));
      if (m.stack.members.some((d) => this.stateOf(store, d) === "fighting")) this.drawState("fighting", m.x + m.w / 2 - 1, m.y - m.h / 2 + 1, 6);
    }
  }

  /**
   * How many of the player's divisions stand at a hub in no corps: what is raised for none stays
   * there, with no orders, until the player takes it up.
   */
  private drawLoose(store: Store, cam: Camera, mode: MapMode) {
    const geo = this.geo!;
    const count = new Map<number, number>();
    for (const d of store.divisions) {
      if (d.own && groupOf(store, d) === 0 && store.isMine(d) && store.provinces[d.province]?.hub > 0) count.set(d.province, (count.get(d.province) ?? 0) + 1);
    }
    if (!count.size) return;
    const taken: Box[] = [
      ...this.boxes.map(({ x, y, w, h }) => ({ x: x + w / 2, y: y + h / 2, w, h })),
      ...this.names.filter((n) => n.text),
      ...this.facilityBoxes(store, cam, mode),
    ];
    for (const [province, n] of count) {
      const s = cam.toScreen(geo.sites[province]);
      const text = S.looseAt(n);
      const [w, h] = [Math.ceil(this.widthOf(text, LOOSE_FONT)) + 10, 18];
      if (this.offScreen(s, w)) continue;
      // Below the site if there is room, or else close around it. Where there is none the card of those in no corps has to do.
      const [down, aside] = [Math.max(20, geo.spacing[province] * cam.scale * 0.3), w / 2 + 14];
      const places = [[0, down], [0, -down], [aside, 0], [-aside, 0], [aside, down], [-aside, down], [aside, -down], [-aside, -down], [0, down + h], [0, -down - h]]
        .map(([x, y]) => ({ x: s.x + x, y: s.y + y, w, h }));
      const at = freePlace(places, taken);
      if (taken.some((b) => overlap(at, b))) continue;
      taken.push(at);
      this.loose.push({ ...at, province });
      this.stamps.put(`loose ${text}`, at.x, at.y, w + 4, 20, (to) => paintLoose(to, text, w));
    }
  }

  /** Where the marks of hubs and factories are, as drawMarkers and drawFacilities draw them. */
  private facilityBoxes(store: Store, cam: Camera, mode: MapMode): Box[] {
    const geo = this.geo!;
    const out: Box[] = [];
    store.provinces.forEach((p, i) => {
      if (p.hub <= 0 && p.factory <= 0) return;
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell + 32)) return;
      if (p.hub > 0 && !(mode === "economy" && p.own) && (cell >= 24 || mode === "economy")) {
        const r = Math.max(3, Math.min(6, cell * 0.05));
        const at = hubMarker(cell, p.factory, p.inBattle, r);
        out.push({ x: s.x + at.x, y: s.y + at.y, w: 2 * r + 2, h: 2 * r + 2 });
      }
      if (mode !== "economy") return;
      const { bar, factory } = facilityLayout(cell, p.hub > 0 && !!p.own, p.factory);
      const { h, middle } = facilityRow(cell, p.inBattle);
      if (bar) out.push({ x: s.x + (bar.left + bar.right) / 2, y: s.y + middle, w: bar.right - bar.left + 2 * BAR_FRAME, h: h + 2 * BAR_FRAME });
      if (factory) out.push({ x: s.x + factory.x, y: s.y + middle, w: 2 * factory.r, h: 2 * factory.r });
    });
    return out;
  }

  // ---- The state of a division ----

  /** What a division is doing, as far as the player can see. Of another faction's only a battle shows. */
  private stateOf(store: Store, d: Division): State | null {
    if (d.retreating) return null; // drawn see-through
    const p = store.provinces[d.province];
    if (!d.own) return p?.visible && p.inBattle ? "fighting" : null;
    const { what } = doing(store, d);
    if (what === "sailing") return "moving";
    if (what === "unfit" || what === "adrift") return "stranded"; // it stays so until the player does something
    return what === "fighting" || what === "moving" || what === "recovering" || what === "stranded" ? what : null;
  }

  /** A badge on the corner of a counter. */
  private drawState(state: State | null, x: number, y: number, r: number) {
    if (state) this.stamps.put(`state ${state} ${r}`, x, y, 2 * r + 4, 2 * r + 4, (to) => paintState(to, state, r));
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

  /** A cross on each sea where supplies were sunk of late. */
  private drawLosses(cam: Camera, lost: readonly number[]) {
    if (!lost.length) return;
    const c = this.ctx;
    const crosses = new Path2D();
    for (const p of lost) {
      const { x, y } = cam.toScreen(this.geo!.sites[p]);
      for (const side of [-1, 1]) {
        crosses.moveTo(x - 6, y - 6 * side);
        crosses.lineTo(x + 6, y + 6 * side);
      }
    }
    c.save();
    c.lineCap = "round";
    for (const [width, style] of [[6.5, "#ffffff"], [3.5, RAIL_COLORS.cut]] as const) {
      c.lineWidth = width;
      c.strokeStyle = style;
      c.stroke(crosses);
    }
    c.restore();
  }

  /** The way of an order that is not given yet: dotted, with a ring where they get on and one where they get off, and a cross where supplies were `lost`. */
  private drawCrossing(cam: Camera, ways: readonly Crossing[], lost: readonly number[]) {
    const c = this.ctx;
    const { sites } = this.geo!;
    const line = new Path2D();
    // Ways that come together go on as one: drawn twice the dots of one would fill the gaps of the other.
    const drawn = new Set<string>();
    for (const { from, path } of ways) {
      let [at, on] = [from, false];
      for (const to of path) {
        const step = `${at} ${to}`;
        const fresh = !drawn.has(step);
        drawn.add(step);
        if (fresh) {
          const { points } = movementRoute(sites, at, [to], this.st!.geometry ? this.segments : undefined);
          for (const p of on ? points : [sites[at], ...points]) {
            const s = cam.toScreen(p);
            if (on) line.lineTo(s.x, s.y);
            else line.moveTo(s.x, s.y);
            on = true;
          }
        }
        [at, on] = [to, fresh];
      }
    }
    c.save();
    c.lineCap = "round";
    c.lineJoin = "round";
    c.setLineDash([1, 7]);
    for (const [width, style] of [[6, INK], [3.5, CHOSEN]] as const) {
      c.lineWidth = width;
      c.strokeStyle = style;
      c.stroke(line);
    }
    c.setLineDash([]);
    this.drawLosses(cam, lost);
    for (const p of new Set(ways.flatMap(({ boards, lands }) => [boards, lands]))) {
      if (p < 0) continue;
      const s = cam.toScreen(sites[p]);
      c.beginPath();
      c.arc(s.x, s.y, 9, 0, Math.PI * 2);
      for (const [width, style] of [[5, INK], [2.5, CHOSEN]] as const) {
        c.lineWidth = width;
        c.strokeStyle = style;
        c.stroke();
      }
    }
    c.restore();
  }

  /** Remaining routes from the counters to their destinations, each kind of line in one stroke. */
  private drawPaths(cam: Camera, placed: readonly PlacedCounter[], selected: boolean) {
    if (!placed.length) return;
    const c = this.ctx;
    const under = new Path2D();
    const walking = new Path2D();
    const waiting = new Path2D();
    for (const p of placed) {
      const line = this.routeLine(cam, p);
      under.addPath(line);
      (p.d.retreating || p.d.halt !== Halt.UNSPECIFIED ? waiting : walking).addPath(line);
    }
    c.lineCap = "round";
    c.lineJoin = "round";
    c.strokeStyle = "rgba(15, 18, 24, 0.55)";
    c.lineWidth = selected ? 5 : 4;
    c.stroke(under);
    c.lineWidth = selected ? 2.5 : 1.75;
    c.setLineDash([7, 5]);
    c.strokeStyle = "rgba(255, 255, 255, 0.6)";
    c.stroke(waiting);
    c.strokeStyle = selected ? CHOSEN : "rgba(255, 255, 255, 0.85)";
    c.stroke(walking);
    c.setLineDash([]);
    c.lineWidth = 2;
    c.strokeStyle = "#ffffff";
    for (const p of placed) {
      const end = cam.toScreen(p.route!.points.at(-1)!);
      c.beginPath();
      c.arc(end.x, end.y, selected ? 6 : 5, 0, Math.PI * 2);
      c.fillStyle = factionColor(p.d.faction);
      c.fill();
      c.stroke();
    }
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

  private drawCounter(d: Division, x: number, y: number, w: number, h: number, selected: boolean, afloat: boolean, theirs: boolean) {
    const c = this.ctx;
    const type = this.st!.unitTypes[d.type];
    const pad = 3;
    const barH = Math.max(2, Math.round(h * 0.1));
    if (selected) {
      c.fillStyle = CHOSEN;
      roundRect(c, x - 4, y - 4, w + 8, h + 8, 6);
      c.fill();
    }
    // A retreating division is drawn see-through.
    c.globalAlpha = d.retreating ? 0.45 : 1;
    const boat = afloat && !type?.naval; // a division on its way stands on a hull
    this.stamps.put(`counter ${d.type} ${d.faction} ${w} ${boat} ${theirs}`, x + w / 2, y + h / 2, w + 24, h + 24, (to) => {
      const color = factionColor(d.faction);
      if (boat) {
        hull(to, w + 14, h / 2 - 3, 11, 9);
        to.fillStyle = color;
        to.fill();
        to.lineWidth = 1.5;
        to.strokeStyle = "#ffffff";
        to.stroke();
      }
      to.shadowColor = "rgba(0, 0, 0, 0.45)";
      to.shadowBlur = 4;
      to.shadowOffsetY = 1;
      to.fillStyle = theirs ? THEIR_PAPER : "#f4f1e9";
      roundRect(to, -w / 2, -h / 2, w, h, 3);
      to.fill();
      to.shadowColor = "transparent";
      to.lineWidth = 2.5;
      to.strokeStyle = color;
      to.stroke();
      // Unit type letter.
      const textH = h - 2 * pad - 2 * barH - 2;
      to.fillStyle = color;
      if (type?.naval) return paintShip(to, -h / 2 + pad + textH / 2, textH * 0.95);
      to.font = `700 ${Math.round(textH * 0.9)}px system-ui, "Malgun Gothic", sans-serif`;
      to.textAlign = "center";
      to.textBaseline = "middle";
      to.fillText((type?.key || "?").charAt(0).toUpperCase(), 0, -h / 2 + pad + textH / 2 + 1);
    });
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
    c.globalAlpha = 1;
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

  /**
   * What the economy map shows of stocks and factories, over the counters: how
   * full each of the player's hubs is, what lies elsewhere, and which of them a
   * battle or a full province has stopped. Other factions' hubs show only that
   * they are there, like on every map.
   */
  private drawFacilities(store: Store, cam: Camera) {
    const c = this.ctx;
    const geo = this.geo!;
    store.provinces.forEach((p, i) => {
      const pile = this.pile(p);
      if (p.hub <= 0 && p.factory <= 0 && !pile) return;
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell + 32)) return;
      const halted = p.inBattle;
      const full = p.factory > 0 && !halted && store.isFull(p);
      const row = facilityRow(cell, halted);
      const { middle } = row;
      // Outside a hub there is room for little: a thinner bar, and only on cells with room for it.
      const h = pile ? row.h * 0.6 : row.h;
      const y = s.y + middle - h / 2;
      const stock = p.hub > 0 ? !!p.own : pile && cell >= FACTORY_CELL;
      const { bar, factory, dot } = facilityLayout(cell, stock, p.factory);
      if (dot) {
        c.fillStyle = halted ? "#b9b2a6" : full ? RAIL_COLORS.full : FACTORY;
        c.strokeStyle = "#ffffff";
        c.lineWidth = 1;
        c.beginPath();
        c.rect(s.x + dot.x - dot.r, s.y + middle + dot.y - dot.r, 2 * dot.r, 2 * dot.r);
        c.fill();
        c.stroke();
      }
      if (factory) this.drawFactory(s.x + factory.x, s.y + middle, factory, p.factory, halted, full);
      if (!bar) return;
      const [x, w] = [s.x + bar.left, bar.right - bar.left];
      const most = store.storage(p);
      const share = most > 0 ? Math.max(0, Math.min(1, p.own!.stock / most)) : 0;
      c.fillStyle = "#14181d";
      c.fillRect(x - 1.5, y - 1.5, w + 3, h + 3);
      // A hub below a tenth is orange all over: a sliver of it would not show.
      const low = !halted && !pile && share < 0.1;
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
      const text = pile ? whole(p.own!.stock) : `${whole(p.own!.stock)} / ${whole(most)}`;
      c.font = `700 ${Math.round(Math.max(10, Math.min(13, cell * 0.13)))}px system-ui, "Malgun Gothic", sans-serif`;
      // Only where a full hub's numbers fit: they would cover the names next to it.
      if (!pile && c.measureText(`${whole(most)} / ${whole(most)}`).width > cell * 1.2) return;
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

  /** Whether products lie in a province of the player's that has no hub. */
  private pile(p: ProvinceState): boolean {
    return p.hub <= 0 && !!p.own && p.own.stock >= LEAST_PILE;
  }

  /** A factory: a wall under a saw-tooth roof, with its level. Pale while a battle has stopped it, the colour of a full way while there is no room. */
  private drawFactory(x: number, y: number, at: { r: number; font: number; numbered: boolean }, level: number, halted: boolean, full = false) {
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
    c.fillStyle = halted ? "#b9b2a6" : full ? RAIL_COLORS.full : FACTORY;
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

  /** The cells where the orders of the selected organization have their numbers. */
  private numberedCells(hl: Highlight): Set<number> {
    const army = hl.armies.find((a) => a.id === hl.army);
    if (!army) return new Set();
    const stops = army.destination === undefined ? [] : [army.destination, ...army.waypoints];
    return new Set([...orderMarkers(army.queue, -1).map(({ province }) => province), ...stops]);
  }

  /**
   * Factories on the maps that are not about the economy, so that a target worth taking shows there
   * too: a square as large as the factory on small cells, the icon with its level on larger ones.
   * They are public, also out of sight. On the economy map only those on cells too small for its own marks.
   */
  private drawIndustry(store: Store, cam: Camera, shown: (province: number) => boolean, bars: boolean) {
    const c = this.ctx;
    const geo = this.geo!;
    store.provinces.forEach((p, i) => {
      if (p.factory <= 0 || !shown(i)) return;
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell + 32)) return;
      const { factory } = facilityLayout(cell, false, p.factory);
      const { middle } = facilityRow(cell, p.visible && p.inBattle);
      if (factory?.numbered) return this.drawFactory(s.x + factory.x, s.y + middle, factory, p.factory, false);
      const side = industrySide(cell, p.factory);
      const x = Math.round(s.x + (factory ? factory.x : 0) - side / 2);
      // On top of the bar that the economy map draws for the stock of a hub.
      const bar = bars && p.own && p.hub > 0 ? facilityRow(cell, p.inBattle).top - side / 2 - 3 : 0;
      const y = Math.round(s.y + (factory ? middle : bar) - side / 2);
      c.fillStyle = "#ffffff";
      c.fillRect(x - 1, y - 1, side + 2, side + 2);
      c.fillStyle = FACTORY;
      c.fillRect(x, y, side, side);
    });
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
      const at = hubMarker(cell, view.factory, view.inBattle, r);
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

  /** Ports, on the shore where they open to the sea. From far the map has no room for them. */
  private drawPorts(store: Store, cam: Camera) {
    const c = this.ctx;
    const { sites, spacing } = this.geo!;
    const st = this.st!;
    this.ports = [];
    c.save();
    c.lineCap = "round";
    store.provinces.forEach((view, i) => {
      if (view.hub <= 0) return;
      const cell = spacing[i] * cam.scale;
      if (cell < PORT_CELL || this.offScreen(cam.toScreen(sites[i]), 2 * cell)) return; // the shore is about a cell away
      const sea = st.harborSea(i);
      if (sea < 0) return;
      const shore = movementRoute(sites, i, [sea], st.geometry ? this.segments : undefined).crossing;
      const { x, y } = cam.toScreen(shore ?? { x: (sites[i].x + sites[sea].x) / 2, y: (sites[i].y + sites[sea].y) / 2 });
      const r = Math.max(6, Math.min(11, cell * 0.1));
      if (this.offScreen({ x, y }, r)) return;
      this.ports.push(i);
      c.beginPath();
      c.arc(x, y, r, 0, Math.PI * 2);
      c.fillStyle = PORT;
      c.fill();
      c.lineWidth = 1.2;
      c.strokeStyle = "#ffffff";
      c.stroke();
      // An anchor: the shank, the stock across it, and the arms below.
      c.lineWidth = Math.max(1.2, r * 0.18);
      c.beginPath();
      c.moveTo(x, y - r * 0.6);
      c.lineTo(x, y + r * 0.6);
      c.moveTo(x - r * 0.3, y - r * 0.3);
      c.lineTo(x + r * 0.3, y - r * 0.3);
      c.moveTo(x + r * 0.55, y + r * 0.1);
      c.arc(x, y + r * 0.05, r * 0.55, 0, Math.PI);
      c.stroke();
    });
    c.restore();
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
  private namedCities(store: Store, cam: Camera, far: boolean): { shown: CityName[]; font: string } {
    const geo = this.geo!;
    const st = this.st!;
    const cell = this.typical * cam.scale;
    const size = Math.round(Math.min(16, Math.max(12, cell / 8)));
    const font = `700 ${size}px ${FONT}`;
    const closer = cam.scale / cam.whole;
    const cities: { id: number; level: number }[] = [];
    store.provinces.forEach(({ factory }, id) => {
      if (factory > 0 && st.provinces[id].name) cities.push({ id, level: factory });
    });
    const placed = ({ id, level }: { id: number; level: number }): CityName => {
      const s = cam.toScreen(geo.sites[id]);
      const across = geo.spacing[id] * cam.scale;
      const [w, h] = [this.widthOf(st.provinces[id].name, font) + 8, size + 4];
      if (!far) return { id, level, x: s.x, y: s.y - Math.max(size, across * 0.3), w, h };
      // Beside the mark of its factory, on the first side that is free: with the whole map in a
      // corner of the screen, the great cities stand within a name of each other.
      const off = industrySide(across, level) / 2 + 1;
      const beside = (across: number, down: number) => ({ x: s.x + across * (off + w / 2), y: s.y + down * (off + h / 2) });
      const others = [beside(1, 0), beside(-1, 0), beside(0, 1), beside(0.6, -1), beside(-0.6, -1), beside(0.6, 1), beside(-0.6, 1)];
      return { id, level, ...beside(0, -1), w, h, others };
    };
    // As many to a screen at every zoom, and fewer on a map smaller than the screen.
    const most = Math.ceil(CITIES * Math.max(0.5, closer, closer ** 2));
    return { font, shown: shownCities(cities, most, CITY_GAP * Math.min(1, closer ** 2), placed) };
  }

  /**
   * The names of provinces where there is room, around those of the cities. A name makes way for
   * counters: above or below those of its province. Where a battle goes on the swords stand beside it.
   */
  private placeNames(store: Store, cam: Camera, cities: { shown: readonly CityName[]; font: string }, field: Field, economy: boolean): PlacedName[] {
    const geo = this.geo!;
    const st = this.st!;
    const out: PlacedName[] = [];
    const great = new Map(cities.shown.map((city) => [city.id, city]));
    // What names keep clear of: the counters on the screen, factories, and the names that had to move.
    const taken: Box[] = this.boxes.map(({ x, y, w, h }) => ({ x: x + w / 2, y: y + h / 2, w, h })).filter((b) => !this.offScreen(b, b.w));
    store.provinces.forEach((view, i) => {
      if (view.factory <= 0 && view.hub <= 0 && !(economy && this.pile(view))) return;
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell)) return;
      const { middle } = facilityRow(cell, view.visible && view.inBattle);
      const { factory } = facilityLayout(cell, false, view.factory);
      // On the economy map the bar of the stock and its numbers take the whole row.
      if (economy) taken.push({ x: s.x, y: s.y + middle + 5, w: cell * 0.9, h: 26 });
      else if (factory?.numbered) {
        const w = 2 * factory.r + 2 * factory.font;
        taken.push({ x: s.x + factory.x - factory.r + w / 2, y: s.y + middle, w, h: 2 * factory.r });
      }
    });
    /** Those that cannot stay where they belong, to find their places once the others have theirs. */
    const moving: { name: PlacedName; r: number; row: { top: number; bottom: number } | undefined }[] = [];
    st.provinces.forEach((prov, i) => {
      const cell = geo.spacing[i] * cam.scale;
      const s = cam.toScreen(geo.sites[i]);
      if (this.offScreen(s, cell)) return; // a label is at most a cell wide
      const passable = st.terrains[prov.terrain]?.passable !== false;
      const view = store.provinces[i];
      const battle = view.visible && view.inBattle;
      const city = great.get(i);
      const size = Math.round(Math.min(15, Math.max(10, cell / 9)));
      const name: PlacedName = { id: i, text: "", font: "", city: !!city, over: false, x: s.x, y: s.y - cell * 0.3, w: 0, h: size };
      if (city) Object.assign(name, { text: prov.name, font: cities.font, x: city.x, y: city.y, w: city.w, h: city.h });
      else if (cell >= NAMED_CELL && (passable || this.waterLabels.has(i))) {
        const text = prov.name || (passable ? prov.key : "");
        const font = `600 ${size}px ${FONT}`;
        const w = this.widthOf(text, font);
        // Not where it is too crowded at this zoom, nor over the name of a city.
        if (text && w <= cell * 0.95 && !cities.shown.some((other) => other.id !== i && overlap({ x: s.x, y: name.y, w, h: size }, other))) {
          Object.assign(name, { text, font, w });
        }
      }
      if (!name.text && !battle) return;
      const row = field.rows.get(i);
      if (battle || (row && taken.some((b) => overlap(name, b)))) {
        moving.push({ name, r: battle ? Math.max(5, Math.min(9, cell * 0.07)) : 0, row });
      } else {
        name.over = taken.some((b) => overlap(name, b)); // a counter on its way past: the name stays readable
        out.push(name);
      }
    });
    for (const { x, y, w, h } of out) taken.push({ x, y, w, h });
    for (const { name, r, row } of moving) {
      const badge = r ? 2 * (r + 3) + 3 : 0; // the swords and the space after them
      const both = { x: name.x, y: name.y, w: name.w + badge, h: Math.max(name.h, badge && 2 * (r + 3)) };
      const places = row ? [{ ...both, y: row.top - both.h / 2 - 5 }, { ...both, y: row.bottom + both.h / 2 + 5 }] : [both];
      const at = freePlace(places, taken);
      taken.push(at);
      if (r) name.swords = { x: at.x - at.w / 2 + r + 3, y: at.y, r };
      out.push(Object.assign(name, { x: at.x + badge / 2, y: at.y, over: true }));
    }
    return out;
  }

  private drawNames(store: Store, names: readonly PlacedName[], on: boolean) {
    const st = this.st!;
    for (const { id, text, font, city, x, y, w, h, swords } of names) {
      if (text && !this.offScreen({ x, y }, w)) {
        const fill = !city && store.inFog(id) ? "#2a2d33" : INK;
        this.stamps.put(`${font}|${fill}|${text}`, x, y, w + 8, h + 10, (c) => {
          c.font = font;
          c.textAlign = "center";
          c.textBaseline = "middle";
          c.lineJoin = "round";
          c.lineWidth = city ? 3.5 : 3;
          c.strokeStyle = city ? "rgba(255, 255, 255, 0.85)" : "rgba(255, 255, 255, 0.75)";
          c.strokeText(text, 0, 0);
          c.fillStyle = fill;
          c.fillText(text, 0, 0);
        });
      }
      if (swords) {
        const { r } = swords;
        this.stamps.put(`swords ${r} ${on}`, swords.x, swords.y, 2 * r + 10, 2 * r + 10, (c) => drawSwords(c, 0, 0, r - 1, on));
      }
      // Terrain without a pattern is named in small letters instead.
      const t = st.terrains[st.provinces[id].terrain];
      if (!text || !t || t.key in TERRAIN_PATTERNS || h < 8 || w < 1) continue;
      const cell = this.geo!.spacing[id];
      if (cell * this.ground.scale < 70) continue;
      const small = `${Math.max(9, h - 3)}px ${FONT}`;
      const label = t.name || t.key;
      this.stamps.put(`${small}|${label}`, x, y + h, this.widthOf(label, small) + 4, h + 4, (c) => {
        c.font = small;
        c.textAlign = "center";
        c.textBaseline = "middle";
        c.fillStyle = "rgba(30, 30, 30, 0.55)";
        c.fillText(label, 0, 0);
      });
    }
  }
}

/** What a badge on a counter says. */
type State = "fighting" | "moving" | "recovering" | "stranded";

const STATE_COLORS: Record<State, string> = { fighting: "#d8291c", moving: "#2f6fd0", recovering: "#2f8f46", stranded: "#b8560f" };

/** The badge: crossed swords for a battle, an arrow for a march, a cross for recovery, "!" for none to be had. */
function paintState(c: CanvasRenderingContext2D, state: State, r: number) {
  c.beginPath();
  c.arc(0, 0, r, 0, Math.PI * 2);
  c.fillStyle = STATE_COLORS[state];
  c.fill();
  c.lineWidth = 1.25;
  c.strokeStyle = "#ffffff";
  c.stroke();
  const k = r * 0.5;
  c.lineCap = "round";
  c.lineJoin = "round";
  c.lineWidth = Math.max(1.5, r * 0.28);
  c.beginPath();
  const lines: Record<State, number[][]> = {
    fighting: [[-k, -k, k, k], [-k, k, k, -k]],
    moving: [[-k, 0, k, 0], [k * 0.1, -k * 0.9, k, 0, k * 0.1, k * 0.9]],
    recovering: [[-k * 1.1, 0, k * 1.1, 0], [0, -k * 1.1, 0, k * 1.1]],
    stranded: [[0, -k * 1.1, 0, k * 0.2], [0, k * 1.1, 0, k * 1.1]],
  };
  for (const line of lines[state]) {
    for (let i = 0; i < line.length; i += 2) {
      if (i) c.lineTo(line[i], line[i + 1]);
      else c.moveTo(line[i], line[i + 1]);
    }
  }
  c.stroke();
}

const stackFont = (size: number) => `700 ${size}px ${FONT}`;

function paintStack(c: CanvasRenderingContext2D, { stack, w, h, text, size, selected, theirs }: PlacedStack) {
  if (selected) {
    c.fillStyle = CHOSEN;
    roundRect(c, -w / 2 - 4, -h / 2 - 4, w + 8, h + 8, 8);
    c.fill();
  }
  c.fillStyle = factionColor(stack.faction);
  if (stack.apart) hull(c, w, -h / 2, h, h * 0.45);
  else roundRect(c, -w / 2, -h / 2, w, h, 5);
  c.fill();
  c.lineWidth = 3.5;
  c.strokeStyle = INK;
  c.stroke();
  c.lineWidth = 1.75;
  c.strokeStyle = theirs ? THEIR_PAPER : "#ffffff";
  c.stroke();
  c.font = stackFont(size);
  c.textAlign = "center";
  c.textBaseline = "middle";
  c.fillStyle = theirs ? THEIR_PAPER : "#ffffff";
  c.fillText(text, 0, 1);
}

/** The side of a ship, `w` wide at the deck, with its middle at 0. */
function hull(c: CanvasRenderingContext2D, w: number, top: number, h: number, slope: number) {
  c.beginPath();
  c.moveTo(-w / 2, top);
  c.lineTo(w / 2, top);
  c.lineTo(w / 2 - slope, top + h);
  c.lineTo(-w / 2 + slope * 0.7, top + h);
  c.closePath();
}

/** A warship from the side, `size` high, with its middle at 0, `y`. */
function paintShip(c: CanvasRenderingContext2D, y: number, size: number) {
  const w = size * 1.7;
  const deck = y + size * 0.08;
  hull(c, w, deck, size * 0.42, size * 0.3);
  c.fill();
  c.fillRect(-w * 0.2, deck - size * 0.26, w * 0.36, size * 0.28); // the bridge
  c.fillRect(-w * 0.06, deck - size * 0.52, w * 0.1, size * 0.3); // the funnel
  c.fillRect(w * 0.2, deck - size * 0.16, w * 0.24, size * 0.09); // the gun
}

const LOOSE_FONT = `700 11px ${FONT}`;

function paintLoose(c: CanvasRenderingContext2D, text: string, w: number) {
  c.fillStyle = "rgba(24, 33, 43, 0.9)";
  roundRect(c, -w / 2, -8, w, 16, 8);
  c.fill();
  c.lineWidth = 1.25;
  c.strokeStyle = "#f0c64a";
  c.stroke();
  c.font = LOOSE_FONT;
  c.textAlign = "center";
  c.textBaseline = "middle";
  c.fillStyle = "#fff6c8";
  c.fillText(text, 0, 1);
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
