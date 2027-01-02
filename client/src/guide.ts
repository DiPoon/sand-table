// The first match, followed along (docs/README.md, "첫 판 따라 하기"): what a player who knows none of
// the words does next. Three things for each corps: pick it, mark what it is to destroy, start the
// operation. Which of them comes next is read off the match itself, never counted: it goes on when
// the player has done it, by whatever button or key, and back when the player took it back.

import { MissionKind, ProductionKind } from "./gen/sandtable/v1/staff_pb";
import { independent, type Tool } from "./ops";
import type { Army, Production } from "./store";

/** "off" once the player has been through it, or skipped it, and "later" when a match with an opponent came first. For the browser, not for a match. */
const KEY = "sandtable.guide";

export type Step =
  /** Pick one of these corps, which have not set out. */
  | { kind: "pick"; corps: number[] }
  /** Take the tool that destroys in hand. */
  | { kind: "tool" }
  /** Click land of the enemy with it. */
  | { kind: "target" }
  /** The corps has an order that comes before, and may never end: take it back. */
  | { kind: "clear"; mission: MissionKind }
  /** Let the match run: divisions were put in a corps that the server has yet to found. */
  | { kind: "found" }
  /** Start what is ordered. */
  | { kind: "run" }
  /** Every corps has set out. */
  | { kind: "done" };

export interface Followed {
  step: Step;
  /** How many corps have set out, of how many. */
  sent: number;
  all: number;
}

/** What the player has before them. */
export interface Scene {
  /** The corps and field armies, with the orders the player gave them. */
  armies: readonly Army[];
  /** The corps that have divisions: the others have nobody to send. Below 0: one that the server has yet to found. */
  manned: ReadonlySet<number>;
  /** The organization that is selected, 0 for none or several. */
  army: number;
  tool: Tool | null;
}

/** Whether it destroys as soon as it starts: 섬멸 on land of the enemy, with nothing before it. On the own land it gives a sweep, which waits for an encirclement. */
const destroys = ({ queue: [first] }: Army) => first?.kind === MissionKind.MAINLAND || first?.kind === MissionKind.POCKET;

/** Whether it goes for the enemy now. One that gathers somewhere does not run. Nothing is remembered: one that is stopped is asked again. */
const sentOut = (a: Army) => a.running && destroys(a);

/** Only a match of two nations is followed along: there every corps goes for the other one. Among several that would be bad advice. */
export const teaches = (st: { factions: readonly unknown[] }) => st.factions.length === 2;

export class Guide {
  private following: boolean;
  private finished = false;
  private later: boolean;
  /** The match stands still for the player to read, or has done so. */
  private holding: "not yet" | "now" | "over" = "not yet";
  /** Paused or not, as last asked for, until the server has done it. */
  private asked: boolean | null = null;

  constructor(private readonly storage: Pick<Storage, "getItem" | "setItem" | "removeItem">) {
    const was = storage.getItem(KEY);
    this.following = was === null;
    this.later = was === "later";
  }

  /** Whether the match is followed along, or the next one is to be. */
  get on(): boolean {
    return this.following;
  }

  /** The player asks for it, or skips it. */
  follow(on: boolean) {
    this.following = on;
    this.later = false;
    this.keep(on);
  }

  /** An opponent does not wait for one who reads: it is off from here on, though the player has not been through it. */
  putOff() {
    if (!this.following) return;
    this.follow(false);
    if (this.finished) return;
    this.later = true;
    this.write("later");
  }

  /** Whether the player has neither been through it nor skipped it. */
  get unread(): boolean {
    return this.following || this.later;
  }

  /** Another match. */
  startOver() {
    if (this.finished) this.following = false;
    this.finished = false;
    this.holding = "not yet";
    this.asked = null;
  }

  /**
   * Whether to pause the match, or to let it go on, if either. One corps alone is too weak (docs/first-match-plan.md), so
   * against the computer the match stands still from the start until every corps is ready. A match with another person is left
   * alone, also while that one is away. A player who lets it go on before that is not stopped again, and what they pause
   * after that is theirs. One that stands still when the page comes to it goes on at the end as well: a reload leaves it so, and
   * the server pauses a match that nobody comes back to.
   */
  hold(followed: Followed | null, { computer, paused }: { computer: boolean; paused: boolean }): boolean | null {
    if (this.asked === paused) this.asked = null;
    const reading = followed !== null && followed.step.kind !== "done";
    if (this.holding === "not yet" && reading && computer) {
      this.holding = paused || !followed.sent ? "now" : "over";
      return this.holding === "now" && !paused ? (this.asked = true) : null;
    }
    if (this.holding === "now" && !this.stands(paused)) this.holding = "over"; // the player let it go on
    return reading ? null : this.release(paused);
  }

  /** Has the match go on, if it stands still for the player to read. */
  release(paused: boolean): boolean | null {
    if (this.holding !== "now") return null;
    this.holding = "over";
    return this.stands(paused) ? (this.asked = false) : null;
  }

  /** The page joined again: what the server has not done of what was asked for, it never will. It is to be asked for again. */
  rejoined() {
    if (this.asked !== null) this.holding = this.asked ? "not yet" : "now";
    this.asked = null;
  }

  /** Whether the match stands still once the server has done what `hold` asked for. */
  stands(paused: boolean): boolean {
    return this.asked ?? paused;
  }

  /** What to do next, or null when there is nobody to lead or it is not followed. */
  next({ armies, manned, army, tool }: Scene): Followed | null {
    if (!this.following) return null;
    const corps = armies.filter((a) => !a.field && manned.has(a.id));
    const pending = [...manned].filter((id) => id < 0).length;
    const all = corps.length + pending;
    if (!all) return null;
    // A corps without orders of its own goes by those of its field army.
    const led = (c: Army) => (independent(c) ? c : (armies.find((a) => a.id === c.parent) ?? c));
    const left = corps.filter((c) => !sentOut(led(c)));
    const at = (step: Step): Followed => ({ step, sent: corps.length - left.length, all });
    if (!this.finished && !left.length && pending) return at({ kind: "found" });
    if (this.finished || !left.length) {
      if (!this.finished) this.keep(false); // a reload does not start over
      this.finished = true;
      return { step: { kind: "done" }, sent: all, all }; // also when the player stops one after that
    }
    const chosen = armies.find((a) => a.id === army);
    if (!chosen || !left.some((c) => c === chosen || led(c) === chosen)) {
      return at({ kind: "pick", corps: left.map((c) => c.id) });
    }
    if (destroys(chosen)) return at({ kind: "run" });
    // Whatever else comes first would have to end before it destroys anything, and a front or a sweep may never.
    if (chosen.queue.length) return at({ kind: "clear", mission: chosen.queue[0].kind });
    return at({ kind: tool === "destroy" ? "target" : "tool" });
  }

  private keep(on: boolean) {
    this.write(on ? null : "off");
  }

  private write(what: string | null) {
    try {
      if (what === null) this.storage.removeItem(KEY);
      else this.storage.setItem(KEY, what);
    } catch {
      // Full: this page still knows.
    }
  }
}

/** How full the hubs are to be, in percent, before the list builds factories or raises divisions, and which of these wait for that. `piles`: neither is on. */
export function savesUpTo({ lines, stock }: Pick<Production["list"], "lines" | "stock">): { goal: number; factories: boolean; divisions: boolean; piles: boolean } {
  const on = lines.filter((l) => l.on).map((l) => l.kind);
  const at = on.indexOf(ProductionKind.STOCK);
  const waits = (kind: ProductionKind) => at >= 0 && on.indexOf(kind) > at;
  return { goal: stock / 10, factories: waits(ProductionKind.FACTORIES), divisions: waits(ProductionKind.RAISE), piles: ![ProductionKind.FACTORIES, ProductionKind.RAISE].some((kind) => on.includes(kind)) };
}
