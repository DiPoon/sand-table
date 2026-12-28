// The record of a real campaign (issue #206): which days there are, who held what and who stood where, as
// `data/history/history.py client` wrote it. Nothing here is a match: no server is asked and no rule is played.
// It does not know about the DOM.

import { create } from "@bufbuild/protobuf";
import { StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { geometryFor, type MapGeometry, type Point, type Rect } from "./geometry";
import { mix, Palette } from "./palette";
import { type ProvinceState, RIVER_LARGE, RIVER_SMALL, StaticInfo, Store } from "./store";

export type Side = "axis" | "soviet";
export type Kind = "infantry" | "armored" | "motorized" | "cavalry" | "mountain" | "light" | "security" | "fortress";
/** What the source or the reading says of a division beside its number. */
export const STATES = ["part", "remnant", "uncertain", "faint", "unread", "listed"] as const;
export type State = (typeof STATES)[number];

/** How often a second reading, made without the table, came to the same number. */
interface Again {
  windows: number;
  units: number;
  number: number;
}

type RawDivision = [nation: string, number: string, kind: Kind, size: "division" | "brigade", corps: string, army: string, states: string, x: number, y: number, cell: number];

/** The file as it is written. Places are in km of the map, provinces by their index. */
export interface HistoryFile {
  generated: string;
  stamps: Record<string, string>;
  map: {
    spacing: number;
    /** x and y in turn, in 1/1024 km. */
    vertices: number[];
    provinces: [name: string, terrain: string, x: number, y: number, polygon: number[]][];
    rivers: [a: number, b: number, size: "small" | "large"][];
  };
  towns: [name: string, x: number, y: number][];
  units: Record<string, [name: string, side: Side, size: "army" | "army-group" | "corps"]>;
  days: {
    date: string;
    page: string;
    error: number;
    again: Again | null;
    large: boolean;
    guessed: string[];
    missing: string[];
    axis: [number, number][];
    soviet: [number, number][];
    front: [number, number][];
    between: [number, number][];
    rings: { name: string; side: Side; read: boolean; note: string; at: [number, number][]; between?: [number, number][] }[];
    units: [id: string, label: string, x: number, y: number, read: boolean][];
    corps: [nation: string, number: string, army: string, x: number, y: number][];
    divisions: RawDivision[];
  }[];
}

/** A part of a front line. What the source draws is read; what joins two parts of it is not. */
export interface Stretch {
  read: boolean;
  points: Point[];
}

export interface Ring {
  name: string;
  side: Side;
  read: boolean;
  note: string;
  points: Point[];
}

export interface Formation {
  id: string;
  name: string;
  side: Side;
  group: boolean;
  /** As the source writes it. */
  label: string;
  read: boolean;
  at: Point;
}

export interface Corps {
  nation: string;
  side: Side;
  number: string;
  army: string;
  at: Point;
}

export interface HistoryDivision {
  nation: string;
  side: Side;
  /** "" when it could not be read or is not in the source. */
  number: string;
  kind: Kind;
  brigade: boolean;
  corps: string;
  army: string;
  states: State[];
  at: Point;
  /** The province of the map that it stands in. */
  cell: number;
}

export interface Day {
  date: string;
  /** Where in the source it was read, and how far places are off in real km. */
  page: string;
  error: number;
  again: Again | null;
  /** Read from the picture in full size. The others were a quarter of it, and their numbers are worth less. */
  large: boolean;
  guessed: string[];
  missing: string[];
  /** By province: who holds it. Undefined for the land around, which the record says nothing of. */
  held: (Side | undefined)[];
  front: Stretch[];
  /** Fronts apart from the long one, as that of Finland. */
  others: Stretch[];
  rings: Ring[];
  formations: Formation[];
  corps: Corps[];
  divisions: HistoryDivision[];
}

export interface Town {
  name: string;
  at: Point;
  /** One that everybody looks for: where the front is, is told by where it is from these. */
  great: boolean;
}

export interface Record1941 {
  st: StaticInfo;
  geo: MapGeometry;
  towns: Town[];
  days: Day[];
  /** The long front of all days and the great cities: the view to begin with, the same on all. */
  field: Rect;
}

/** The great cities among the towns of the tables. Their names come before all others on the map. */
export const GREAT = ["레닌그라드", "모스크바", "민스크", "스몰렌스크", "키이우", "르비우", "하르키우", "로스토프", "오데사", "세바스토폴"];

const WATERS = ["sea", "lake"];
const point = ([x, y]: readonly [number, number]): Point => ({ x, y });
const sideOf = (nation: string): Side => (nation === "sov" ? "soviet" : "axis");

/** Cuts a line into what was read and what joins it. `between` are the first and last points of the latter, in order. */
export function stretches(line: readonly (readonly [number, number])[], between: readonly (readonly [number, number])[]): Stretch[] {
  const out: Stretch[] = [];
  const add = (read: boolean, from: number, to: number) => {
    if (to > from) out.push({ read, points: line.slice(from, to + 1).map(point) });
  };
  let at = 0;
  for (const [from, to] of between) {
    add(true, at, from);
    add(false, from, to);
    at = to;
  }
  add(true, at, line.length - 1);
  return out;
}

/** The map of the record: the shapes of the game's map of Europe and nothing else of it. */
function mapOf(map: HistoryFile["map"]): StaticInfo {
  const terrains = [...new Set(map.provinces.map((p) => p[1]))].sort();
  const vertices = [];
  for (let i = 0; i < map.vertices.length; i += 2) vertices.push({ x: map.vertices[i], y: map.vertices[i + 1] });
  return new StaticInfo(create(StaticDataSchema, {
    terrains: terrains.map((key) => ({ key, passable: !WATERS.includes(key), sea: key === "sea" })),
    provinces: map.provinces.map(([name, terrain, x, y, polygon], i) => ({ key: String(i), name, terrain: terrains.indexOf(terrain), x, y, polygon })),
    edges: map.rivers.map(([a, b, size]) => ({ a, b, river: size === "large" ? RIVER_LARGE : RIVER_SMALL })),
    geometry: { spacing: map.spacing, vertices },
  }));
}

function dayOf(raw: HistoryFile["days"][number], units: HistoryFile["units"], provinces: number): Day {
  const held: (Side | undefined)[] = new Array(provinces).fill(undefined);
  for (const side of ["axis", "soviet"] as const) for (const [from, to] of raw[side]) held.fill(side, from, to + 1);
  const { date, page, error, again, large, guessed, missing } = raw;
  return {
    date, page, error, again, large, guessed, missing, held,
    front: stretches(raw.front, raw.between),
    others: raw.rings.flatMap((r) => (r.between ? stretches(r.at, r.between) : [])),
    rings: raw.rings.filter((r) => !r.between).map(({ name, side, read, note, at }) => ({ name, side, read, note, points: at.map(point) })),
    formations: raw.units.flatMap(([id, label, x, y, read]) => {
      const known = units[id];
      return known ? [{ id, name: known[0], side: known[1], group: known[2] === "army-group", label, read, at: { x, y } }] : [];
    }),
    corps: raw.corps.map(([nation, number, army, x, y]) => ({ nation, side: sideOf(nation), number, army: units[army]?.[0] ?? "", at: { x, y } })),
    divisions: raw.divisions.map(([nation, number, kind, size, corps, army, states, x, y, cell]) => ({
      nation, side: sideOf(nation), number, kind, brigade: size === "brigade", corps, army: units[army]?.[0] ?? "",
      states: states ? (states.split("+") as State[]) : [], at: { x, y }, cell,
    })),
  };
}

export function read(file: HistoryFile): Record1941 {
  const st = mapOf(file.map);
  const days = file.days.map((d) => dayOf(d, file.units, file.map.provinces.length));
  const towns = file.towns.map(([name, x, y]) => ({ name, at: { x, y }, great: GREAT.includes(name) }));
  const all = [...file.days.flatMap((d) => d.front), ...towns.flatMap((t) => (t.great ? [[t.at.x, t.at.y]] : []))];
  const [xs, ys] = [all.map((p) => p[0]), all.map((p) => p[1])];
  return {
    st, geo: geometryFor(st), days, towns,
    field: { x0: Math.min(...xs), y0: Math.min(...ys), x1: Math.max(...xs), y1: Math.max(...ys) },
  };
}

/** The provinces that went over since the day before, by who has them now. */
export function changed(day: Day, before: Day | undefined): Record<Side, number[]> {
  const out: Record<Side, number[]> = { axis: [], soviet: [] };
  if (before) day.held.forEach((side, i) => side && before.held[i] && side !== before.held[i] && out[side].push(i));
  return out;
}

/** Where who holds what is told by colour. Lighter than in the game: the markers in the same colours have to stand out. */
export const LAND: Record<Side, { held: string; taken: string }> = {
  axis: { held: mix("#3567c4", "#ffffff", 0.7), taken: mix("#3567c4", "#ffffff", 0.4) },
  soviet: { held: mix("#c8433a", "#ffffff", 0.72), taken: mix("#c8433a", "#ffffff", 0.42) },
};
export const ELSEWHERE = "#d9d5cb";

/**
 * The colours of a day on the ground of the game (ground.ts). The store holds a map that is nobody's:
 * the ground draws a front between any two that hold land, and here that is only where the source has one.
 */
export class HistoryPalette extends Palette {
  private day: Day | null = null;
  private taken = new Set<number>();

  show(day: Day, before: Day | undefined) {
    this.day = day;
    const { axis, soviet } = changed(day, before);
    this.taken = new Set([...axis, ...soviet]);
  }

  override cell(store: Store, id: number): string {
    if (!store.static!.passable(id)) return super.cell(store, id, "political");
    const side = this.day?.held[id];
    return side ? LAND[side][this.taken.has(id) ? "taken" : "held"] : ELSEWHERE;
  }
}

/** A store with the map in sight and nothing on it. */
export function emptyStore(st: StaticInfo): Store {
  const store = new Store();
  store.static = st;
  store.provinces = st.provinces.map((): ProvinceState => ({ controller: 0, visible: true, inBattle: false, factory: 0, hub: 0 }));
  return store;
}
