// Draws a day of the record (history.ts) over the ground of the game: the front, the pockets, the towns, and the
// markers and names of armies, corps and divisions. From far the front and the names of the armies are what is
// read first; the divisions are dots there, and get their numbers as the map comes closer.

import { Camera, type Point } from "./geometry";
import { Ground } from "./ground";
import { type Corps, type Day, emptyStore, type Formation, type HistoryDivision, HistoryPalette, type Record1941, type Side, type Town } from "./history";
import { along, type Box, placeName, placeNumber, Taken } from "./history-layout";
import type { Store } from "./store";
import { corpsLabel, divisionLabel, formationLabel } from "./history-names";

const FONT = 'system-ui, "Malgun Gothic", sans-serif';
export const INK = "#15171b";
const HALO = "rgba(255, 255, 255, 0.88)";
export const FRONT_BEFORE = "#6f7378";
export const SIDE: Record<Side, string> = { axis: "#1d4788", soviet: "#9c2820" };
/** The markers of divisions by nation. The allies of either side have the colours the source gives them, or near them. */
export const NATION: Record<string, string> = {
  ger: "#2b5fae", fin: "#1f8a8a", rou: "#7a5230", hun: "#4d8a2c", svk: "#6b57c0", ita: "#94801a", sov: "#c03a30",
};
/** Pixels to a kilometre of the map from which on there are squares, corps, numbers and the names of provinces. */
const NEAR = { squares: 0.95, corps: 1.1, numbers: 1.2, provinces: 2.6 };

export type Mark = { division: HistoryDivision } | { formation: Formation } | { corps: Corps };

interface Laid<T> {
  what: T;
  box: Box;
  at: Point;
}

interface Layout {
  day: Day;
  scale: number;
  formations: Laid<Formation>[];
  corps: Laid<Corps>[];
  numbers: Laid<HistoryDivision>[];
  towns: { name: string; great: boolean; box: Box; at: Point }[];
}

const townFont = (great: boolean) => `${great ? 700 : 600} ${great ? 13 : 12}px ${FONT}`;
const mark = (d: HistoryDivision) => (d.kind === "armored" || d.kind === "motorized");
/** What is not a whole division, or not known for certain, is hollow. */
const hollow = (d: HistoryDivision) => d.states.some((s) => s !== "listed");

export class HistoryMap {
  readonly store: Store;
  private readonly ctx: CanvasRenderingContext2D;
  private readonly palette: HistoryPalette;
  private readonly ground: Ground;
  private layout: Layout | null = null;
  private day: Day | null = null;
  private before: Day | undefined;
  width = 0;
  height = 0;
  private dpr = 1;

  constructor(readonly canvas: HTMLCanvasElement, private readonly record: Record1941) {
    this.ctx = canvas.getContext("2d")!;
    this.store = emptyStore(record.st);
    this.palette = new HistoryPalette(this.ctx);
    this.palette.setMap(record.st);
    this.ground = new Ground(this.palette);
    this.ground.setMap(record.geo, record.st);
    canvas.addEventListener("contextrestored", () => this.ground.forget());
  }

  show(day: Day, before: Day | undefined) {
    [this.day, this.before] = [day, before];
    this.palette.show(day, before);
  }

  resize() {
    const r = this.canvas.getBoundingClientRect();
    [this.width, this.height, this.dpr] = [r.width, r.height, window.devicePixelRatio || 1];
    this.canvas.width = Math.round(r.width * this.dpr);
    this.canvas.height = Math.round(r.height * this.dpr);
  }

  private view = { x: 0, y: 0 };

  private inView({ x, y, w, h }: Box): boolean {
    const { view } = this;
    return x - w / 2 >= view.x && x + w / 2 <= view.x + this.width && y - h / 2 >= view.y && y + h / 2 <= view.y + this.height;
  }

  /** What has a name or a number on the map, and of the towns those whose name is all in view, for tests. */
  get shown(): { towns: string[]; formations: string[]; numbers: string[] } {
    return {
      formations: this.layout?.formations.map((l) => l.what.name) ?? [], numbers: this.layout?.numbers.map((l) => divisionLabel(l.what)) ?? [],
      towns: this.layout?.towns.filter(({ box }) => this.inView(box)).map((t) => t.name) ?? [],
    };
  }

  draw(camera: Camera, picked: readonly Mark[], hurry: boolean) {
    const { ctx: c, day } = this;
    if (!day || this.width < 2) return;
    c.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    this.ground.draw(c, this.store, camera, "political", this.width, this.height, this.dpr, hurry);
    c.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    const cam = this.ground.aligned(camera);
    const { scale } = cam;
    c.lineJoin = c.lineCap = "round";

    this.drawRings(cam, day);
    if (this.before) {
      for (const s of [...this.before.front, ...this.before.others]) this.line(cam, s.points, FRONT_BEFORE, 2, 0.9);
    }
    // From far the front is what is there to see: nothing lies over it.
    const far = scale < NEAR.squares;
    if (far) this.drawDivisions(cam, day);
    const front = [...day.front, ...day.others];
    for (const s of front) this.line(cam, s.points, HALO, 6.5, 0.8);
    for (const s of front) {
      if (!s.read) c.setLineDash([5, 6]);
      this.line(cam, s.points, INK, 3.4);
      c.setLineDash([]);
    }

    const laid = this.lay(day, scale);
    this.view = { x: cam.x * scale, y: cam.y * scale };
    const [ox, oy] = [-cam.x * scale, -cam.y * scale];
    const at = (p: Point) => ({ x: p.x + ox, y: p.y + oy });
    // All the lines before the first name, of a town as of an army, so that none runs over one.
    for (const { what, box, at: site } of laid.corps) this.leader(at(site), at(box), box, SIDE[what.side], 26);
    for (const { what, box, at: site } of laid.formations) this.leader(at(site), at(box), box, SIDE[what.side], what.group ? 60 : 24);
    if (scale >= NEAR.provinces) this.drawProvinces(cam, laid, at);
    const towns = (great: boolean) => {
      for (const { name, box, at: site } of laid.towns.filter((t) => t.great === great)) {
        const s = at(site);
        c.beginPath();
        c.arc(s.x, s.y, great ? 4 : 3, 0, 7);
        c.fillStyle = "#3b3f45";
        c.fill();
        c.strokeStyle = HALO;
        c.lineWidth = 1;
        c.stroke();
        this.text(name, at(box), townFont(great), "#25282d", great ? 4 : 3);
      }
    };
    towns(false);
    if (!far) this.drawDivisions(cam, day);
    towns(true);
    for (const { what, box } of laid.numbers) this.text(divisionLabel(what), at(box), `700 11px ${FONT}`, SIDE[what.side], 3);
    for (const { what, box } of laid.corps) {
      this.text(corpsLabel(what.number), at(box), `italic 700 12px ${FONT}`, SIDE[what.side], 3);
    }
    for (const { what, box } of laid.formations) {
      this.text(formationLabel(what.name), at(box), `800 ${what.group ? 16 : 13}px ${FONT}`, SIDE[what.side], 4);
    }
    for (const m of picked) {
      const s = cam.toScreen(place(m));
      c.beginPath();
      c.arc(s.x, s.y, 11, 0, 7);
      c.strokeStyle = "#fff";
      c.lineWidth = 5;
      c.stroke();
      c.strokeStyle = "#e0a400";
      c.lineWidth = 2.5;
      c.stroke();
    }
  }

  /** What is marked within a few pixels of a point of the screen, the nearest first. */
  marksAt(p: Point, cam: Camera): Mark[] {
    const { day, layout } = this;
    if (!day) return [];
    const found: { m: Mark; far: number }[] = [];
    const add = (m: Mark, far: number, reach: number) => far <= reach && found.push({ m, far });
    const world = { x: p.x + cam.x * cam.scale, y: p.y + cam.y * cam.scale };
    const on = ({ x, y, w, h }: Box) => Math.abs(world.x - x) <= w / 2 && Math.abs(world.y - y) <= h / 2;
    const named = (laid: readonly Laid<Formation | Corps | HistoryDivision>[] = [], m: (what: never) => Mark) => {
      for (const { what, box } of laid) if (on(box)) found.push({ m: m(what as never), far: 0 });
    };
    if (layout?.scale === cam.scale) {
      named(layout.formations, (formation) => ({ formation }));
      named(layout.corps, (corps) => ({ corps }));
      named(layout.numbers, (division) => ({ division }));
    }
    const chosen = new Set(found.map(({ m }) => Object.values(m)[0] as object));
    for (const division of day.divisions) {
      if (chosen.has(division)) continue;
      const s = cam.toScreen(division.at);
      add({ division }, Math.hypot(s.x - p.x, s.y - p.y), 8);
    }
    return found.sort((a, b) => a.far - b.far).map(({ m }) => m);
  }

  // ---- Places ----

  /** Works out where everything goes at a zoom: the great cities first, then the larger the unit, the earlier. */
  private lay(day: Day, scale: number): Layout {
    if (this.layout?.day === day && this.layout.scale === scale) return this.layout;
    const names = new Taken(), lines = new Taken(), markers = new Taken();
    const on = (p: Point): Point => ({ x: p.x * scale, y: p.y * scale });
    const back = (side: Side) => (side === "axis" ? -1 : 1);
    // What a name should leave to be seen: the fronts, and the edge of what is surrounded.
    const edges = [...day.front, ...day.others, ...day.rings.map((r) => ({ points: [...r.points, r.points[0]] }))];
    for (const { points } of edges) for (const { x, y } of along(points.map(on), 12)) lines.add({ x, y, w: 8, h: 8 });
    const size = this.markerSize(scale);
    for (const d of day.divisions) markers.add({ ...on(d.at), w: size, h: size });
    // The provinces of either side, as squares of about their size.
    const land: Record<Side, Taken> = { axis: new Taken(), soviet: new Taken() };
    this.record.geo.sites.forEach((site, i) => {
      const side = day.held[i];
      if (side) land[side].add({ ...on(site), w: 60 * scale, h: 60 * scale });
    });
    const place = <T extends { at: Point; side: Side }>(what: T, text: string, font: string, h: number, reach: number): Laid<T>[] => {
      const at = on(what.at);
      const box = placeName(at, this.widthOf(text, font) + 6, h, back(what.side), names, lines, reach, land[what.side === "axis" ? "soviet" : "axis"]);
      return box ? [{ what, box, at }] : [];
    };
    const town = ({ name, at, great }: Town) => {
      const site = on(at);
      const w = this.widthOf(name, townFont(great)) + 4;
      // A great city is named also where divisions stand. Beside it if the front leaves it room there, else where it hides the least of it.
      const free = [[1, 0], [-1, 0], [0, -1], [0, 1], [1, -1], [-1, -1], [1, 1], [-1, 1]]
        .map(([dx, dy]) => ({ x: site.x + dx * (w / 2 + (dy ? 2 : 6)), y: site.y + dy * 14, w, h: 15 }))
        .filter((box) => !names.under(box) && (great || !markers.under(box)))
        .map((box) => ({ box, hides: lines.under(box) }));
      if (!free.length) return [];
      const { box } = free.reduce((a, b) => (b.hides < a.hides ? b : a));
      names.add(box);
      return [{ name, great, box, at: site }];
    };
    const others = this.record.towns.filter((t) => !t.great);
    const towns = this.record.towns.filter((t) => t.great).flatMap(town);
    // The armored groups before the armies behind them: a spearhead named far to its rear reads as if it were there.
    const first = (f: Formation) => (f.group ? 2 : f.name.includes("기갑") ? 1 : 0);
    const formations = [...day.formations].sort((a, b) => first(b) - first(a))
      .flatMap((f) => place(f, formationLabel(f.name), `800 ${f.group ? 16 : 13}px ${FONT}`, f.group ? 20 : 16, f.group ? 170 : 110));
    towns.push(...others.flatMap(town));
    const corps = scale < NEAR.corps ? [] : day.corps.flatMap((k) => place(k, corpsLabel(k.number), `italic 700 12px ${FONT}`, 14, 40));
    const font = `700 11px ${FONT}`;
    const numbers = scale < NEAR.numbers ? [] : [...day.divisions].sort((a, b) => Number(mark(b)) - Number(mark(a)))
      .flatMap((d): Laid<HistoryDivision>[] => {
        const text = divisionLabel(d);
        const box = placeNumber(on(d.at), size, this.widthOf(text, font) + 2, 12, back(d.side), names, markers);
        return box ? [{ what: d, box, at: on(d.at) }] : [];
      });
    return (this.layout = { day, scale, formations, corps, numbers, towns });
  }

  private readonly widths = new Map<string, number>();

  private widthOf(text: string, font: string): number {
    const key = `${font}|${text}`;
    let w = this.widths.get(key);
    if (w === undefined) {
      this.ctx.font = font;
      this.widths.set(key, (w = this.ctx.measureText(text).width));
    }
    return w;
  }

  // ---- Drawing ----

  private markerSize(scale: number): number {
    return scale < NEAR.squares ? 4.5 : scale < NEAR.numbers ? 7 : 9;
  }

  private line(cam: Camera, points: readonly Point[], color: string, width: number, alpha = 1) {
    const c = this.ctx;
    c.beginPath();
    points.forEach((p, i) => {
      const s = cam.toScreen(p);
      if (i) c.lineTo(s.x, s.y);
      else c.moveTo(s.x, s.y);
    });
    c.globalAlpha = alpha;
    c.strokeStyle = color;
    c.lineWidth = width;
    c.stroke();
    c.globalAlpha = 1;
  }

  private drawRings(cam: Camera, day: Day) {
    const c = this.ctx;
    for (const { points, side, read } of day.rings) {
      const closed = [...points, points[0]];
      c.beginPath();
      closed.forEach((p, i) => {
        const s = cam.toScreen(p);
        if (i) c.lineTo(s.x, s.y);
        else c.moveTo(s.x, s.y);
      });
      c.fillStyle = SIDE[side];
      c.globalAlpha = 0.12;
      c.fill();
      c.globalAlpha = 1;
      this.line(cam, closed, HALO, 5, 0.7);
      if (!read) c.setLineDash([5, 6]);
      this.line(cam, closed, SIDE[side], 2.5);
      c.setLineDash([]);
    }
  }

  private drawDivisions(cam: Camera, day: Day) {
    const c = this.ctx;
    const far = cam.scale < NEAR.squares;
    const size = this.markerSize(cam.scale);
    if (far) c.globalAlpha = 0.75;
    for (const d of day.divisions) {
      const s = cam.toScreen(d.at);
      if (s.x < -20 || s.y < -20 || s.x > this.width + 20 || s.y > this.height + 20) continue;
      const w = d.brigade ? size * 0.72 : size;
      const color = NATION[d.nation] ?? INK;
      c.fillStyle = hollow(d) && !far ? "#fff" : color;
      c.fillRect(s.x - w / 2, s.y - w / 2, w, w);
      if (far) continue;
      const quick = mark(d);
      c.strokeStyle = quick ? INK : hollow(d) ? color : "#fff";
      c.lineWidth = quick || hollow(d) ? 2 : 1;
      if (d.states.includes("listed")) c.setLineDash([2, 2]);
      c.strokeRect(s.x - w / 2, s.y - w / 2, w, w);
      c.setLineDash([]);
      if (quick && hollow(d)) {
        c.fillStyle = color;
        c.fillRect(s.x - w / 6, s.y - w / 6, w / 3, w / 3);
      }
    }
    c.globalAlpha = 1;
  }

  /** The names of provinces where nothing else is, from close up. */
  private drawProvinces(cam: Camera, laid: Layout, at: (p: Point) => Point) {
    const { st, geo } = this.record;
    const busy = new Taken();
    for (const { box } of [...laid.formations, ...laid.corps, ...laid.numbers, ...laid.towns]) busy.add({ ...at(box), w: box.w, h: box.h });
    const font = `500 11px ${FONT}`;
    const size = this.markerSize(cam.scale);
    for (const d of laid.day.divisions) busy.add({ ...cam.toScreen(d.at), w: size, h: size });
    const towns = new Set(laid.towns.map((t) => t.name));
    geo.sites.forEach((site, i) => {
      const s = cam.toScreen(site);
      const { name } = st.provinces[i];
      if (!name || towns.has(name) || !st.passable(i) || s.x < 0 || s.y < 0 || s.x > this.width || s.y > this.height) return;
      const box = { ...s, w: this.widthOf(name, font) + 4, h: 13 };
      if (busy.under(box)) return;
      busy.add(box);
      this.text(name, s, font, "#6d6a62", 2.5);
    });
  }

  /** A line from a name to what it names, where they are apart, with a dot at that end. */
  private leader(from: Point, to: Point, box: Box, color: string, apart: number) {
    const x = Math.max(to.x - box.w / 2, Math.min(to.x + box.w / 2, from.x));
    const y = Math.max(to.y - box.h / 2, Math.min(to.y + box.h / 2, from.y));
    if (Math.hypot(x - from.x, y - from.y) < apart) return;
    const c = this.ctx;
    c.beginPath();
    c.moveTo(from.x, from.y);
    c.lineTo(x, y);
    c.strokeStyle = HALO;
    c.lineWidth = 3.2;
    c.stroke();
    c.strokeStyle = color;
    c.lineWidth = 1.4;
    c.stroke();
    c.beginPath();
    c.arc(from.x, from.y, 2.6, 0, 7);
    c.fillStyle = color;
    c.fill();
  }

  private text(text: string, { x, y }: Point, font: string, color: string, halo: number) {
    if (x < -120 || y < -20 || x > this.width + 120 || y > this.height + 20) return;
    const c = this.ctx;
    c.font = font;
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.strokeStyle = HALO;
    c.lineWidth = halo;
    c.strokeText(text, x, y);
    c.fillStyle = color;
    c.fillText(text, x, y);
  }
}

export function place(m: Mark): Point {
  return "division" in m ? m.division.at : "formation" in m ? m.formation.at : m.corps.at;
}
