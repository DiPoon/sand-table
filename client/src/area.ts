// The preview uses the public map and one army's own orders. The server checks
// each new command again. See crates/sim/src/area.rs and the shared fixtures.

import { RejectReason, TaskKind } from "./gen/sandtable/v1/sandtable_pb";
import type { Army, Front, StaticInfo, Task } from "./store";

export interface Picture {
  faction: number;
  control: number[];
  front: Front | null;
  hasOccupation?: boolean;
}

export const MAX_FRONT = 256;

export function sorted(ids: Iterable<number>): number[] {
  return [...ids].sort((a, b) => a - b);
}

export function isFront(kind: TaskKind): boolean {
  return kind === TaskKind.TRACKING || kind === TaskKind.FIXED;
}

export function newFront(task: Task): Front {
  const original = sorted(task.provinces);
  return { kind: task.kind, original, current: [...original] };
}

/** Only the fill tool calls this. The resulting set travels on the wire. */
export function flood(st: StaticInfo, picture: Picture, seed: number): number[] {
  const foreign = (p: number) => st.passable(p) && picture.control[p] !== picture.faction;
  if (!foreign(seed)) return [];
  const area = new Set([seed]);
  for (const p of area) {
    for (const q of st.neighbours[p]) if (foreign(q)) area.add(q);
  }
  return sorted(area);
}

/** Every separate group must touch the assigned front through selected cells. */
function reachable(st: StaticInfo, picture: Picture, targets: number[]): boolean {
  const left = new Set(targets);
  const queue = picture.front!.current.filter((p) => picture.control[p] === picture.faction);
  for (const p of queue) {
    for (const q of st.neighbours[p]) if (left.delete(q)) queue.push(q);
  }
  return left.size === 0;
}

/** Validate only a new order. Already registered targets survive later changes. */
export function checkTask(st: StaticInfo, picture: Picture, queued: number, task: Task): RejectReason | null {
  if (queued >= 1 + st.maxQueued) return RejectReason.PLAN_FULL;
  if (task.kind === TaskKind.OCCUPY && picture.front?.kind === TaskKind.FIXED && picture.hasOccupation) {
    return RejectReason.PLAN_FULL;
  }
  const cells = task.provinces;
  if (cells.some((p) => !Number.isInteger(p) || p < 0 || p >= picture.control.length)) return RejectReason.UNKNOWN_PROVINCE;
  const friendly = (p: number) => picture.control[p] === picture.faction && st.passable(p);
  if (isFront(task.kind)) {
    if (cells.length === 0 || cells.length > MAX_FRONT || new Set(cells).size !== cells.length) return RejectReason.INVALID_LINE;
    if (cells.some((p, i) => !st.passable(p) || (i > 0 && !st.neighbours[cells[i - 1]].includes(p)))) return RejectReason.INVALID_LINE;
    if (!cells.every(friendly)) return RejectReason.NOT_FRIENDLY;
    return null;
  }
  if (task.kind === TaskKind.RALLY) {
    return cells.length === 1 && friendly(cells[0]) ? null : RejectReason.NOT_FRIENDLY;
  }
  if (task.kind !== TaskKind.OCCUPY || !cells.length || cells.some((p) => !st.passable(p) || friendly(p))) {
    return RejectReason.INVALID_TARGET;
  }
  if (!picture.front) return RejectReason.NO_OBJECTIVE;
  return reachable(st, picture, cells) ? null : RejectReason.OUT_OF_REACH;
}

/** Finish the specified orders on a private copy, without predicting battles or unit positions. */
export function projection(
  st: StaticInfo,
  control: readonly number[],
  faction: number,
  plan: Pick<Army, "front" | "queue">,
): Picture {
  const out: Picture = { faction, control: [...control], front: plan.front };
  for (const task of plan.queue) {
    if (isFront(task.kind)) out.front = newFront(task);
    else if (task.kind === TaskKind.OCCUPY) {
      out.hasOccupation = true;
      occupy(st, out, task.provinces);
    }
  }
  return out;
}

/** Advances the tracking front as public control changes. Fixed objectives never move. */
function occupy(st: StaticInfo, picture: Picture, targets: number[]) {
  const { front, control, faction } = picture;
  const contact = (p: number) => st.neighbours[p].some((q) => st.passable(q) && control[q] !== faction);
  const gains = new Set(targets.filter((p) => control[p] !== faction));
  const previous = new Set(front?.current.filter(contact));
  for (const p of gains) control[p] = faction;
  if (front?.kind !== TaskKind.TRACKING) return;

  // Grow from new contact cells through this order's gains. Only those
  // components with a replacement can displace an old contact point.
  const edge = [...gains].filter(contact);
  const advancing = new Set(edge);
  for (const p of advancing) {
    for (const q of st.neighbours[p]) if (gains.has(q)) advancing.add(q);
  }
  const current = new Set(edge);
  for (const p of front.current) {
    if (control[p] !== faction) {
      const fallback = st.neighbours[p].filter((q) => control[q] === faction && st.passable(q));
      if (!fallback.length) current.add(p);
      for (const q of fallback) current.add(q);
    } else if (!previous.has(p) || contact(p) || !st.neighbours[p].some((q) => advancing.has(q))) {
      current.add(p);
    }
  }
  picture.front = { ...front, current: sorted(current) };
}
