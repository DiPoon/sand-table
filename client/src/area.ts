// Designation previews use public, current control only. Once the order is
// given the staff tracks its mission, even while stopped or queued. The staff
// designates by the same rules (crates/staff/src/objectives.rs), but in another
// thread: what the pointer draws cannot wait for its answer. area.test.ts holds
// the two together.

import { RejectReason } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind, TaskKind } from "./gen/sandtable/v1/staff_pb";
import type { Mission, StaticInfo, Task } from "./store";

export function sorted(ids: Iterable<number>): number[] {
  return [...ids].sort((a, b) => a - b);
}

/**
 * Whether land is hostile to a faction. What a front, a destroy or a sweep takes
 * is told apart here alone: for now all land that is not ours, unclaimed land too.
 */
function hostile(faction: number, owner: number): boolean {
  return owner !== faction;
}

export function persistent(mission: Mission): boolean {
  return mission.kind === MissionKind.OCCUPY || mission.kind === MissionKind.SWEEP;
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

/**
 * Provinces in the mainland of their nation: of the pieces of a nation's land,
 * the one with the most factory levels, then the most provinces. Pieces that
 * tie are all mainland, so that a lower ID never decides.
 */
export function mainlands(st: StaticInfo, control: readonly number[], factories: readonly number[]): boolean[] {
  const piece = new Array<number>(control.length).fill(-1);
  const scores: [number, number][] = [];
  const best = new Map<number, [number, number]>();
  for (let start = 0; start < control.length; start++) {
    const owner = control[start];
    if (!owner || piece[start] >= 0 || !st.passable(start)) continue;
    const id = scores.length;
    const score: [number, number] = [0, 0];
    piece[start] = id;
    const stack = [start];
    while (stack.length) {
      const p = stack.pop()!;
      score[0] += factories[p] ?? 0;
      score[1] += 1;
      for (const q of st.neighbours[p]) {
        if (piece[q] < 0 && control[q] === owner && st.passable(q)) {
          piece[q] = id;
          stack.push(q);
        }
      }
    }
    scores.push(score);
    const top = best.get(owner);
    if (!top || score[0] > top[0] || (score[0] === top[0] && score[1] > top[1])) best.set(owner, score);
  }
  return control.map((owner, p) => {
    const top = best.get(owner);
    const score = scores[piece[p]];
    return !!owner && !!top && !!score && score[0] === top[0] && score[1] === top[1];
  });
}

/** `factories` holds the public factory level of each province. */
export function designate(
  st: StaticInfo, control: readonly number[], factories: readonly number[], faction: number, task: Task,
): Mission | null {
  const cells = task.provinces;
  if (!cells.length || cells.some((p) => !st.passable(p))) return null;
  const mission: Mission = { kind: MissionKind.UNSPECIFIED, targets: [], territory: [], borders: [], nations: [], everyone: false };
  if (task.kind === TaskKind.OCCUPY) {
    mission.kind = MissionKind.OCCUPY;
    mission.targets = sorted(new Set(cells));
    return mission;
  }
  if (cells.length !== 1 || control.length !== st.provinces.length || factories.length !== control.length) return null;
  const [seed] = cells;
  const friendly = (p: number) => control[p] === faction;
  const enemy = (p: number) => st.passable(p) && hostile(faction, control[p]);
  // The land connected to the clicked province, all of one owner.
  const land = () => flood(st, seed, (p) => control[p] === control[seed]);
  let mainland: boolean[] | undefined;
  const inMainland = (p: number) => (mainland ??= mainlands(st, control, factories))[p];

  if (task.kind === TaskKind.FRONT) {
    mission.kind = MissionKind.FRONT;
    if (friendly(seed)) {
      // Every hostile border of this land, whichever nation it is with.
      mission.everyone = true;
      for (const p of land()) for (const q of st.neighbours[p]) if (enemy(q)) mission.borders.push({ friendly: p, hostile: q });
    } else if (enemy(seed)) {
      // Every border between that land and ours, however many pieces ours is in.
      if (control[seed]) mission.nations = [control[seed]];
      for (const q of land()) {
        for (const p of st.neighbours[q]) if (st.passable(p) && friendly(p)) mission.borders.push({ friendly: p, hostile: q });
      }
      mission.borders.sort((a, b) => a.friendly - b.friendly || a.hostile - b.hostile);
    }
    return mission.borders.length ? mission : null;
  }
  if (task.kind !== TaskKind.DESTROY) return null;

  if (enemy(seed)) {
    const nation = control[seed];
    mission.nations = nation ? [nation] : [];
    mission.targets = land();
    mission.kind = nation && mission.targets.some(inMainland) ? MissionKind.MAINLAND : MissionKind.POCKET;
    return mission;
  }
  // Land enclosed by ours and the sea, of any nation, and never land that holds a mainland.
  mission.kind = MissionKind.SWEEP;
  mission.territory = flood(st, seed, friendly);
  const seen = new Set<number>();
  for (const p of mission.territory) {
    for (const q of st.neighbours[p]) {
      if (!enemy(q) || seen.has(q)) continue;
      const area = flood(st, q, enemy);
      const pocket = !area.some(inMainland);
      for (const id of area) {
        seen.add(id);
        if (pocket) mission.targets.push(id);
      }
    }
  }
  mission.targets.sort((a, b) => a - b);
  return mission;
}

/** Whether an operation takes up all that another of the same kind, and about the same nation, would. */
export function covers(one: Mission, other: Mission): boolean {
  if (one.kind !== other.kind || one.everyone !== other.everyone || one.nations.join() !== other.nations.join()) return false;
  const borders = new Set(one.borders.map((b) => `${b.friendly}-${b.hostile}`));
  return other.borders.every((b) => borders.has(`${b.friendly}-${b.hostile}`)) &&
    other.targets.every((p) => one.targets.includes(p)) && other.territory.every((p) => one.territory.includes(p));
}

/** How many of the own provinces of one front another holds as well. */
export function shared(one: Mission, other: Mission): number {
  if (one.kind !== MissionKind.FRONT || other.kind !== MissionKind.FRONT) return 0;
  const held = new Set(other.borders.map((b) => b.friendly));
  return new Set(one.borders.map((b) => b.friendly).filter((p) => held.has(p))).size;
}

/** The names of the nations a front or a destroy is about; null for missions that take no nation, or any. */
export function nationNames(st: StaticInfo, mission: Mission): string[] | null {
  const { kind, nations, everyone } = mission;
  if (everyone || kind !== MissionKind.FRONT && kind !== MissionKind.POCKET && kind !== MissionKind.MAINLAND) return null;
  return nations.map((id) => {
    const f = st.faction(id);
    return f ? f.name || f.key : String(id);
  });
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
