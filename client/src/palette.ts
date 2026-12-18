// What the cells, the factions and the railways are coloured with.

import { type MapGeometry, zoneHues } from "./geometry";
import type { StaticInfo, Store } from "./store";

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

// Railways on the economy map, by what the player can do with them.
export const RAIL_COLORS = { open: "#2b6b4c", idle: "#5b534a", full: "#e2571e", cut: "#a3262b" };

export function factionColor(id: number): string {
  return id >= 1 ? FACTION_COLORS[(id - 1) % FACTION_COLORS.length] : NEUTRAL;
}

export function mix(hex: string, other: string, t: number): string {
  const a = parseInt(hex.slice(1), 16);
  const b = parseInt(other.slice(1), 16);
  const ch = (s: number) => Math.round(((a >> s) & 255) * (1 - t) + ((b >> s) & 255) * t);
  return `rgb(${ch(16)}, ${ch(8)}, ${ch(0)})`;
}

/** Works a colour out once for each faction: the map asks for every cell. */
function memo(f: (faction: number) => string): (faction: number) => string {
  const known: string[] = [];
  return (faction) => (known[faction] ??= f(faction));
}

/** Map fill for a controller: the faction colour lightened so that names stay readable. */
export const tinted = memo((controller) => (controller >= 1 ? mix(factionColor(controller), "#ffffff", 0.28) : NEUTRAL));
/** The same on the economy map, for land that is not the player's. */
const greyed = memo((controller) => mix(factionColor(controller), "#8a8a8a", 0.55));

const zoneColor = (hue: number) => `hsl(${hue.toFixed(1)}, 42%, 72%)`;

// ---- Terrain patterns ----

type PatternPainter = (c: CanvasRenderingContext2D, size: number) => void;

// Keyed by terrain key from the data. Plains are left plain on purpose;
// keys not listed here are named in small letters on the map instead.
export const TERRAIN_PATTERNS: Record<string, PatternPainter | null> = {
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

/** The fog over land out of sight, and how much of what is under it goes: less where the map is not about who holds the land. */
const FOG = "#0c1018";
const fogDepth = (mode: MapMode) => (mode === "political" ? 0.42 : 0.26);

/** The lines over land in the fog, on a tile as large as those of the terrain. */
function hatch(c: CanvasRenderingContext2D, size: number) {
  c.strokeStyle = "rgba(0, 0, 0, 0.22)";
  c.lineWidth = 1;
  c.beginPath();
  for (let x = 0; x < size; x += 8) {
    for (let y = 0; y < size; y += 8) {
      c.moveTo(x, y + 8);
      c.lineTo(x + 8, y);
    }
  }
  c.stroke();
}

/** How far apart the stripes over the land of an order are, in pixels. */
export const STRIPES = 14;
const striped = new Map<string, CanvasPattern>();

/**
 * Stripes over land that an order is to take. Between them the land keeps the colour of who holds
 * it: a wash of one colour over another makes a third that stands for nobody. They lean the other
 * way than the lines of the fog, and each has a dark side, to be seen on land of their own colour.
 */
export function stripes(ctx: CanvasRenderingContext2D, color: string): CanvasPattern {
  let pattern = striped.get(color);
  if (!pattern) {
    pattern = makePattern(ctx, (c, size) => {
      for (const [side, width, shift] of [["rgba(15, 18, 24, 0.4)", 1, 1.7], [color, 2, 0]] as const) {
        c.strokeStyle = side;
        c.lineWidth = width;
        c.beginPath();
        for (let x = -size; x <= size; x += size) {
          c.moveTo(x - 2 + shift, -2);
          c.lineTo(x + size + 2 + shift, size + 2);
        }
        c.stroke();
      }
    }, STRIPES)!;
    striped.set(color, pattern);
  }
  return pattern;
}

const TILE = 24;

/** The colours and patterns of one map. */
export class Palette {
  /** By terrain ID; null for a terrain without one. */
  patterns: (CanvasPattern | null)[] = [];
  private readonly dimmed = new Map<string, string>();
  private readonly fogPatterns = new Map<string, CanvasPattern>();
  private geo: MapGeometry | null = null;
  private st: StaticInfo | null = null;
  /** The gathering zones of the view they were last worked out for. */
  private zones: { provinces: unknown; tick: number; hue: Map<number, string> } | null = null;

  constructor(private readonly ctx: CanvasRenderingContext2D) {}

  setMap(geo: MapGeometry, st: StaticInfo) {
    this.geo = geo;
    this.st = st;
    this.zones = null;
    this.fogPatterns.clear();
    this.patterns = st.terrains.map((t) => {
      const p = TERRAIN_PATTERNS[t.key];
      return p ? makePattern(this.ctx, p, TILE) : null;
    });
  }

  /** What a cell is filled with: by mode the controller, the terrain or the gathering zone, or water. */
  cell(store: Store, id: number, mode: MapMode): string {
    const terrain = this.st!.terrains[this.st!.provinces[id].terrain];
    const view = store.provinces[id];
    if (terrain?.passable === false) return terrain.key === "sea" ? SEA : WATER;
    if (mode === "terrain") return TERRAIN_COLORS[terrain?.key ?? ""] ?? NEUTRAL;
    if (mode === "political") return tinted(view?.controller ?? 0);
    if (!view?.own) return greyed(view?.controller ?? 0);
    return view.own.zone >= 0 ? this.zoneFill(store, view.own.zone) : "#8d877c";
  }

  /** A colour as it is seen through the fog. */
  fogged(color: string, mode: MapMode): string {
    const key = `${mode} ${color}`;
    let dim = this.dimmed.get(key);
    if (!dim) {
      this.ctx.fillStyle = color;
      const hex = String(this.ctx.fillStyle); // #rrggbb, however it was written
      this.dimmed.set(key, (dim = mix(hex, FOG, fogDepth(mode))));
    }
    return dim;
  }

  /** The pattern of a terrain (-1 = none) as it is seen through the fog, with the lines of the fog. */
  fogPattern(terrain: number, mode: MapMode): CanvasPattern {
    const key = `${terrain} ${mode}`;
    let pattern = this.fogPatterns.get(key);
    if (!pattern) {
      const paint = TERRAIN_PATTERNS[this.st!.terrains[terrain]?.key ?? ""];
      pattern = makePattern(this.ctx, (c, size) => {
        paint?.(c, size);
        // Over a colour that is in the fog already this comes out as the fog over both.
        c.globalCompositeOperation = "source-atop";
        c.globalAlpha = fogDepth(mode);
        c.fillStyle = FOG;
        c.fillRect(0, 0, size, size);
        c.globalCompositeOperation = "source-over";
        c.globalAlpha = 1;
        hatch(c, size);
      }, TILE)!;
      this.fogPatterns.set(key, pattern);
    }
    return pattern;
  }

  /**
   * The colour of the zone that gathers at a hub, apart from its neighbours'.
   * Zones change with the front, so they are worked out again once per view;
   * a hub keeps its place in the order, and so mostly its colour.
   */
  zoneFill(store: Store, hub: number): string {
    if (this.zones?.provinces !== store.provinces || this.zones.tick !== store.tick) {
      const hubs = store.provinces.flatMap((p, i) => (p.hub > 0 ? [i] : []));
      const order = new Map(hubs.map((h, k) => [h, k + 1]));
      const zone = (i: number) => order.get(store.provinces[i].own?.zone ?? -1) ?? 0;
      const touching = this.geo!.borders.flatMap((b): [number, number][] => (b.q < 0 ? [] : [[zone(b.p), zone(b.q)]]));
      const hues = zoneHues(hubs.length, touching);
      this.zones = {
        provinces: store.provinces,
        tick: store.tick,
        hue: new Map(hubs.map((h, k) => [h, zoneColor(hues[k + 1])])),
      };
    }
    return this.zones.hue.get(hub) ?? zoneColor(0);
  }
}
