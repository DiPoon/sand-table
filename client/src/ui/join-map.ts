// The map on the join screen: where each nation is and how far it reaches, before one is chosen.
// It shows the start of the scenario (GET /api/map), whatever has happened in the match since.

import { fromBinary } from "@bufbuild/protobuf";
import { StaticDataSchema } from "../gen/sandtable/v1/sandtable_pb";
import { geometryFor, type MapGeometry, type Point } from "../geometry";
import { factionColor, mix } from "../palette";
import { StaticInfo } from "../store";
import { el } from "./dom";

const SEA = "#33475a";
const NOBODY = "#5d6166";
const EDGE = "#10151b";

/** `scenario`: one of the menu, whichever the room has. */
export async function fetchMap(id: string, scenario: string, signal?: AbortSignal): Promise<StaticInfo> {
  const r = await fetch(`/api/map?id=${encodeURIComponent(id)}&scenario=${encodeURIComponent(scenario)}`, { signal, cache: "no-store" });
  if (!r.ok) throw new Error(`GET /api/map: ${r.status}`);
  return new StaticInfo(fromBinary(StaticDataSchema, new Uint8Array(await r.arrayBuffer())));
}

export class JoinMap {
  readonly canvas: HTMLCanvasElement;
  private readonly geo: MapGeometry;
  /** The land and the outline of each nation on the map, by its ID. 0 is land that is nobody's. */
  private readonly land: Path2D[];
  private readonly edges: Path2D[];
  /** The map in full colours, and the dimmed one a nation stands out from. Drawn once for a size. */
  private plain: HTMLCanvasElement | null = null;
  private dim: HTMLCanvasElement | null = null;
  private scale = 1;
  private corner: Point = { x: 0, y: 0 };
  private shown = 0;
  private readonly resized: ResizeObserver;

  constructor(
    parent: HTMLElement,
    readonly st: StaticInfo,
    actions: {
      /** The pointer is over a nation's land, or 0. */
      over(faction: number): void;
      pick(faction: number): void;
    },
  ) {
    this.geo = geometryFor(st);
    const owners = st.factions.length + 1;
    this.land = Array.from({ length: owners }, () => new Path2D());
    this.edges = Array.from({ length: owners }, () => new Path2D());
    const owner = (p: number) => (p >= 0 && st.passable(p) ? st.provinces[p].startController : -1);
    // The cells are not closed: a fill closes them, and closePath takes longer the more there are on a path.
    this.geo.cells.forEach((cell, i) => {
      const path = this.land[owner(i)];
      if (!path || !cell.length) return;
      cell.forEach((p, k) => (k ? path.lineTo(p.x, p.y) : path.moveTo(p.x, p.y)));
    });
    for (const { p, q, a, b } of this.geo.borders) {
      const [here, there] = [owner(p), owner(q)];
      if (here === there) continue;
      for (const side of [here, there]) {
        this.edges[side]?.moveTo(a.x, a.y);
        this.edges[side]?.lineTo(b.x, b.y);
      }
    }

    this.canvas = el("canvas", "join-map", parent);
    this.canvas.addEventListener("contextrestored", () => this.layout()); // the kept pictures are blank too
    const at = (e: PointerEvent | MouseEvent) => {
      const r = this.canvas.getBoundingClientRect();
      const p = this.geo.find({ x: (e.clientX - r.left) / this.scale + this.corner.x, y: (e.clientY - r.top) / this.scale + this.corner.y });
      return Math.max(0, owner(p));
    };
    this.canvas.addEventListener("pointermove", (e) => {
      const faction = at(e);
      this.canvas.style.cursor = faction ? "pointer" : "";
      actions.over(faction);
    });
    this.canvas.addEventListener("pointerleave", () => actions.over(0));
    this.canvas.addEventListener("click", (e) => {
      const faction = at(e);
      if (faction) actions.pick(faction);
    });
    this.resized = new ResizeObserver(() => this.layout());
    this.resized.observe(this.canvas);
  }

  /** Makes a nation stand out, or none with 0. */
  show(faction: number) {
    if (faction === this.shown) return;
    this.shown = faction;
    this.draw();
  }

  /** The nation that stands out, for tests. */
  get showing(): number {
    return this.shown;
  }

  private layout() {
    const r = this.canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    if (r.width < 2 || r.height < 2) return;
    this.canvas.width = Math.round(r.width * dpr);
    this.canvas.height = Math.round(r.height * dpr);
    const { x0, y0, x1, y1 } = this.geo.bounds;
    this.scale = Math.min(r.width / (x1 - x0), r.height / (y1 - y0));
    this.corner = { x: (x0 + x1 - r.width / this.scale) / 2, y: (y0 + y1 - r.height / this.scale) / 2 };
    const sheet = (color: (faction: number) => string) => {
      const canvas = document.createElement("canvas");
      [canvas.width, canvas.height] = [this.canvas.width, this.canvas.height];
      const c = canvas.getContext("2d")!;
      c.fillStyle = SEA;
      this.place(c);
      c.fillRect(x0, y0, x1 - x0, y1 - y0);
      this.land.forEach((path, faction) => {
        c.fillStyle = faction ? color(faction) : mix(NOBODY, SEA, 0.35);
        c.fill(path);
      });
      c.strokeStyle = EDGE;
      c.lineWidth = 1 / this.scale;
      for (const path of this.edges) c.stroke(path);
      return canvas;
    };
    this.plain = sheet((faction) => mix(factionColor(faction), "#ffffff", 0.08));
    this.dim = sheet((faction) => mix(factionColor(faction), "#2a323b", 0.66));
    this.draw();
  }

  private place(c: CanvasRenderingContext2D) {
    const k = this.scale * (this.canvas.width / this.canvas.getBoundingClientRect().width);
    c.setTransform(k, 0, 0, k, -this.corner.x * k, -this.corner.y * k);
  }

  private draw() {
    const sheet = this.shown ? this.dim : this.plain;
    if (!sheet) return;
    const c = this.canvas.getContext("2d")!;
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.clearRect(0, 0, this.canvas.width, this.canvas.height);
    c.drawImage(sheet, 0, 0);
    if (!this.shown) return;
    this.place(c);
    c.fillStyle = mix(factionColor(this.shown), "#ffffff", 0.25);
    c.fill(this.land[this.shown]);
    c.lineJoin = c.lineCap = "round";
    for (const [width, color] of [[4, EDGE], [2, "#ffffff"]] as const) {
      c.lineWidth = width / this.scale;
      c.strokeStyle = color;
      c.stroke(this.edges[this.shown]);
    }
  }

  destroy() {
    this.resized.disconnect();
    this.canvas.remove();
  }
}
