// Static data and the current view of one player. It follows the server by
// applying Snapshot and Delta messages exactly like View::apply on the server
// (crates/view/src/delta.rs). It does not know about the DOM.
//
// Ticks, costs and progress fit in a number. Order IDs and area hashes use
// all 64 bits and stay bigint throughout the client.

import type {
  ArmyView,
  Command,
  Delta,
  DivisionView,
  FactionView,
  Halt,
  MatchStatus,
  MissionKind,
  ProvinceView,
  Snapshot,
  StaticData,
  TaskKind,
  Wait,
  Welcome,
} from "./gen/sandtable/v1/sandtable_pb";
import { type MatchPhase, RemoveReason } from "./gen/sandtable/v1/sandtable_pb";
import { Plans } from "./ops";

export interface Terrain {
  key: string;
  name: string;
  moveCost: number; // permille
  defenseBonus: number;
  combatWidth: number;
  passable: boolean;
}

export interface UnitType {
  key: string;
  name: string;
  maxStrength: number;
  maxOrg: number;
  attack: number;
  defense: number;
  speed: number; // km per tick
  orgRecovery: number;
  width: number;
  reinforceChance: number;
}

export interface Province {
  id: number; // index in StaticInfo.provinces
  key: string;
  name: string;
  terrain: number;
  x: number;
  y: number;
  hub: boolean; // supply hub
  state: number; // state ID, 0 = none
  vp: number; // victory points
  coast: boolean; // land touching the sea or the edge of the map
  polygon: number[]; // indices into geometry.vertices, without a repeated closing vertex
}

export const RIVER_NONE = 0;
export const RIVER_SMALL = 1;
export const RIVER_LARGE = 2;

export interface Edge {
  a: number;
  b: number;
  distance: number; // km
  river: number; // along the shared border: RIVER_NONE, RIVER_SMALL or RIVER_LARGE
  rail: number; // railway level, 0 = none
}

/** A group of provinces with the industry and population of an area. */
export interface MapState {
  id: number; // index + 1; 0 means none
  key: string;
  name: string;
  capital: number; // province ID
  manpower: number;
  factories: number;
  infrastructure: number;
}

export interface Faction {
  id: number; // index + 1; 0 means none
  key: string;
  name: string;
  capital: number; // province ID, -1 = none
}

/** Sits at the head of an army. Ratios are permille. */
export interface Commander {
  id: number; // index + 1; 0 means none
  key: string;
  name: string;
  attackBonus: number;
  defenseBonus: number;
  planningMaxBonus: number;
  planningGainBonus: number;
  modeShift: number;
}

/**
 * One number for the edge a-b of a map with n provinces, the same either way
 * round. It is exact while n² < 2⁵³; the loader allows at most 2²⁴ provinces.
 */
export function edgeKey(a: number, b: number, n: number): number {
  return a < b ? a * n + b : b * n + a;
}

export class StaticInfo {
  readonly maxQueued: number; // additional orders after the current task
  readonly dataHash: string;
  readonly terrains: Terrain[];
  readonly unitTypes: UnitType[];
  readonly provinces: Province[];
  /** Shared vertices and nominal spacing in km. Hand-authored maps may have sites only. */
  readonly geometry?: { spacing: number; vertices: { x: number; y: number }[] };
  readonly edges: Edge[];
  readonly factions: Faction[];
  readonly states: MapState[];
  readonly commanders: Commander[];
  /** Neighbours of each province, in ID order. */
  readonly neighbours: number[][];
  private readonly edgeIndex = new Map<number, Edge>();
  private readonly capitals: (Faction | undefined)[] = []; // by province

  constructor(s: StaticData) {
    this.maxQueued = s.maxQueued;
    this.dataHash = Array.from(s.dataHash, (b) => b.toString(16).padStart(2, "0")).join("");
    this.terrains = s.terrains.map((t) => ({
      key: t.key,
      name: t.name,
      moveCost: Number(t.moveCost),
      defenseBonus: Number(t.defenseBonus),
      combatWidth: Number(t.combatWidth),
      passable: t.passable,
    }));
    this.unitTypes = s.unitTypes.map((u) => ({
      key: u.key,
      name: u.name,
      maxStrength: u.maxStrength,
      maxOrg: u.maxOrg,
      attack: Number(u.attack),
      defense: Number(u.defense),
      speed: Number(u.speed),
      orgRecovery: Number(u.orgRecovery),
      width: Number(u.width),
      reinforceChance: Number(u.reinforceChance),
    }));
    this.provinces = s.provinces.map((p, i) => ({
      id: i,
      key: p.key,
      name: p.name,
      terrain: p.terrain,
      x: p.x,
      y: p.y,
      hub: p.hub,
      state: p.state,
      vp: p.vp,
      coast: p.coast,
      polygon: [...p.polygon],
    }));
    if (s.geometry) {
      this.geometry = {
        spacing: s.geometry.spacing,
        vertices: s.geometry.vertices.map(({ x, y }) => ({ x: x / 1024, y: y / 1024 })),
      };
    }
    this.edges = s.edges.map((e) => ({ a: e.a, b: e.b, distance: Number(e.distance), river: e.river, rail: e.rail }));
    // The wire carries the capital as province ID + 1, so that a missing field means none.
    this.factions = s.factions.map((f, i) => ({ id: i + 1, key: f.key, name: f.name, capital: f.capital - 1 }));
    this.states = s.states.map((st, i) => ({
      id: i + 1,
      key: st.key,
      name: st.name,
      capital: st.capital,
      manpower: Number(st.manpower),
      factories: st.factories,
      infrastructure: st.infrastructure,
    }));
    this.commanders = s.commanders.map((c, i) => ({
      id: i + 1,
      key: c.key,
      name: c.name,
      attackBonus: Number(c.attackBonus),
      defenseBonus: Number(c.defenseBonus),
      planningMaxBonus: Number(c.planningMaxBonus),
      planningGainBonus: Number(c.planningGainBonus),
      modeShift: Number(c.modeShift),
    }));
    this.neighbours = this.provinces.map(() => []);
    for (const e of this.edges) {
      this.edgeIndex.set(edgeKey(e.a, e.b, this.provinces.length), e);
      this.neighbours[e.a]?.push(e.b);
      this.neighbours[e.b]?.push(e.a);
    }
    for (const list of this.neighbours) list.sort((a, b) => a - b);
    for (const f of this.factions) {
      if (f.capital >= 0) this.capitals[f.capital] = f;
    }
  }

  /** The edge between two adjacent provinces, either way round. */
  edge(a: number, b: number): Edge | undefined {
    return this.edgeIndex.get(edgeKey(a, b, this.provinces.length));
  }

  state(id: number): MapState | undefined {
    return id >= 1 ? this.states[id - 1] : undefined;
  }

  /** The faction whose capital this province is, if any. Called for every province on every frame. */
  capitalOf(province: number): Faction | undefined {
    return this.capitals[province];
  }

  /** Distance in km between two adjacent provinces, or undefined if they are not adjacent. */
  distance(a: number, b: number): number | undefined {
    return this.edge(a, b)?.distance;
  }

  /** Cost of the edge a→b as the server computes it: distance × move_cost of b. */
  edgeCost(a: number, b: number): number | undefined {
    const d = this.distance(a, b);
    const t = this.terrains[this.provinces[b]?.terrain ?? -1];
    if (d === undefined || !t) return undefined;
    return d * t.moveCost;
  }

  faction(id: number): Faction | undefined {
    return id >= 1 ? this.factions[id - 1] : undefined;
  }

  commander(id: number): Commander | undefined {
    return id >= 1 ? this.commanders[id - 1] : undefined;
  }

  passable(province: number): boolean {
    const p = this.provinces[province];
    return !!p && this.terrains[p.terrain]?.passable !== false;
  }
}

export interface ProvinceState {
  controller: number; // faction ID, 0 = none
  visible: boolean;
  inBattle: boolean; // only meaningful when visible
}

export interface Division {
  id: number;
  faction: number;
  type: number;
  name: string;
  province: number;
  strength: number;
  org: number;
  retreating: boolean;
  // Own divisions only; empty or zero for others.
  own: boolean;
  path: number[]; // remaining provinces, path[0] is the next one
  progress: number;
  supply: number; // permille
  army: number; // army ID, 0 = none
  post: number; // province the server gave it to hold or reach, -1 = none
  planning: number; // planning bonus in percent
  halt: Halt; // why it has not set out on its path
  enteredFrom: number; // province it came from while it fights in a province it does not hold, -1 = none
}

/** The server tracks these missions, including the ones still waiting their turn. */
export interface Mission {
  kind: MissionKind;
  targets: number[];
  territory: number[]; // friendly territory covered by a sweep
  borders: { friendly: number; hostile: number }[];
}

export interface Sector {
  province: number;
  corps: number;
}

export interface Army {
  id: number;
  name: string;
  commander: number; // commander ID, 0 = none
  readyTick: number;
  queue: Mission[]; // current mission first
  orderIds: bigint[]; // one stable ID per mission, in queue order
  lastOrderId: bigint; // also includes missions that have ended or been removed
  running: boolean;
  wait: Wait;
  field: boolean;
  dissolved: boolean;
  parent: number; // field army, 0 = independent
  destination?: number; // direct movement, separate from the mission queue
  pins: Sector[];
  sectors: Sector[];
  sweepLost: boolean;
}

/** The player's input. Front and destroy have one seed, occupation a set of cells. */
export interface Task {
  kind: TaskKind;
  provinces: number[];
}

export interface Player {
  factionId: number;
  name: string;
}

export interface Status {
  phase: MatchPhase;
  paused: boolean;
  speed: number;
  tick: number;
  hostFaction: number; // 0 = nobody connected
  players: Player[];
}

export type Change = "welcome" | "snapshot" | "delta" | "status";

function provinceFrom(p: ProvinceView): ProvinceState {
  return { controller: p.controller, visible: p.visible, inBattle: p.inBattle };
}

// A record is always complete: proto3 leaves zero values off the wire, so a
// missing field means zero, never "unchanged".
function divisionFrom(d: DivisionView): Division {
  return {
    id: d.id,
    faction: d.faction,
    type: d.type,
    name: d.name,
    province: d.province,
    strength: d.strength,
    org: d.org,
    retreating: d.retreating,
    own: d.own,
    path: [...d.path],
    progress: Number(d.progress),
    supply: d.supply,
    army: d.army,
    post: d.hasPost ? d.post : -1,
    planning: d.planning,
    halt: d.halt,
    enteredFrom: d.enteredFrom ?? -1,
  };
}

/** The player's own reserve: strength that refills divisions once a day. */
function reserveFrom(f: FactionView | undefined): number {
  return Number(f?.reserve ?? 0n);
}

function armyFrom(a: ArmyView): Army {
  return {
    id: a.id,
    name: a.name,
    commander: a.commander,
    readyTick: Number(a.readyTick),
    field: a.field,
    dissolved: a.dissolved,
    parent: a.parent,
    destination: a.destination,
    pins: a.pins.map(({ province, corps }) => ({ province, corps })),
    sectors: a.sectors.map(({ province, corps }) => ({ province, corps })),
    sweepLost: a.sweepLost,
    orderIds: [...a.orderIds],
    lastOrderId: a.lastOrderId,
    queue: a.queue.map((m) => ({
      kind: m.kind,
      targets: [...m.targets],
      territory: [...m.territory],
      borders: m.borders.map(({ friendly, hostile }) => ({ friendly, hostile })),
    })),
    running: a.running,
    wait: a.wait,
  };
}

export function statusFrom(s: MatchStatus): Status {
  return {
    phase: s.phase,
    paused: s.paused,
    speed: s.speed,
    tick: Number(s.tick),
    hostFaction: s.hostFaction,
    players: s.players.map((p) => ({ factionId: p.factionId, name: p.name })),
  };
}

/** Index of the division with this ID in a list sorted by ID, or the insertion point as ~index. */
function search(list: Division[], id: number): number {
  let lo = 0;
  let hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    const x = list[mid].id;
    if (x === id) return mid;
    if (x < id) lo = mid + 1;
    else hi = mid;
  }
  return ~lo;
}

export class Store {
  static: StaticInfo | null = null;
  factionId = 0;
  token = "";
  status: Status | null = null;
  /** Tick of the current view; -1 until the first snapshot after a Welcome. */
  tick = -1;
  provinces: ProvinceState[] = [];
  /** Ascending ID. */
  divisions: Division[] = [];
  /** The player's own armies, ascending ID. */
  armies: Army[] = [];
  /** Outstanding inputs are for the preview only. The armies above always match the server view. */
  readonly plans = new Plans(this);
  private pendingArmyCommands: Command[] = [];
  /** The player's own faction's reserve: strength that refills its divisions once a day. */
  reserve = 0;
  /** Divisions removed by the last delta, with whether the viewer saw them die. */
  lastRemoved: { id: number; destroyed: boolean }[] = [];

  private listeners = new Set<(c: Change) => void>();

  subscribe(f: (c: Change) => void): () => void {
    this.listeners.add(f);
    return () => this.listeners.delete(f);
  }

  private emit(c: Change) {
    for (const f of this.listeners) f(c);
  }

  get joined(): boolean {
    return this.static !== null && this.tick >= 0;
  }

  get isHost(): boolean {
    return this.status !== null && this.factionId !== 0 && this.status.hostFaction === this.factionId;
  }

  welcome(w: Welcome) {
    if (!w.static) throw new Error("Welcome without static data");
    // Keep the object when the data is the same so that derived geometry survives a reconnect.
    const next = new StaticInfo(w.static);
    if (!this.static || this.static.dataHash !== next.dataHash) this.static = next;
    this.factionId = w.factionId;
    this.token = w.sessionToken;
    this.status = w.status ? statusFrom(w.status) : null;
    this.pendingArmyCommands = w.pendingArmyCommands;
    // The old view stays drawn until the snapshot that always follows replaces it.
    this.emit("welcome");
  }

  snapshot(s: Snapshot) {
    const provinces: ProvinceState[] = new Array(s.provinces.length);
    for (const p of s.provinces) provinces[p.id] = provinceFrom(p);
    this.provinces = provinces;
    this.divisions = s.divisions.map(divisionFrom).sort((a, b) => a.id - b.id);
    this.armies = s.armies.map(armyFrom).sort((a, b) => a.id - b.id);
    this.reserve = reserveFrom(s.faction);
    this.tick = Number(s.tick);
    this.plans.restore(this.pendingArmyCommands, this.tick);
    this.pendingArmyCommands = [];
    this.lastRemoved = [];
    this.emit("snapshot");
  }

  /**
   * Applies a delta. Returns false without changing anything when the delta
   * does not follow the current tick; the caller must then reconnect.
   */
  delta(d: Delta): boolean {
    const tick = Number(d.tick);
    if (this.tick < 0 || tick !== this.tick + 1) return false;
    this.tick = tick;
    this.plans.reached(tick);
    for (const p of d.provinces) this.provinces[p.id] = provinceFrom(p);
    if (d.removed.length > 0) {
      const gone = new Set(d.removed.map((r) => r.id));
      this.divisions = this.divisions.filter((x) => !gone.has(x.id));
    }
    for (const x of d.divisions) {
      const nd = divisionFrom(x);
      const i = search(this.divisions, nd.id);
      if (i >= 0) this.divisions[i] = nd;
      else this.divisions.splice(~i, 0, nd);
    }
    for (const x of d.armies) {
      const na = armyFrom(x);
      const i = this.armies.findIndex((a) => a.id === na.id);
      if (i >= 0) this.armies[i] = na;
      else {
        this.armies.push(na);
        this.armies.sort((a, b) => a.id - b.id);
      }
    }
    // Present only when it changed; a missing message means "unchanged", not zero.
    if (d.faction) this.reserve = reserveFrom(d.faction);
    this.lastRemoved = d.removed.map((r) => ({ id: r.id, destroyed: r.reason === RemoveReason.DESTROYED }));
    this.emit("delta");
    return true;
  }

  setStatus(s: MatchStatus) {
    this.status = statusFrom(s);
    this.emit("status");
  }

  division(id: number): Division | undefined {
    const i = search(this.divisions, id);
    return i >= 0 ? this.divisions[i] : undefined;
  }

  army(id: number): Army | undefined {
    return this.armies.find((a) => a.id === id);
  }

  /** Own divisions of an army that are still alive. */
  armyDivisions(id: number): Division[] {
    return this.divisions.filter((d) => d.own && d.army === id);
  }

  /**
   * Whether a province is a contact province of a faction: the faction holds
   * it, and a passable neighbour is not the faction's (docs/operations-plan.md
   * section 5.1). Control is public, so this needs nothing hidden.
   */
  isContact(faction: number, province: number): boolean {
    const st = this.static;
    if (!st || this.provinces[province]?.controller !== faction) return false;
    return st.neighbours[province].some((n) => st.passable(n) && this.provinces[n]?.controller !== faction);
  }

  /**
   * Whether a province is out of sight. Only land can be: no division can be
   * on water, so it has nothing to hide and is never covered, whatever the
   * server's view says. (The server marks a lake with edges, as on the sample
   * map, visible or not; water on generated maps, which no edge reaches, never
   * visible.)
   */
  inFog(province: number): boolean {
    const view = this.provinces[province];
    const p = this.static?.provinces[province];
    if (!view || !p) return false;
    return !view.visible && this.static!.terrains[p.terrain]?.passable !== false;
  }

  divisionsIn(province: number): Division[] {
    return this.divisions.filter((d) => d.province === province);
  }

  /**
   * Whether a division attacks the province it is in. It walks in and fights
   * there, and takes control only when no defender is left, so a division in a
   * province its faction does not hold is an attacker unless it is retreating.
   */
  attacks(d: Division): boolean {
    const p = this.provinces[d.province];
    return !!p && !d.retreating && p.controller !== d.faction;
  }

  /**
   * Where a division fighting in enemy land pulls out to, as the server picks
   * it for a paused operation: on along its way out if it is walking already,
   * else the province it came from, else the cheapest one its faction holds
   * next to it with no enemy in it.
   */
  wayOut(d: Division): number | undefined {
    const st = this.static;
    const ours = (p: number) => this.provinces[p]?.controller === d.faction;
    if (!st || !this.attacks(d)) return undefined;
    if (d.progress > 0 && d.path.length > 0 && ours(d.path[0])) return d.path[0];
    if (d.enteredFrom >= 0 && ours(d.enteredFrom)) return d.enteredFrom;
    const cost = (p: number) => st.edgeCost(d.province, p) ?? Infinity;
    return st.neighbours[d.province]
      .filter((p) => ours(p) && this.divisionsIn(p).every((e) => e.faction === d.faction || e.retreating))
      .sort((p, q) => cost(p) - cost(q) || p - q)[0];
  }
}
