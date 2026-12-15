// Designation previews use public, current control only. Once the order is
// applied the server tracks its mission, even while stopped or queued.
// See crates/sim/src/objectives.rs.

import { MissionKind, RejectReason, TaskKind } from "./gen/sandtable/v1/sandtable_pb";
import type { Mission, StaticInfo, Task } from "./store";

export function sorted(ids: Iterable<number>): number[] {
  return [...ids].sort((a, b) => a - b);
}

export function persistent(mission: Mission): boolean {
  return mission.kind === MissionKind.OCCUPY || mission.kind === MissionKind.SWEEP;
}

/** FNV-1a over the two sorted, length-prefixed lists as little-endian u32s. */
export function areaHash(mission: Mission): bigint {
  let hash = 14695981039346656037n;
  const word = (n: number) => {
    for (let shift = 0; shift < 32; shift += 8) {
      const byte = (n >>> shift) & 0xff;
      hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 1099511628211n);
    }
  };
  for (const ids of [mission.territory, mission.targets]) {
    word(ids.length);
    for (const id of ids) word(id);
  }
  return hash;
}

/** Expand across passable movement edges. A corner or an impassable lake never connects two areas. */
function flood(st: StaticInfo, seed: number, include: (p: number) => boolean): number[] {
  if (!include(seed)) return [];
  const area = new Set([seed]);
  for (const p of area) {
    for (const q of st.neighbours[p]) if (!area.has(q) && st.passable(q) && include(q)) area.add(q);
  }
  return sorted(area);
}

export function designate(st: StaticInfo, control: readonly number[], faction: number, task: Task): Mission | null {
  const cells = task.provinces;
  if (!cells.length || cells.some((p) => !st.passable(p))) return null;
  const mission: Mission = { kind: MissionKind.UNSPECIFIED, targets: [], territory: [], borders: [] };
  if (task.kind === TaskKind.OCCUPY) {
    mission.kind = MissionKind.OCCUPY;
    mission.targets = sorted(new Set(cells));
    return mission;
  }
  if (cells.length !== 1 || control.length !== st.provinces.length) return null;
  const [seed] = cells;
  const friendly = (p: number) => control[p] === faction;
  const hostile = (p: number) => st.passable(p) && !friendly(p);

  if (task.kind === TaskKind.FRONT) {
    mission.kind = MissionKind.FRONT;
    const contact = (p: number) => friendly(p) && st.neighbours[p].some(hostile);
    for (const p of flood(st, seed, contact)) {
      for (const q of st.neighbours[p]) if (hostile(q)) mission.borders.push({ friendly: p, hostile: q });
    }
    return mission.borders.length ? mission : null;
  }
  if (task.kind !== TaskKind.DESTROY) return null;

  // A captured capital no longer anchors its former owner's mainland.
  const mainland = (area: number[]) => area.some((p) => st.faction(control[p])?.capital === p);
  if (hostile(seed)) {
    mission.targets = flood(st, seed, hostile);
    mission.kind = mainland(mission.targets) ? MissionKind.MAINLAND : MissionKind.POCKET;
    return mission;
  }
  mission.kind = MissionKind.SWEEP;
  mission.territory = flood(st, seed, friendly);
  const seen = new Set<number>();
  for (const p of mission.territory) {
    for (const q of st.neighbours[p]) {
      if (!hostile(q) || seen.has(q)) continue;
      const area = flood(st, q, hostile);
      const pocket = !mainland(area);
      for (const id of area) {
        seen.add(id);
        if (pocket) mission.targets.push(id);
      }
    }
  }
  mission.targets.sort((a, b) => a - b);
  return mission;
}

/** A replacement may change mission type. Only the last slot can hold a persistent mission. */
export function checkTask(
  st: StaticInfo, queue: Mission[], task: Task, mission: Mission | null, index = -1,
): RejectReason | null {
  if (index < 0) {
    if (queue.length && persistent(queue[queue.length - 1])) return RejectReason.PERSISTENT;
    if (queue.length > st.maxQueued) return RejectReason.PLAN_FULL;
  } else if (!queue[index] || queue[index].kind === MissionKind.BREACHED) return RejectReason.NO_OBJECTIVE;
  else if (task.kind === TaskKind.OCCUPY && !task.provinces.length && queue[index].kind === MissionKind.OCCUPY) {
    return null; // erasing the entire occupation
  }
  if (!mission) return task.kind === TaskKind.FRONT ? RejectReason.INVALID_LINE : RejectReason.INVALID_TARGET;
  if (index >= 0 && index < queue.length - 1 && persistent(mission)) return RejectReason.PERSISTENT;
  return null;
}
