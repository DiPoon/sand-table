// What an order would take on if it were given now: the preview that follows the pointer, and the
// orders that the staff has not answered yet. The answer is the staff's own: the page runs the same
// WebAssembly as the thread of the staff (docs/operations.md section 8), only for this. What is
// hostile, where a nation's mainland is and which land hangs together is decided there alone
// (crates/staff/src/objectives.rs). The staff in the other thread could be asked as well, but it is
// busy with every tick, and what the pointer draws cannot wait.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { RejectReason, type StaticData, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind, MissionSchema, type Mission as MissionMessage, TaskKind, TaskSchema } from "./gen/sandtable/v1/staff_pb";
import type { Staff } from "./staff";
import type { Mission, ProvinceState, StaticInfo, Task } from "./store";

export function sorted(ids: Iterable<number>): number[] {
  return [...ids].sort((a, b) => a - b);
}

export function persistent(mission: Mission): boolean {
  return mission.kind === MissionKind.OCCUPY || mission.kind === MissionKind.SWEEP;
}

export function missionFrom(m: MissionMessage): Mission {
  return {
    kind: m.kind,
    targets: [...m.targets],
    territory: [...m.territory],
    borders: m.borders.map(({ friendly, hostile }) => ({ friendly, hostile })),
    nations: [...m.nations],
    everyone: m.everyone,
    ports: [...m.ports],
    coast: [...m.coast],
    shore: m.shore,
  };
}

const painted = ({ provinces }: Task): Mission =>
  ({ kind: MissionKind.OCCUPY, targets: sorted(new Set(provinces)), territory: [], borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false });

/** Waits this long before it asks again for a staff that did not come. */
const AGAIN_MS = 2000;
/** So many ways are kept before they are asked for again. */
const MOST_WAYS = 1000;

/**
 * Asks the staff what an order would take on, and which way a division would go. It holds the map only: the control, the factories and the hubs
 * go along with every question, so that no answer can be about an earlier view.
 */
export class Designator {
  private staff: Staff | null = null;
  /** The map, as the staff reads it: kept for one that has to start again. */
  private map: Uint8Array | null = null;
  /** How many provinces the map has that the staff was given. 0 = it has none yet, and cannot answer. */
  private cells = 0;
  private size = 0;
  private loading = false;
  private asked = -Infinity;
  private load: (() => Promise<Staff>) | null = null;
  private changed: () => void = () => {};
  private down = false;

  /** Starts it. `changed` is called once it is there, or did not come. */
  start(load: () => Promise<Staff>, changed: () => void) {
    this.load = load;
    this.changed = changed;
    this.fetch();
  }

  /** Who holds each province, as of the last way that was asked for, and how often that has changed. */
  private control: Uint8Array | null = null;
  private held = 0;
  /** The ways that were asked for, and when. The preview asks again with every view, mostly the same. */
  private readonly ways = new Map<string, { path: number[] | null; held: number }>();

  /** Takes a staff that is there already. */
  use(staff: Staff) {
    this.staff = staff;
    this.chart();
  }

  /** Another map: what comes with the Welcome. */
  setMap(data: StaticData) {
    this.map = toBinary(StaticDataSchema, data);
    this.size = data.provinces.length;
    this.chart();
  }

  /** Whether the last one did not come, or failed, rather than being on its way for the first time. It is asked for again. */
  get failed(): boolean {
    return this.down;
  }

  private fetch() {
    if (!this.load || this.loading || performance.now() - this.asked < AGAIN_MS) return;
    this.loading = true;
    this.asked = performance.now();
    this.load().then(
      (staff) => {
        this.loading = false;
        this.use(staff);
        this.changed();
      },
      (e: unknown) => {
        this.loading = false;
        this.down = true;
        console.warn("no preview of orders:", e);
        this.changed();
      },
    );
  }

  private chart() {
    this.cells = 0;
    this.ways.clear();
    this.control = null;
    if (this.staff && this.map && this.ask((staff) => staff.chart(this.map!)) !== undefined) {
      this.cells = this.size;
      this.down = false;
    }
  }

  /** One that failed may have stopped in the middle of something: another one takes its place. */
  private ask<T>(question: (staff: Staff) => T): T | null | undefined {
    try {
      return question(this.staff!) ?? null;
    } catch (e) {
      console.warn("the preview of orders failed:", e);
      this.staff = null;
      this.down = true;
      return undefined;
    }
  }

  /**
   * The mission of an order given now; null where it cannot be given. Undefined while the staff is
   * not there: then nobody here can tell, and the order can be given all the same. Only an
   * occupation shows even then, as it is the land that was painted, whoever holds it.
   */
  designate(provinces: readonly Pick<ProvinceState, "controller" | "factory" | "hub">[], faction: number, task: Task): Mission | null | undefined {
    if (!task.provinces.length) return null; // all of it erased
    if (!this.staff) this.fetch();
    const unasked = task.kind === TaskKind.OCCUPY ? painted(task) : undefined;
    if (!this.staff || !this.cells) return unasked;
    const { cells } = this;
    if (!faction || provinces.length !== cells || task.provinces.some((p) => p < 0)) return null;
    const order = toBinary(TaskSchema, create(TaskSchema, task));
    const question = new Uint8Array(1 + 3 * cells + order.length);
    question[0] = faction;
    for (let i = 0; i < cells; i++) {
      question[1 + i] = provinces[i].controller;
      question[1 + cells + i] = provinces[i].factory;
      question[1 + 2 * cells + i] = provinces[i].hub;
    }
    question.set(order, 1 + 3 * cells);
    const answer = this.ask((staff) => staff.designate(question));
    if (answer === undefined) return unasked; // it stopped on this very question
    return answer && (answer.length ? missionFrom(fromBinary(MissionSchema, answer)) : null);
  }

  /**
   * The way of a unit of this type that is ordered from one province to another now, without the
   * first. Null where it cannot go, and undefined while the staff is not there to tell.
   */
  route(provinces: readonly Pick<ProvinceState, "controller">[], faction: number, type: number, from: number, to: number): number[] | null | undefined {
    return this.routes(provinces, faction, [{ type, from }], to, Infinity).paths[0];
  }

  /**
   * The ways of several units to one place, as {@link route} tells them, in about so many milliseconds. What there is
   * no time for has the answer from before who holds what last changed, or undefined if there is none. `left` says
   * whether any way is missing, or only out of date: ask again for those. The oldest answers are the first to be renewed.
   */
  routes(
    provinces: readonly Pick<ProvinceState, "controller">[], faction: number, units: readonly { type: number; from: number }[], to: number, ms: number,
  ): { paths: (number[] | null | undefined)[]; left: "" | "old" | "missing" } {
    if (!this.staff) this.fetch();
    if (!this.staff || !this.cells) return { paths: units.map(() => undefined), left: "" };
    if (!faction || provinces.length !== this.cells || to < 0) return { paths: units.map(() => null), left: "" };
    if (!this.control || provinces.some((p, i) => p.controller !== this.control![i])) {
      this.control = Uint8Array.from(provinces, (p) => p.controller);
      this.held++;
    }
    if (this.ways.size >= MOST_WAYS) this.ways.clear();
    const known = units.map(({ type, from }) => {
      const key = [faction, type, from, to].join();
      return { key, type, from, way: from < 0 ? { path: null, held: this.held } : this.ways.get(key) };
    });
    const begun = performance.now();
    let left: "" | "old" | "missing" = "";
    let longest = 0;
    let asked = 0;
    const age = (k: (typeof known)[number]) => k.way?.held ?? -1;
    for (const k of known.filter((k) => age(k) < this.held).sort((a, b) => age(a) - age(b))) {
      const before = performance.now() - begun;
      if (asked++ && before + longest >= ms) {
        left = k.way ? "old" : "missing"; // those that are missing come first
        break;
      }
      const path = this.askWay(faction, k.type, k.from, to);
      if (path === undefined) return { paths: units.map(() => undefined), left: "" };
      longest = Math.max(longest, performance.now() - begun - before);
      k.way = { path, held: this.held };
      this.ways.set(k.key, k.way);
    }
    return { paths: known.map((k) => k.way?.path), left };
  }

  private askWay(faction: number, type: number, from: number, to: number): number[] | null | undefined {
    if (!this.staff) return undefined;
    const question = new Uint8Array(10 + this.cells);
    const head = new DataView(question.buffer);
    head.setUint8(0, faction);
    head.setUint8(1, type);
    head.setUint32(2, from, true);
    head.setUint32(6, to, true);
    question.set(this.control!, 10);
    const answer = this.ask((staff) => staff.route(question));
    if (!answer) return undefined;
    const steps = new DataView(answer.buffer, answer.byteOffset, answer.byteLength);
    return answer.length ? Array.from({ length: answer.length / 4 }, (_, i) => steps.getUint32(4 * i, true)) : null;
  }
}

/** The names of the nations a front or a destroy is about; null for missions that take no nation, or any. */
export function nationNames(st: StaticInfo, mission: Mission): string[] | null {
  const { kind, nations, everyone, shore } = mission;
  if (everyone || shore || kind !== MissionKind.FRONT && kind !== MissionKind.POCKET && kind !== MissionKind.MAINLAND) return null;
  return nations.map((id) => {
    const f = st.faction(id);
    return f ? f.name || f.key : String(id);
  });
}

/**
 * Whether the plan has a place for an order. A replacement may change mission type. Only the last
 * slot can hold a persistent mission. Without a mission (undefined, see {@link Designator}) only
 * the place is looked at.
 */
export function checkTask(
  st: StaticInfo, queue: Mission[], task: Task, mission: Mission | null | undefined, index = -1,
): RejectReason | null {
  if (index < 0) {
    if (queue.length && persistent(queue[queue.length - 1])) return RejectReason.PERSISTENT;
    if (queue.length > st.maxQueued) return RejectReason.PLAN_FULL;
  } else if (!queue[index] || queue[index].kind === MissionKind.BREACHED) return RejectReason.NO_OBJECTIVE;
  else if (task.kind === TaskKind.OCCUPY && !task.provinces.length && queue[index].kind === MissionKind.OCCUPY) {
    return null; // erasing the entire occupation
  }
  if (mission === undefined) return null;
  if (!mission) return task.kind === TaskKind.FRONT ? RejectReason.INVALID_LINE : RejectReason.INVALID_TARGET;
  if (index >= 0 && index < queue.length - 1 && persistent(mission)) return RejectReason.PERSISTENT;
  return null;
}
