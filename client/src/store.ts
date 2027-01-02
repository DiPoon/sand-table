// Static data and the current view of one player. It follows the server by
// applying Snapshot and Delta messages exactly like View::apply on the server
// (crates/view/src/delta.rs). What the player planned comes from the staff with
// every view (StaffPlan, docs/operations.md) and is laid over it. It does not
// know about the DOM.
//
// Ticks, costs and progress fit in a number. Order IDs and area hashes use
// all 64 bits and stay bigint throughout the client.

import type {
  ArmyView,
  Charges,
  Command,
  DefeatCause,
  Delta,
  PauseCause,
  DivisionView,
  FactionView,
  JoinRequests,
  MatchStatus,
  ProvinceView,
  RailView,
  Snapshot,
  StaticData,
  Welcome,
  Work as WorkMessage,
} from "./gen/sandtable/v1/sandtable_pb";
import { type Absence, Halt, type MatchPhase, RemoveReason, Stance, WorkHold, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import {
  type ArmyPlan, type DivisionPlan, type Lacking, Ending, Lack, type MissionKind, ProductionKind, type ProductionPlan, ProductionProgress, type StaffPlan,
  type TaskKind, Wait, type BrokenEscort_Reason, type Parting_What,
} from "./gen/sandtable/v1/staff_pb";
import { Designator, missionFrom } from "./area";
import { Charge, EACH, type Partner } from "./charge";
import { Plans } from "./ops";
import { Works } from "./works";
import { S } from "./strings";

export interface Terrain {
  key: string;
  name: string;
  moveCost: number; // permille
  defenseBonus: number;
  combatWidth: number;
  passable: boolean; // on foot
  sea: boolean;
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
  raiseCost: number; // products
  raisePace: number; // the most a division being raised takes in a tick
  naval: boolean; // a warship
}

export interface Province {
  id: number; // index in StaticInfo.provinces
  key: string;
  name: string;
  terrain: number;
  x: number;
  y: number;
  coast: boolean; // land touching the sea or the edge of the map
  polygon: number[]; // indices into geometry.vertices, without a repeated closing vertex
  startController: number; // faction ID in the scenario, whatever happened since; 0 = none
}

export const RIVER_NONE = 0;
export const RIVER_SMALL = 1;
export const RIVER_LARGE = 2;

export interface Edge {
  a: number;
  b: number;
  distance: number; // km
  river: number; // along the shared border: RIVER_NONE, RIVER_SMALL or RIVER_LARGE
}

/** At sea. Whatever sails belongs to a faction, and the sea to none (docs/rules.md section 11). */
export interface NavalRules {
  transportSpeed: number; // km per tick of any division at sea, getting on and off too
  laneCapacity: number; // products along one lane in a tick, for each faction
}

/** What each level of a facility is worth (index = level - 1), in products. Per tick, except storage. */
export interface EconomyRules {
  maxRoute: number; // provinces of the longest way that products can be sent, with both ends
  factoryOutput: number[];
  hubStorage: number[];
  cellStorage: number; // what a province without a hub holds
  railCapacity: number[];
  roadCapacity: number; // between two provinces without a railway
  /** Products to reach each level from the one below, and the most one site takes in a tick. */
  factoryCost: number[];
  factoryPace: number;
  hubCost: number[];
  hubPace: number;
  railCost: number[]; // for each edge
  railPace: number;
  demolishTicks: number; // to tear down one level
}

/** The wire counts products in thousandths. */
const products = (thousandths: bigint | number) => Number(thousandths) / 1000;

export interface Faction {
  id: number; // index + 1; 0 means none
  key: string;
  name: string;
  /** What the scenario gives it, whatever happened since. */
  start: { provinces: number; factoryLevels: number; divisions: number };
}

/** Sits at the head of an army. Ratios are permille. */
export interface Commander {
  id: number; // index + 1; 0 means none
  key: string;
  name: string;
  stance: Stance;
  attackBonus: number;
  defenseBonus: number;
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
  readonly timeLimit: number; // of the scenario, 0 = none; see Store.timeLimit for that of the match
  /** What a division needs to set out to attack, by the stance of its corps from cautious on, in permille of the maximum. */
  readonly thresholds: { minOrg: number; minStrength: number }[];
  /** Permille of the factory levels it started with; a faction left with less surrenders. 0 = no such rule. */
  readonly surrenderBelow: number;
  readonly dataHash: string;
  readonly terrains: Terrain[];
  readonly unitTypes: UnitType[];
  readonly provinces: Province[];
  /** Shared vertices and nominal spacing in km. Hand-authored maps may have sites only. */
  readonly geometry?: { spacing: number; vertices: { x: number; y: number }[] };
  readonly edges: Edge[];
  readonly factions: Faction[];
  readonly economy: EconomyRules;
  readonly commanders: Commander[];
  /** Neighbours of each province on foot, in ID order. */
  readonly neighbours: number[][];
  /** And those by ship: of a sea the seas and the shores beside it, of a shore the seas. */
  readonly lanes: number[][];
  readonly naval: NavalRules;
  /** Permille of its organization below which a division goes no further into enemy land, and a warship holds nothing up. */
  readonly minAdvanceOrg: number;
  private readonly laneIndex = new Map<number, number>(); // km
  private readonly edgeIndex = new Map<number, Edge>();

  constructor(s: StaticData) {
    this.maxQueued = s.maxQueued;
    this.timeLimit = Number(s.timeLimit);
    this.thresholds = (s.operations?.thresholds ?? []).map((t) => ({ minOrg: Number(t.minOrg), minStrength: Number(t.minStrength) }));
    this.surrenderBelow = s.surrenderBelow;
    this.dataHash = Array.from(s.dataHash, (b) => b.toString(16).padStart(2, "0")).join("");
    this.terrains = s.terrains.map((t) => ({
      key: t.key,
      name: t.name,
      moveCost: Number(t.moveCost),
      defenseBonus: Number(t.defenseBonus),
      combatWidth: Number(t.combatWidth),
      passable: t.passable,
      sea: t.sea,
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
      raiseCost: products(u.raiseCost),
      raisePace: products(u.raisePace),
      naval: u.naval,
    }));
    this.provinces = s.provinces.map((p, i) => ({
      id: i,
      key: p.key,
      name: p.name,
      terrain: p.terrain,
      x: p.x,
      y: p.y,
      coast: p.coast,
      polygon: [...p.polygon],
      startController: p.startController,
    }));
    if (s.geometry) {
      this.geometry = {
        spacing: s.geometry.spacing,
        vertices: s.geometry.vertices.map(({ x, y }) => ({ x: x / 1024, y: y / 1024 })),
      };
    }
    this.edges = s.edges.map((e) => ({ a: e.a, b: e.b, distance: Number(e.distance), river: e.river }));
    this.factions = s.factions.map((f, i) => ({
      id: i + 1,
      key: f.key,
      name: S.nationNames[f.key] ?? f.name,
      start: { provinces: f.startProvinces, factoryLevels: f.startFactoryLevels, divisions: f.startDivisions },
    }));
    this.economy = {
      maxRoute: s.economy?.maxRoute ?? 0,
      factoryOutput: (s.economy?.factoryOutput ?? []).map(products),
      hubStorage: (s.economy?.hubStorage ?? []).map(products),
      cellStorage: products(s.economy?.cellStorage ?? 0n),
      railCapacity: (s.economy?.railCapacity ?? []).map(products),
      roadCapacity: products(s.economy?.roadCapacity ?? 0n),
      factoryCost: (s.economy?.factoryCost ?? []).map(products),
      factoryPace: products(s.economy?.factoryPace ?? 0n),
      hubCost: (s.economy?.hubCost ?? []).map(products),
      hubPace: products(s.economy?.hubPace ?? 0n),
      railCost: (s.economy?.railCost ?? []).map(products),
      railPace: products(s.economy?.railPace ?? 0n),
      demolishTicks: Number(s.economy?.demolishTicks ?? 0n),
    };
    this.commanders = s.commanders.map((c, i) => ({
      id: i + 1,
      key: c.key,
      name: c.name,
      stance: c.stance,
      attackBonus: Number(c.attackBonus),
      defenseBonus: Number(c.defenseBonus),
    }));
    this.neighbours = this.provinces.map(() => []);
    for (const e of this.edges) {
      this.edgeIndex.set(edgeKey(e.a, e.b, this.provinces.length), e);
      this.neighbours[e.a]?.push(e.b);
      this.neighbours[e.b]?.push(e.a);
    }
    this.lanes = this.provinces.map(() => []);
    for (const { a, b, distance } of s.lanes) {
      this.laneIndex.set(edgeKey(a, b, this.provinces.length), Number(distance));
      this.lanes[a]?.push(b);
      this.lanes[b]?.push(a);
    }
    for (const list of [...this.neighbours, ...this.lanes]) list.sort((a, b) => a - b);
    this.minAdvanceOrg = Number(s.operations?.minAdvanceOrg ?? 0n);
    this.naval = {
      transportSpeed: Number(s.naval?.transportSpeed ?? 0n),
      laneCapacity: products(s.naval?.laneCapacity ?? 0n),
    };
  }

  /** The edge between two adjacent provinces, either way round. */
  edge(a: number, b: number): Edge | undefined {
    return this.edgeIndex.get(edgeKey(a, b, this.provinces.length));
  }

  /** Distance in km between two adjacent provinces, or undefined if they are not adjacent. */
  distance(a: number, b: number): number | undefined {
    return this.edge(a, b)?.distance;
  }

  /** The same for two that a ship goes between. */
  laneLength(a: number, b: number): number | undefined {
    return this.laneIndex.get(edgeKey(a, b, this.provinces.length));
  }

  /** Cost of the step a→b, on foot or by ship, as the server computes it: distance × move_cost of b. */
  stepCost(a: number, b: number): number | undefined {
    const d = this.distance(a, b) ?? this.laneLength(a, b);
    const t = this.terrains[this.provinces[b]?.terrain ?? -1];
    if (d === undefined || !t) return undefined;
    return d * t.moveCost;
  }

  faction(id: number): Faction | undefined {
    return id >= 1 ? this.factions[id - 1] : undefined;
  }

  /** How a corps under this commander fights; one without any is balanced. */
  stance(commander: number): Stance {
    return this.commander(commander)?.stance ?? Stance.BALANCED;
  }

  commander(id: number): Commander | undefined {
    return id >= 1 ? this.commanders[id - 1] : undefined;
  }

  /** Whether divisions walk there. */
  passable(province: number): boolean {
    const p = this.provinces[province];
    return !!p && this.terrains[p.terrain]?.passable !== false;
  }

  isSea(province: number): boolean {
    return !!this.terrains[this.provinces[province]?.terrain ?? -1]?.sea;
  }

  /** Whether something of a faction can be there: land or sea, but no lake. */
  reachable(province: number): boolean {
    return this.passable(province) || this.isSea(province);
  }

  /** Whether a hub on this land is a port: it lies by a sea that leads to another. A ship built on a closed bay would never leave it. */
  isHarbor(province: number): boolean {
    return this.harborSea(province) >= 0;
  }

  /** The sea that a port on this land would open to, the first of several, or -1. */
  harborSea(province: number): number {
    if (this.isSea(province)) return -1;
    return this.lanes[province]?.find((sea) => this.lanes[sea].some((p) => this.isSea(p))) ?? -1;
  }

  /**
   * Ticks that a unit takes along a way that begins at `from`, getting on and off included. A step
   * always takes whole ticks. `progress`: what it has done of the first step already.
   */
  ticks(type: number, from: number, path: readonly number[], progress = 0): number {
    const unit = this.unitTypes[type];
    let ticks = 0;
    for (const to of path) {
      const ship = this.distance(from, to) === undefined;
      const speed = ship && !unit?.naval ? this.naval.transportSpeed : (unit?.speed ?? 0);
      ticks += Math.ceil(Math.max(0, (this.stepCost(from, to) ?? 0) - progress) / Math.max(1, speed * 1000));
      from = to;
      progress = 0;
    }
    return ticks;
  }
}

export interface ProvinceState {
  controller: number; // faction ID, 0 = none
  visible: boolean;
  inBattle: boolean; // only meaningful when visible
  factory: number; // level, 0 = none
  hub: number; // supply hub level, 0 = none
  own?: OwnProvince; // only where the player's faction is in control
}

/** Amounts are in products. */
export interface OwnProvince {
  stock: number;
  factoryWork: number; // spent so far on the next level
  hubWork: number;
}

export type RailState = "open" | "full" | "inward" | "cut";

export interface Rail {
  a: number; // a < b
  b: number;
  level: number; // 0 while the first one is being built
  /**
   * Products carried in the last tick, both ways together: negative when more went from b to a.
   * Undefined unless the player holds both ends. Worked out from what is on the way (`sends`).
   */
  flow?: number;
  /** How it was used in the last day: what the map shows. Undefined like `flow`. */
  day?: RailDay;
  /** Spent so far on the next level; undefined unless the player holds both ends. */
  work?: number;
}

/** Ticks the use of a railway is told over. The staff counts in the same days when it looks for ways that are too narrow. */
export const RAIL_DAY = 24;
/** A railway is full once it carried this share of all it can in a day, and until it carries less than the second one. */
const FULL_DAY = 0.95;
const NOT_FULL_DAY = 0.8;

/**
 * How a railway was used in the last day. Sends start and end every few ticks, so that a railway
 * rests, carries and is full in turn: a map that showed each of it would flicker.
 */
export interface RailDay {
  readonly state: "idle" | "open" | "full";
  /** Which way more went: 1 from a to b, -1 from b to a, 0 for none. */
  readonly way: -1 | 0 | 1;
}

/** Counts what a railway carries, tick by tick. */
export class RailUse {
  private readonly flows = new Float64Array(RAIL_DAY);
  day: RailDay = { state: "idle", way: 0 };
  /** The last tick it counted. */
  tick = -1;

  count(tick: number, flow: number, capacity: number) {
    this.tick = tick;
    this.flows[tick % RAIL_DAY] = flow;
    let [all, net] = [0, 0];
    for (const f of this.flows) {
      all += Math.abs(f);
      net += f;
    }
    if (all === 0) {
      if (this.day.state !== "idle") this.day = { state: "idle", way: 0 };
      return;
    }
    const share = all / (capacity * RAIL_DAY);
    const state = share >= FULL_DAY || (this.day.state === "full" && share >= NOT_FULL_DAY) ? "full" : "open";
    // As much the one way as the other is no reason to turn round.
    const turns = this.day.way === 0 || (net * this.day.way < 0 && Math.abs(net) > all / 4);
    const way = turns ? (net < 0 ? -1 : 1) : this.day.way;
    if (state !== this.day.state || way !== this.day.way) this.day = { state, way };
  }
}

/** Products on the way along neighbouring provinces. The staff orders them (docs/economy.md section 8). */
export interface Send {
  id: number;
  path: number[]; // from the province they leave to the one that gets them
  left: number; // still to go
  moved: number; // in the last tick
  lost: number; // of what moved, sunk on the way
}

/** Two neighbouring provinces that products went between in the last tick, with a railway or without, or over the sea. */
export interface Segment {
  a: number; // a < b
  b: number;
  /** Both ways together: negative when more went from b to a. */
  flow: number;
  capacity: number;
  railway: boolean;
  sea: boolean;
}

/** What is on the way between a province and another one, all its sends together. */
export interface Traffic {
  other: number;
  moved: number; // in the last tick
  left: number; // still to go
  lost: number; // sunk in the last tick
  gathers?: true; // nothing is on the way: it gathers at the port to leave in one load
}

/** A facility being built or torn down, or a division being raised. */
export interface Work {
  id: number;
  kind: WorkKind;
  province: number;
  other: number; // the other end of a railway, else 0
  level: number; // to build up to; 0 when it is torn down
  unitType: number;
  army: number; // corps the division joins, 0 = none
  progress: number; // products spent on the division, or ticks on the level that is torn down
  paused: boolean;
  received: number; // in the last tick
  lack: Lack; // why it does not get all it could take
}

/** The production list as the player set it (docs/economy.md section 12). */
export interface ProductionList {
  /** From the top: what is left over goes down them. Each kind once. */
  lines: { kind: ProductionKind; on: boolean }[];
  stock: number; // permille of what the hubs can hold
  raiseType: number; // unit type of the line RAISE
  perCorps: number; // divisions the line RAISE gives each corps, 0 = no end
  works: number; // the most works of each line at once; not for the player to set
}

/** How a line of the list is getting on. */
export interface Standing {
  kind: ProductionKind;
  progress: ProductionProgress;
  unreached: boolean; // below a line without end
  done: number; // of the goal; see ProductionStanding in staff.proto
  goal: number;
  givenUp: number; // what the player cancelled there
  starved: number; // works that got nothing for a day
  withdrawn: number; // hubs it took a division back from
  ahead: boolean; // served before the lines above, which wait for these railways
  apart: number; // hubs that no own land joins to the rest
}

export interface Production {
  list: ProductionList;
  standings: Standing[];
  /** Works the list ordered, by ID. The others are the player's own. */
  works: Map<number, ProductionKind>;
  /** Works that wait until the hubs are full enough. */
  held: Set<number>;
  /** The corps that the line RAISE gives divisions to, and why one gets none. */
  receivers: { army: number; progress: ProductionProgress }[];
}

/** The lines as they stand at first, from the top. */
export const LINES: readonly ProductionKind[] = [
  ProductionKind.FIGHTING, ProductionKind.RESTING, ProductionKind.MANUAL, ProductionKind.FRONT,
  ProductionKind.CONNECT, ProductionKind.RAILS, ProductionKind.STOCK, ProductionKind.FACTORIES, ProductionKind.RAISE,
];

/** Whether a line can be switched off. Recovery goes on anyhow, and the player's own works are cancelled one by one. */
export const switchable = (kind: ProductionKind) => kind >= ProductionKind.FRONT;

function productionFrom(p: ProductionPlan | undefined): Production {
  const lines = p?.list?.lines ?? LINES.map((kind) => ({ kind, on: !switchable(kind) }));
  return {
    list: {
      lines: lines.map(({ kind, on }) => ({ kind, on })),
      stock: p?.list?.stock ?? 500,
      raiseType: p?.list?.raiseType ?? 0,
      perCorps: p?.list?.perCorps ?? 0,
      works: p?.list?.works ?? 12,
    },
    standings: lines.map(({ kind }, i) => {
      const s = p?.standings[i];
      const amount = (n: bigint | undefined) => (kind === ProductionKind.STOCK ? products(n ?? 0n) : Number(n ?? 0n));
      return {
        kind,
        progress: s?.progress ?? ProductionProgress.UNSPECIFIED,
        unreached: s?.unreached ?? false,
        done: amount(s?.done),
        goal: amount(s?.goal),
        givenUp: s?.givenUp ?? 0,
        starved: s?.starved ?? 0,
        withdrawn: s?.withdrawn ?? 0,
        ahead: s?.ahead ?? false,
        apart: s?.apart ?? 0,
      };
    }),
    works: new Map(p?.works.map((w) => [w.id, w.line])),
    held: new Set(p?.held),
    receivers: p?.receivers.map(({ armyId, progress }) => ({ army: armyId, progress })) ?? [],
  };
}

/** What a faction made and spent in the last tick, in products. */
export interface Books {
  potential: number; // with every factory running
  made: number;
  repaired: number; // spent on the strength of divisions
  built: number; // spent on facilities
  mustered: number; // spent on new divisions
  wasted: number; // not made for want of room in the province
}

/** Warships that cross the sea along with divisions. `sailing`: they have set out, together, from `gather`. */
export interface Escort {
  ships: number[];
  troops: number[];
  gather: number;
  waters: number;
  to: number;
  sailing: boolean;
}

/** `at`: the sea where most of the prey was seen last, and where the ships are bound for. */
export interface Chase {
  ships: number[];
  prey: number[];
  at: number;
  /** They stand there, with none of the prey in sight to fight, and give up at the tick `until`. `beaten`: they won, or else they lost sight of it. */
  wait: { until: number; beaten: boolean } | null;
}

/** Warships under one number. */
export interface Fleet {
  number: number;
  ships: number[];
  /** Its orders to keep the sea lanes, if it has them: from where, how far, and where it is out to, or -1. */
  watch?: { home: number; reach: number; out: number; resting: number[]; outmatched: number[]; barred: boolean };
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
  /** Not to be changed: the next plan may have the same array. */
  path: readonly number[]; // where the staff has it walk, path[0] is the next one; the server may not know all of it yet
  waypoints: readonly number[]; // where a direct order takes it next, in turn
  progress: number; // towards path[0]
  lack: Lack; // why it does not get all the products it needs
  received: number; // products in the last tick
  raided: boolean; // a warship that sank supplies of an enemy in the last tick
  army: number; // army ID, 0 = none
  post: number; // province its corps gave it to hold or reach, -1 = none
  landing: boolean; // its orders were taken back at sea: it stops where it lands
  uncalled: boolean; // what it follows gathers at sea, or lies there since, and does not call it
  unguarded: boolean; // it was to cross the sea with warships that somebody else leads now, and stands until it is ordered again
  halt: Halt; // why it has not set out on its path
  enteredFrom: number; // province it came from while it fights in a province it does not hold, -1 = none
  /** What the server reported of its walk. The plan is laid over it again whenever the plan changes. */
  walk: { path: readonly number[]; progress: number; halt: Halt };
}

/** The staff tracks these missions, including the ones still waiting their turn. */
export interface Mission {
  kind: MissionKind;
  targets: number[];
  territory: number[]; // friendly territory covered by a sweep
  borders: { friendly: number; hostile: number }[];
  nations: number[]; // faction IDs a front or a destroy is about; none: it takes unclaimed land, or everyone's
  everyone: boolean; // a front along every hostile border of the own land that was clicked
  ports: number[]; // that a front guards: those worth a division, the most worth first
  coast: number[]; // the rest of the coast it guards
  shore: boolean; // a front of the sea that was clicked: only the coast beside it
}

export interface Sector {
  province: number;
  corps: number;
}

export interface Army {
  id: number;
  name: string;
  commander: number; // commander ID, 0 = none
  queue: Mission[]; // current mission first
  orderIds: bigint[]; // one stable ID per mission, in queue order
  lastOrderId: bigint; // also includes missions that have ended or been removed
  running: boolean;
  wait: Wait;
  field: boolean; // the staff's own: the server knows corps only
  dissolved: boolean; // about to be disbanded
  founded: number; // the tick: a new corps can have the ID of one that was dissolved
  place: number; // of a corps among its faction's, from 1; a new one takes the first that is free
  parent: number; // field army, 0 = independent
  destination?: number; // direct movement; the mission queue is stopped as long
  waypoints: number[]; // where that takes it next, in turn
  pins: Sector[];
  sectors: Sector[];
  /** The ports its front sets divisions aside for: with few divisions not all that are worth one. */
  due: number[];
  sweepLost: boolean;
  /** It goes to its destination, and on with the mission queue, or its field army's, once all are there. */
  resumes: boolean;
  /** All are at the destination it had, and nothing was ordered since. */
  gathered: boolean;
  liesAt?: number; // at sea, where all have gathered and wait for the next order
  /** The order that ended on its own last, and why; 0n and unspecified when none. */
  endedOrder: bigint;
  ending: Ending;
  /** Somebody else leads it, and what it is to do has not been heard yet. */
  unknown?: true;
}

/** The player's input. Front and destroy have one seed, occupation a set of cells. */
export interface Task {
  kind: TaskKind;
  provinces: number[];
}

/** Somebody as they were when they did something. */
export interface Person {
  factionId: number;
  /** Their place among those who lead the nation, from 1. */
  seat: number;
  name: string;
}

export interface Player extends Person {
  /** How they are not there. */
  absence: Absence;
  /** The guide, or going to in the lobby. */
  reading: boolean;
}

export interface Defeat {
  factionId: number;
  cause: DefeatCause;
  /** The faction that took over the land it had left; 0 = no one did. */
  heir: number;
  /** How many provinces that was. */
  left: number;
}

export interface Status {
  phase: MatchPhase;
  paused: boolean;
  /** Only while paused. */
  pauseCause: PauseCause;
  /** Who paused it, or who last let it go on, if anybody did. */
  turnedBy?: Person;
  speed: number;
  /** Who picked that speed; missing while it is the one the match opens with. */
  speedBy?: Person;
  tick: number;
  hostFaction: number; // 0 = nobody connected
  hostSeat: number;
  /** Somebody waits on the join screen, and could join a new match. */
  newcomer: boolean;
  /** The map of the match, by the name of its scenario. */
  scenario: string;
  players: Player[];
  /** In the lobby: opponents take the factions nobody holds at the start. */
  fillWithOpponents: boolean;
  /** Someone looks for an opponent, for this many ms from when this came. */
  searchLeft?: number;
  /** Factions an opponent leads, once the match has started. Never in `players`. */
  opponents: number[];
  /** Factions out of the match. */
  defeats: Defeat[];
  /** Only once the match has ended. */
  result?: MatchResult;
  timeLimit: number; // the match ends with this tick, 0 = no limit
}

export interface MatchResult {
  winner: number; // faction ID, 0 = draw
  factions: { factionId: number; output: number; lost: number }[]; // products per tick; divisions
  /** The host ended it, before time was up. */
  stopped: boolean;
}

/** "plan" is a change of the plan alone, after an order of the player. "charge": of who leads what in the nation, or of who asks to. */
export type Change = "welcome" | "snapshot" | "delta" | "status" | "plan" | "charge";

function provinceFrom(p: ProvinceView): ProvinceState {
  return {
    controller: p.controller,
    visible: p.visible,
    inBattle: p.inBattle,
    factory: p.factory,
    hub: p.hub,
    own: p.own && {
      stock: products(p.own.stock),
      factoryWork: products(p.own.factoryWork),
      hubWork: products(p.own.hubWork),
    },
  };
}

function railFrom(r: RailView): Rail {
  return { a: r.a, b: r.b, level: r.level, work: r.work === undefined ? undefined : products(r.work) };
}

// A record is always complete: proto3 leaves zero values off the wire, so a
// missing field means zero, never "unchanged".
function divisionFrom(d: DivisionView): Division {
  const walk = { path: d.path, progress: Number(d.progress), halt: d.halt };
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
    ...walk,
    waypoints: [],
    lack: Lack.UNSPECIFIED,
    received: products(d.received),
    raided: d.raided,
    army: d.army,
    post: -1,
    landing: false,
    uncalled: false,
    unguarded: false,
    enteredFrom: d.enteredFrom ?? -1,
    walk,
  };
}

/** Lays the plan for a division over what the server reported. */
function follow(d: Division, plan: Readonly<DivisionPlan> | undefined) {
  const { walk } = d;
  if (!plan) {
    Object.assign(d, walk, { waypoints: [], post: -1, landing: false, uncalled: false, unguarded: false });
    return;
  }
  // The server picks the way of a retreat. The staff hears of it like everybody else.
  d.path = d.retreating ? walk.path : plan.path;
  d.waypoints = plan.waypoints;
  d.post = plan.post ?? -1;
  d.landing = plan.landing;
  d.uncalled = plan.uncalled;
  d.unguarded = plan.unguarded;
  // Until the server has the new way, what it reported is about the old one.
  const same = d.path[0] === walk.path[0];
  d.progress = same ? walk.progress : 0;
  d.halt = plan.resting ? Halt.ORGANIZATION : same ? walk.halt : Halt.UNSPECIFIED;
}

function booksFrom(f: FactionView | undefined): Books {
  return {
    potential: products(f?.potential ?? 0n),
    made: products(f?.made ?? 0n),
    repaired: products(f?.repaired ?? 0n),
    built: products(f?.built ?? 0n),
    mustered: products(f?.mustered ?? 0n),
    wasted: products(f?.wasted ?? 0n),
  };
}

/** Tearing down takes time and no products. */
export const tearsDown = (kind: WorkKind) =>
  kind === WorkKind.DEMOLISH_FACTORY || kind === WorkKind.DEMOLISH_HUB || kind === WorkKind.DEMOLISH_RAIL;

function workFrom(w: WorkMessage): Work {
  return {
    id: w.id,
    kind: w.kind,
    province: w.province,
    other: w.other,
    level: w.level,
    unitType: w.unitType,
    army: w.army,
    progress: tearsDown(w.kind) ? Number(w.progress) : products(w.progress),
    paused: w.hold === WorkHold.BY_HAND || w.hold === WorkHold.BY_LIST,
    received: products(w.received),
    lack: Lack.UNSPECIFIED,
  };
}

/** A corps as the server knows it. */
interface Corps {
  id: number;
  name: string;
  commander: number;
  founded: number;
  place: number;
}

const corpsFrom = ({ id, name, commander, founded, place }: ArmyView): Corps => ({ id, name: S.corpsName(name), commander, founded: Number(founded), place });

/** A corps the staff has not seen yet, or without a staff. */
const unplanned = ({ id, name, commander, founded, place }: Corps): Army => ({
  id,
  name,
  commander,
  founded,
  place,
  field: false,
  dissolved: false,
  parent: 0,
  waypoints: [],
  pins: [],
  sectors: [],
  due: [],
  sweepLost: false,
  resumes: false,
  gathered: false,
  endedOrder: 0n,
  ending: Ending.UNSPECIFIED,
  orderIds: [],
  lastOrderId: 0n,
  queue: [],
  running: false,
  wait: Wait.UNSPECIFIED,
});

function armyFrom(a: ArmyPlan, { commander, founded, place }: Pick<Corps, "commander" | "founded" | "place">): Army {
  return {
    id: a.id,
    name: S.corpsName(a.name),
    commander,
    founded,
    place,
    field: a.field,
    dissolved: false,
    parent: a.parent,
    destination: a.destination,
    waypoints: [...a.waypoints],
    pins: a.pins.map(({ province, corps }) => ({ province, corps })),
    sectors: a.sectors.map(({ province, corps }) => ({ province, corps })),
    due: [...a.due],
    sweepLost: a.sweepLost,
    resumes: a.resumes,
    gathered: a.gathered,
    liesAt: a.liesAt,
    endedOrder: a.endedOrder,
    ending: a.ending,
    orderIds: [...a.orderIds],
    lastOrderId: a.lastOrderId,
    queue: a.queue.map(missionFrom),
    running: a.running,
    wait: a.wait,
  };
}

const personFrom = (p?: Person): Person | undefined => p && { factionId: p.factionId, seat: p.seat, name: p.name };

export function statusFrom(s: MatchStatus): Status {
  return {
    phase: s.phase,
    paused: s.paused,
    pauseCause: s.pauseCause,
    turnedBy: personFrom(s.turnedBy),
    speed: s.speed,
    speedBy: personFrom(s.speedBy),
    tick: Number(s.tick),
    hostFaction: s.hostFaction,
    hostSeat: s.hostSeat,
    timeLimit: Number(s.timeLimit),
    newcomer: s.newcomer,
    scenario: s.scenario,
    players: s.players.map((p) => ({ factionId: p.factionId, seat: p.seat, name: p.name, absence: p.absence, reading: p.reading })),
    fillWithOpponents: s.fillWithOpponents,
    searchLeft: s.searchLeftMs,
    opponents: [...s.opponents],
    defeats: s.defeats.map(({ factionId, cause, heir, left }) => ({ factionId, cause, heir, left })),
    result: s.result && {
      winner: s.result.winner,
      stopped: s.result.stopped,
      factions: s.result.factions.map((f) => ({ factionId: f.factionId, output: products(f.output), lost: f.lost })),
    },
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

/** Whether a segment carried all it can. */
export const isFullWay = (flow: number, capacity: number) => Math.abs(flow) > capacity - 0.05;

export class Store {
  static: StaticInfo | null = null;
  factionId = 0;
  /** The place of the player among those who lead the nation. */
  seat = 0;
  /** Who leads what, where several lead the nation together. Null for one who leads it alone: all of it is theirs. */
  charge: Charge | null = null;
  /** The same as the next view will have it. Undefined when that changes nothing. */
  private coming: Charge | null | undefined;
  /** Those who ask to lead the nation together with the player, for who can let them in. */
  /** `seatOf`: whose seat they would get, if it is that of somebody who is away, else 0. */
  requests: { request: number; name: string; seatOf: number }[] = [];
  /** Joined, but the snapshot is still to come: what is shown is the view of before. */
  private arriving = false;
  token = "";
  /** Which match this is: another value means a new one, whatever its tick. */
  matchKey = "";
  status: Status | null = null;
  /** Tick of the current view; -1 until the first snapshot after a Welcome. */
  tick = -1;
  provinces: ProvinceState[] = [];
  /** Ascending ID. */
  divisions: Division[] = [];
  /** The player's corps and then the field armies, ascending ID. */
  armies: Army[] = [];
  /** The fleets, by their numbers. None is empty. */
  fleets: Fleet[] = [];
  /** Those of the others who lead the nation, under numbers above the player's ({@link Charge.ofFleet}). */
  othersFleets: Fleet[] = [];
  /** What ended of the player's since something went from one to another, in the last day. */
  partings: { number: number; what: Parting_What; divisions: number[]; army: number }[] = [];
  /** Warships on the heels of enemies, whether they are of a fleet or not. */
  chases: Chase[] = [];
  /** Warships that cross the sea with divisions. */
  escorts: Escort[] = [];
  /** Warships whose crossing with divisions ended this tick, and where the last of those landed. */
  landedEscorts: { ships: number[]; at: number }[] = [];
  /** Divisions that no warships go with any more since this tick, and why. */
  brokenEscorts: { troops: number[]; reason: BrokenEscort_Reason }[] = [];
  /** The corps as the server knows them. */
  private corpsViews: Corps[] = [];
  private plan: StaffPlan | undefined;
  /** Whether the staff has said anything yet: without it there are no fleets. */
  get hasPlan(): boolean {
    return !!this.plan;
  }

  /** Says what an order would take on. */
  readonly designator = new Designator();
  /** Outstanding inputs are for the preview only. The armies above are always the staff's last plan. */
  readonly plans = new Plans(this);
  /** Construction and new divisions, with the orders outstanding. */
  readonly building = new Works(this);
  private pendingCommands: Command[] = [];
  /** Whether the snapshot came while a surrender of ours waited to be applied, as it does while the match stands still. */
  surrendering = false;
  /** Every railway, in (a, b) order. */
  rails: Rail[] = [];
  /** What the player's products do on the way, ascending ID. */
  sends: Send[] = [];
  /** Where they went along in the last tick, in no order. */
  segments: Segment[] = [];
  /** What was lost at sea in the last day, a tick each: where, and on the way to which port. In products. */
  private losses: { sunk: Map<number, number>; bound: Map<number, number> }[] = [];
  /** What each railway carried in the last day, by its edge. */
  private uses = new Map<number, RailUse>();
  /** What the factories of each faction that run make now, in the order of their IDs: the time-out decides by it. Empty without a time limit. */
  scores: number[] = [];
  /** The view is the whole map without fog, and nobody's own: only opponents are left in the match, or were when it ended. */
  whole = false;
  /** What the player's own faction made and spent in the last tick. */
  books: Books = booksFrom(undefined);
  /** What the player's faction builds and raises, by ID. */
  works: Work[] = [];
  /** What the player told the automatic supply: provinces where products pile up first, and corps supplied first. */
  supply: { rally: number[]; favored: number[]; queued: number[]; pent: number[]; saving: number[]; walled: number[]; unpaid: number[]; shut: number[]; forbidden: number[]; severed: number[]; gathering: { from: number; to: number }[] }
    = { rally: [], favored: [], queued: [], pent: [], saving: [], walled: [], unpaid: [], shut: [], forbidden: [], severed: [], gathering: [] };
  /** What the products left over go to, and what that has ordered. */
  production: Production = productionFrom(undefined);
  /** Divisions removed by the last delta, with whether the viewer saw them die. */
  lastRemoved: { id: number; destroyed: boolean }[] = [];
  /** Those of others among them that the viewer saw die, as they were in the view before. */
  lastFallen: Division[] = [];

  private listeners = new Set<(c: Change) => void>();

  subscribe(f: (c: Change) => void): () => void {
    this.listeners.add(f);
    return () => this.listeners.delete(f);
  }

  private takeFaction(f: FactionView | undefined) {
    this.books = booksFrom(f);
    this.works = (f?.works ?? []).map(workFrom);
    this.sunk = (f?.sunk ?? []).map(({ province, amount }) => ({ province, amount: products(amount) }));
  }

  /** What the player lost in each sea province in the last tick, in sight or out of it. */
  private sunk: { province: number; amount: number }[] = [];

  /** Adds the last tick to the losses of the day. */
  private countLosses() {
    const bound = new Map<number, number>();
    for (const { path, lost } of this.sends) {
      if (lost <= 0) continue;
      const to = this.landing(path);
      bound.set(to, (bound.get(to) ?? 0) + lost);
    }
    this.losses.push({ sunk: new Map(this.sunk.map(({ province, amount }) => [province, amount])), bound });
    if (this.losses.length > RAIL_DAY) this.losses.shift();
  }

  /** Where a way over the sea leaves the water. */
  landing(path: readonly number[]): number {
    let last = path.length - 1;
    while (last > 0 && !this.static?.isSea(path[last - 1])) last--;
    return path[last];
  }

  /** The ports that what was lost in the last tick was bound for, of what goes over this sea. */
  boundOver(sea: number): number[] {
    return [...new Set(this.sends.filter((s) => s.lost > 0 && s.path.includes(sea)).map((s) => this.landing(s.path)))];
  }

  /** Supplies of the player's that were sunk in a sea province in the last day. */
  lostAt(sea: number): number {
    return this.losses.reduce((n, { sunk }) => n + (sunk.get(sea) ?? 0), 0);
  }

  /** The seas where any were. */
  lostSeas(): number[] {
    return [...new Set(this.losses.flatMap(({ sunk }) => [...sunk].filter(([, n]) => n > 0).map(([sea]) => sea)))];
  }

  /** And those that were on their way to a port. */
  lostTo(port: number): number {
    return this.losses.reduce((n, { bound }) => n + (bound.get(port) ?? 0), 0);
  }

  /** What was lost in each sea in the last tick. */
  lostIn(): ReadonlyMap<number, number> {
    return this.losses.at(-1)?.sunk ?? new Map();
  }

  private emit(c: Change) {
    for (const f of this.listeners) f(c);
  }

  get joined(): boolean {
    return this.static !== null && this.tick >= 0;
  }

  /** The match ends with this tick, 0 = no limit. The host picks it in the lobby. */
  get timeLimit(): number {
    return this.status?.timeLimit ?? 0;
  }

  get isHost(): boolean {
    return this.status !== null && this.factionId !== 0 && this.status.hostFaction === this.factionId && this.status.hostSeat === this.seat;
  }

  /** Whether this is the player, and not somebody who leads the nation with them. */
  isMe({ factionId, seat }: Pick<Person, "factionId" | "seat">): boolean {
    return factionId === this.factionId && seat === this.seat;
  }

  /** Who else leads this division, corps or field army of the nation, or null for one of the player's own. */
  holderOf(what: Division | Army): Partner | null {
    const { charge } = this;
    if (!charge) return null;
    const corps = "army" in what ? this.corpsViews.find((c) => c.id === what.army) : undefined;
    const seat = "army" in what ? charge.ofDivision(what.id, corps) : charge.ofArmy(what);
    return this.other(seat);
  }

  /** The same of who builds, raises and supplies. */
  worksHolder(): Partner | null {
    return this.charge && this.other(this.charge.works);
  }

  private other(seat: number): Partner | null {
    const { charge } = this;
    return charge && seat !== charge.me ? (charge.partner(seat) ?? { seat, name: "?", present: false }) : null;
  }

  /** Whether the player can order this division: it is the nation's, and nobody else leads it. */
  isMine(d: Division): boolean {
    return d.own && !this.holderOf(d);
  }

  /** All that the nation has, also where only {@link mine} is handed around. */
  get nation(): Store {
    return this;
  }

  /** The same without the divisions, the corps and the orders of those who lead the nation with the player: what is told is of the player's own. */
  get mine(): Store {
    if (!this.charge) return this;
    const divisions = this.divisions.filter((d) => !d.own || this.isMine(d));
    const mine = new Set(divisions.map((d) => d.id));
    const some = (ids: readonly number[]) => ids.some((id) => mine.has(id));
    const values = {
      nation: this, divisions, armies: this.armies.filter((a) => !this.holderOf(a)),
      chases: this.chases.filter((c) => some(c.ships)), escorts: this.escorts.filter((e) => some(e.ships) || some(e.troops)),
    };
    return Object.create(this, Object.fromEntries(Object.entries(values).map(([key, value]) => [key, { value }])));
  }

  /** What the server says of who leads what. It may be ahead of the view: then it counts from the next one on. */
  setCharges(c: Charges) {
    const charge = c.seats.length > 1 ? new Charge(c, this.seat) : null;
    if (this.arriving || Number(c.tick) > this.tick) {
      this.coming = charge;
      return;
    }
    this.charge = charge;
    this.layPlan();
    this.emit("charge");
  }

  /** Whether what is shown is the view that the last plan is about: not between a welcome and its snapshot. */
  get settled(): boolean {
    return !this.arriving;
  }

  setRequests(r: JoinRequests) {
    this.requests = r.requests.map(({ request, name, seatOf }) => ({ request, name, seatOf }));
    this.emit("charge");
  }

  private takeCharge() {
    if (this.coming !== undefined) this.charge = this.coming;
    this.coming = undefined;
  }

  welcome(w: Welcome) {
    if (!w.static) throw new Error("Welcome without static data");
    // Keep the object when the data is the same so that derived geometry survives a reconnect.
    const next = new StaticInfo(w.static);
    if (!this.static || this.static.dataHash !== next.dataHash) {
      this.static = next;
      this.designator.setMap(w.static);
      this.clearView();
    }
    this.factionId = w.factionId;
    this.seat = w.seat;
    this.coming = null;
    this.arriving = true;
    this.requests = [];
    this.token = w.sessionToken;
    this.matchKey = w.matchKey;
    this.status = w.status ? statusFrom(w.status) : null;
    this.pendingCommands = w.pendingCommands;
    // On the same map the old view stays drawn until the snapshot replaces it. Another welcome may come before that.
    this.emit("welcome");
  }

  /** What was seen on another map has no place on this one: until the snapshot comes there is nothing to draw. */
  private clearView() {
    this.tick = -1;
    this.provinces = [];
    this.divisions = [];
    this.corpsViews = [];
    this.rails = [];
    this.sends = [];
    this.segments = [];
    this.losses = [];
    this.uses.clear();
    this.scores = [];
    this.whole = false;
    this.lastRemoved = [];
    this.lastFallen = [];
    this.takeFaction(undefined);
    this.plan = undefined;
    this.layPlan();
  }

  /** The staff changed its plan between two views. */
  planned(plan: StaffPlan) {
    this.plan = plan;
    this.layPlan();
    this.emit("plan");
  }

  private layPlan() {
    const plans = new Map(this.plan?.armies.map((a) => [a.id, a]));
    this.armies = this.corpsViews.map((c) => {
      const plan = plans.get(c.id);
      if (plan) return armyFrom(plan, c);
      const army = unplanned(c);
      return this.holderOf(army) ? { ...army, unknown: true } : army;
    });
    for (const a of this.plan?.armies ?? []) if (a.field) this.armies.push(armyFrom(a, { commander: 0, founded: 0, place: 0 }));
    const ways = new Map(this.plan?.divisions.map((d) => [d.id, d]));
    for (const d of this.divisions) if (d.own) follow(d, ways.get(d.id));
    const fleets = (this.plan?.fleets ?? []).map(({ number, ships, watch }) => ({
      number,
      ships: [...ships],
      watch: watch && { home: watch.home, reach: watch.reach, out: watch.out ?? -1, resting: [...watch.resting], outmatched: [...watch.outmatched], barred: watch.barred },
    }));
    this.fleets = fleets.filter((f) => f.number <= EACH);
    this.othersFleets = fleets.filter((f) => f.number > EACH);
    this.partings = (this.plan?.partings ?? []).map(({ number, what, divisions, armyId }) => ({ number, what, divisions: [...divisions], army: armyId }));
    this.chases = (this.plan?.chases ?? []).map(({ ships, prey, at, wait }) => (
      { ships: [...ships], prey: [...prey], at, wait: wait ? { until: Number(wait.until), beaten: wait.beaten } : null }));
    this.escorts = (this.plan?.escorts ?? []).map(({ ships, troops, gather, waters, to, sailing }) => (
      { ships: [...ships], troops: [...troops], gather, waters, to, sailing }));
    this.landedEscorts = (this.plan?.landedEscorts ?? []).map(({ ships, at }) => ({ ships: [...ships], at }));
    this.brokenEscorts = (this.plan?.brokenEscorts ?? []).map(({ troops, reason }) => ({ troops: [...troops], reason }));
    this.production = productionFrom(this.plan?.production);
    const at = this.plan?.supply;
    const all = (list: readonly number[] | undefined) => [...(list ?? [])];
    this.supply = {
      rally: all(at?.rally), favored: all(at?.favored), queued: all(at?.queued), pent: all(at?.pent), saving: all(at?.saving), walled: all(at?.walled), unpaid: all(at?.unpaid), shut: all(at?.shut),
      forbidden: all(at?.forbidden), severed: all(at?.severed),
      gathering: (at?.gathering ?? []).map(({ from, to }) => ({ from, to })),
    };
    const lacks = (list: readonly Lacking[] | undefined) => new Map(list?.map(({ id, why }) => [id, why]));
    const [divisions, works] = [lacks(this.plan?.supply?.divisions), lacks(this.plan?.supply?.works)];
    for (const d of this.divisions) {
      if (!d.own) continue;
      const at = d.enteredFrom < 0 ? d.province : d.enteredFrom;
      d.lack = this.still(divisions.get(d.id), [at]);
      // Nor is one that was driven back to its ships: at sea nothing gets to any.
      if (d.lack === Lack.CUT && (this.static?.isSea(d.province) || this.isJoined(at))) d.lack = Lack.UNSPECIFIED;
    }
    for (const w of this.works) w.lack = this.still(works.get(w.id), w.kind === WorkKind.RAIL ? [w.province, w.other] : [w.province]);
  }

  /** A reason the staff found some ticks ago, unless the map says that it is over. */
  private still(lack: Lack | undefined, at: number[]): Lack {
    const over = lack === Lack.FIGHTING && at.every((p) => this.provinces[p]?.own && !this.provinces[p].inBattle);
    return lack === undefined || over ? Lack.UNSPECIFIED : lack;
  }

  /** Whether supply gets to a province of the player's by now, over land without a battle: a hub was built there, or a way opened. */
  private isJoined(at: number): boolean {
    const open = (p: number) => !!this.provinces[p]?.own && !this.provinces[p].inBattle && !!this.static?.passable(p);
    const land = new Set(open(at) ? [at] : []);
    for (const here of land) {
      if (this.provinces[here].hub > 0 || this.provinces[here].factory > 0) return true;
      for (const next of this.static!.neighbours[here]) if (open(next)) land.add(next);
    }
    return false;
  }

  /** Works out what went along each segment: only what is on the way is told. */
  private layFlows() {
    const n = this.provinces.length;
    const carried = new Map<number, Segment>();
    for (const { path, moved } of this.sends) {
      if (moved <= 0) continue;
      for (let i = 1; i < path.length; i++) {
        const [a, b] = [path[i - 1], path[i]];
        const key = edgeKey(a, b, n);
        let at = carried.get(key);
        if (!at) carried.set(key, (at = { a: Math.min(a, b), b: Math.max(a, b), flow: 0, capacity: 0, railway: false, sea: this.static?.laneLength(a, b) !== undefined }));
        // Its size for now: the sign only says which way more went.
        at.capacity += moved;
        at.flow += a < b ? moved : -moved;
      }
    }
    const road = this.static?.economy.roadCapacity ?? 0;
    const ways = [...carried.values()];
    for (const at of ways) {
      at.flow = at.flow < 0 ? -at.capacity : at.capacity;
      at.capacity = at.sea ? this.static!.naval.laneCapacity : road;
    }
    for (const r of this.rails) {
      const at = carried.get(edgeKey(r.a, r.b, n));
      const ours = [r.a, r.b].every((p) => this.provinces[p]?.controller === this.factionId);
      r.flow = ours ? (at?.flow ?? 0) : undefined;
      if (at && r.level > 0) Object.assign(at, { railway: true, capacity: this.railCapacity(r) });
      r.day = r.flow !== undefined && r.level > 0 ? this.use(edgeKey(r.a, r.b, n), r.flow, this.railCapacity(r)) : undefined;
    }
    this.segments = ways;
  }

  private use(key: number, flow: number, capacity: number): RailDay {
    let use = this.uses.get(key);
    // One that was lost for a while starts over.
    if (!use || use.tick < this.tick - 1) this.uses.set(key, (use = new RailUse()));
    use.count(this.tick, flow, capacity);
    return use.day;
  }

  snapshot(s: Snapshot, plan?: StaffPlan) {
    const provinces: ProvinceState[] = new Array(s.provinces.length);
    for (const p of s.provinces) provinces[p.id] = provinceFrom(p);
    this.provinces = provinces;
    this.divisions = s.divisions.map(divisionFrom).sort((a, b) => a.id - b.id);
    this.corpsViews = s.armies.map(corpsFrom).sort((a, b) => a.id - b.id);
    this.rails = s.rails.map(railFrom);
    this.sends = s.sends.map(({ id, path, left, moved, lost }) => ({ id, path: [...path], left: products(left), moved: products(moved), lost: products(lost) }));
    this.tick = Number(s.tick);
    this.whole = s.whole;
    this.uses.clear();
    this.layFlows();
    this.takeFaction(s.faction);
    this.losses = [];
    this.countLosses();
    this.plan = plan;
    this.arriving = false;
    this.takeCharge();
    this.layPlan();
    this.scores = s.scores.map(products);
    this.plans.joined();
    this.plans.restore(this.pendingCommands, this.tick);
    this.building.restore(this.pendingCommands, this.tick);
    this.surrendering = this.pendingCommands.some(({ cmd }) => cmd.case === "surrender");
    this.pendingCommands = [];
    this.lastRemoved = [];
    this.lastFallen = [];
    this.emit("snapshot");
  }

  /**
   * Applies a delta. Returns false without changing anything when the delta
   * does not follow the current tick; the caller must then reconnect.
   */
  delta(d: Delta, plan?: StaffPlan): boolean {
    const tick = Number(d.tick);
    if (this.tick < 0 || tick !== this.tick + 1) return false;
    this.tick = tick;
    this.plans.reached(tick);
    this.building.reached(tick);
    for (const p of d.provinces) this.provinces[p.id] = provinceFrom(p);
    d.stocked.forEach((id, i) => {
      const own = this.provinces[id]?.own;
      if (own) own.stock = products(d.stock[i]);
    });
    for (const x of d.rails) {
      const rail = railFrom(x);
      const i = this.rails.findIndex((e) => e.a > rail.a || (e.a === rail.a && e.b >= rail.b));
      const at = i < 0 ? this.rails.length : i;
      const known = this.rails[at]?.a === rail.a && this.rails[at]?.b === rail.b;
      // Neither level nor work: there is nothing to see there any more.
      const gone = rail.level === 0 && rail.work === undefined;
      this.rails.splice(at, known ? 1 : 0, ...(gone ? [] : [rail]));
    }
    this.lastRemoved = d.removed.map((r) => ({ id: r.id, destroyed: r.reason === RemoveReason.DESTROYED }));
    this.lastFallen = this.lastRemoved.flatMap(({ id, destroyed }) => {
      const x = destroyed ? this.division(id) : undefined;
      return x && !x.own ? [x] : [];
    });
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
    // What is shown of it follows from this below, with the plan.
    d.walked.forEach((id, i) => {
      const walker = this.division(id);
      if (walker) walker.walk.progress = d.progress[i];
    });
    if (d.dissolvedArmies.length) {
      const gone = new Set(d.dissolvedArmies);
      this.corpsViews = this.corpsViews.filter((a) => !gone.has(a.id));
    }
    for (const x of d.armies) {
      const i = this.corpsViews.findIndex((a) => a.id >= x.id);
      const at = i < 0 ? this.corpsViews.length : i;
      this.corpsViews.splice(at, this.corpsViews[at]?.id === x.id ? 1 : 0, corpsFrom(x));
    }
    if (d.finishedSends.length) {
      const done = new Set(d.finishedSends);
      this.sends = this.sends.filter((x) => !done.has(x.id));
    }
    for (const x of d.sends) {
      const known = this.sends.find((y) => y.id === x.id);
      const now = { left: products(x.left), moved: products(x.moved), lost: products(x.lost) };
      // The way comes once, with the first word of it.
      if (known) Object.assign(known, now);
      else this.sends.push({ id: x.id, path: [...x.path], ...now });
    }
    this.layFlows();
    // Present only when it changed; a missing message means "unchanged", not zero.
    if (d.faction) this.takeFaction(d.faction);
    this.countLosses();
    this.plan = plan;
    this.takeCharge();
    this.layPlan();
    if (d.scores.length) this.scores = d.scores.map(products);
    this.emit("delta");
    return true;
  }

  setStatus(s: MatchStatus) {
    this.status = statusFrom(s);
    this.emit("status");
  }

  /** The mission of an order given now, null where it cannot be given, undefined when that is not known ({@link Designator}). */
  designate(task: Task): Mission | null | undefined {
    return this.designator.designate(this.provinces, this.factionId, task);
  }

  division(id: number): Division | undefined {
    const i = search(this.divisions, id);
    return i >= 0 ? this.divisions[i] : undefined;
  }

  /** Whether the server has yet to hear where some division goes in the end: the staff holds back what changes far off. */
  heldBack(): boolean {
    return this.divisions.some((d) => d.own && !d.retreating && d.path.length > 0 && d.path.at(-1) !== d.walk.path.at(-1));
  }

  army(id: number): Army | undefined {
    return this.armies.find((a) => a.id === id);
  }

  /** The player's corps by their places, without those told to dissolve. */
  corps(): Army[] {
    return this.armies.filter((a) => !a.field && !a.dissolved && !this.plans.dissolving(a.id)).sort((a, b) => a.place - b.place);
  }

  /**
   * The number of a corps on its card, from 1, or 0 for anything else. The first nine keys select them by it. It is
   * that of its place, like its name: it stays when another one is dissolved.
   */
  corpsNumber(id: number): number {
    return this.plans.dissolving(id) ? 0 : (this.army(id)?.place ?? 0);
  }

  /** Own divisions of an army that are still alive. */
  armyDivisions(id: number): Division[] {
    return this.divisions.filter((d) => d.own && d.army === id);
  }

  /**
   * Whether a province is out of sight. A lake never is: nothing can be on it, so it has nothing to
   * hide, whatever the server's view says. The sea is like land: warships lie there unseen.
   */
  inFog(province: number): boolean {
    const view = this.provinces[province];
    if (!view || !this.static?.provinces[province]) return false;
    return !view.visible && this.static.reachable(province);
  }

  /** What a province can hold, in products. */
  storage(p: ProvinceState): number {
    const { hubStorage = [], cellStorage = 0 } = this.static?.economy ?? {};
    return p.hub > 0 ? (hubStorage[p.hub - 1] ?? 0) : cellStorage;
  }

  /** Whether there is no room left. A factory there makes nothing. */
  isFull(p: ProvinceState): boolean {
    return !!p.own && p.own.stock >= this.storage(p) - 0.0005;
  }

  /** The player's factories that stand still for want of room. A battle stops one for another reason. */
  stopped(): number[] {
    return this.provinces.flatMap((p, id) => (p.factory > 0 && !p.inBattle && this.isFull(p) ? [id] : []));
  }

  /** What comes to a province and what leaves it, by the province at the other end, what moves most first. */
  traffic(province: number): { coming: Traffic[]; going: Traffic[] } {
    const sum = (end: (path: number[]) => number, other: (path: number[]) => number, gathers: number[]) => {
      const by = new Map<number, Traffic>();
      for (const { path, moved, left, lost } of this.sends) {
        if (end(path) !== province) continue;
        const at = by.get(other(path)) ?? { other: other(path), moved: 0, left: 0, lost: 0 };
        by.set(at.other, { other: at.other, moved: at.moved + moved, left: at.left + left, lost: at.lost + lost });
      }
      for (const other of gathers) if (!by.has(other)) by.set(other, { other, moved: 0, left: 0, lost: 0, gathers: true });
      return [...by.values()].sort((x, y) => y.moved - x.moved || y.left - x.left || x.other - y.other);
    };
    const [from, to] = [(path: number[]) => path[0], (path: number[]) => path[path.length - 1]];
    const { gathering } = this.supply;
    return {
      coming: sum(to, from, gathering.filter((g) => g.to === province).map((g) => g.from)),
      going: sum(from, to, gathering.filter((g) => g.from === province).map((g) => g.to)),
    };
  }

  /** What the player's hubs hold and could hold, in products. */
  stockpile(): { stock: number; storage: number } {
    let stock = 0;
    let storage = 0;
    for (const p of this.provinces) {
      if (!p.own || p.hub <= 0) continue;
      stock += p.own.stock;
      storage += this.storage(p);
    }
    return { stock, storage };
  }

  /**
   * How the player can use a railway: "cut" while another faction holds one of its ends, or both are fought over,
   * "full" when it carried all it can in the last tick, "inward" when one end is fought over and nothing went along: products
   * still go there, but none leave. Else "open".
   * Undefined for a railway the player holds neither end of, or that is not built yet.
   */
  railState(r: Rail): RailState | undefined {
    if (r.level === 0) return undefined;
    const ends = [this.provinces[r.a], this.provinces[r.b]];
    const ours = ends.filter((p) => p?.controller === this.factionId).length;
    if (ours === 0) return undefined;
    if (ours < 2 || r.flow === undefined) return "cut";
    const fought = ends.filter((p) => p.inBattle).length;
    if (!r.flow && fought) return fought === 2 ? "cut" : "inward";
    return isFullWay(r.flow, this.railCapacity(r)) ? "full" : "open";
  }

  /** The railway between two provinces, the lower one first. */
  rail(a: number, b: number): Rail | undefined {
    return this.rails.find((r) => r.a === a && r.b === b);
  }

  railCapacity(r: Rail): number {
    return this.static?.economy.railCapacity[r.level - 1] ?? Infinity;
  }

  divisionsIn(province: number): Division[] {
    return this.divisions.filter((d) => d.province === province);
  }

  /**
   * Whether a division attacks the province it is in. It walks in and fights
   * there, and takes control only when no defender is left, so a division in a
   * province its faction does not hold is an attacker unless it is retreating. Nobody holds the sea.
   */
  attacks(d: Division): boolean {
    const p = this.provinces[d.province];
    return !!p && !d.retreating && p.controller !== d.faction && !this.static?.isSea(d.province);
  }

  /** Whether it is on the water. Warships always are. */
  afloat(d: Division): boolean {
    return !!this.static?.isSea(d.province);
  }

  isShip(d: Division): boolean {
    return !!this.static?.unitTypes[d.type]?.naval;
  }

  /** Whether this is a warship, and still there. */
  naval(id: number): boolean {
    const d = this.division(id);
    return !!d && this.isShip(d);
  }

  /** Whether it is a warship too worn to strike the divisions and supplies that pass. It fights warships still. */
  isWeary(d: Division): boolean {
    return this.isShip(d) && this.isSpent(d);
  }

  /** Whether it has too little organization left to attack, or to go ashore where the land is not its own. */
  isSpent(d: Division): boolean {
    const type = this.static?.unitTypes[d.type];
    return !!type && d.org * 1000 < type.maxOrg * this.static!.minAdvanceOrg;
  }

  /** The seas where warships of the player's are mended: those by a port that is not fought over, with no enemy warship in sight. */
  havens(): number[] {
    const st = this.static!;
    const ports = this.provinces.flatMap((p, id) => (this.isPort(id) && !p.inBattle ? [id] : []));
    const barred = new Set(this.divisions.filter((d) => !d.own && this.isShip(d)).map((d) => d.province));
    return [...new Set(ports.flatMap((p) => st.lanes[p].filter((sea) => st.isSea(sea) && !barred.has(sea))))];
  }

  /** Whether warships of the player's are built and mended there: a hub of theirs by the sea. */
  isPort(province: number): boolean {
    const p = this.provinces[province];
    return !!p?.own && p.hub > 0 && !!this.static?.isHarbor(province);
  }
}
