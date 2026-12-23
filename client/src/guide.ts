// The first match, followed along (docs/README.md, "첫 판 따라 하기"): what a player who knows none of
// the words does next. Three things for each corps: pick it, mark what it is to destroy, start the
// operation. Which of them comes next is read off the match itself, never counted: it goes on when
// the player has done it, by whatever button or key, and back when the player took it back.

import { persistent } from "./area";
import { MissionKind } from "./gen/sandtable/v1/staff_pb";
import { independent, type Tool } from "./ops";
import type { Army, StaticInfo } from "./store";

/** "off" once the player has been through it, or skipped it. For the browser, not for a match. */
const KEY = "sandtable.guide";

export type Step =
  /** Pick one of these corps, which have not set out. */
  | { kind: "pick"; corps: number[] }
  /** Take the tool that destroys in hand. */
  | { kind: "tool" }
  /** Click land of the enemy with it. */
  | { kind: "target" }
  /** The corps has an order that nothing can follow: take it back. */
  | { kind: "clear"; mission: MissionKind }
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
  /** The corps that have divisions: the others have nobody to send. */
  manned: ReadonlySet<number>;
  /** The organization that is selected, 0 for none or several. */
  army: number;
  tool: Tool | null;
}

/** What 섬멸 on land of the enemy gives. On the own land it gives a sweep, which waits for an encirclement. */
const destroys = ({ queue }: Army) => queue.some(({ kind }) => kind === MissionKind.MAINLAND || kind === MissionKind.POCKET);

/** A corps, told from a later one with its number. */
const named = ({ id, founded }: Army) => `${id} ${founded}`;

/** Only a match of two nations is followed along: there every corps goes for the other one. Among several that would be bad advice. */
export const teaches = (st: Pick<StaticInfo, "factions">) => st.factions.length === 2;

export class Guide {
  /** The corps that have set out in this match. One that is done with its order, or was stopped, is not asked for again. */
  private readonly sent = new Set<string>();
  private following: boolean;
  private finished = false;
  /** The match stands still for the player to read, or has done so. */
  private holding: "not yet" | "now" | "over" = "not yet";
  /** Paused or not, as last asked for, until the server has done it. */
  private asked: boolean | null = null;

  constructor(private readonly storage: Pick<Storage, "getItem" | "setItem" | "removeItem">) {
    this.following = storage.getItem(KEY) !== "off";
  }

  /** Whether the match is followed along, or the next one is to be. */
  get on(): boolean {
    return this.following;
  }

  /** The player asks for it, or skips it. */
  follow(on: boolean) {
    this.following = on;
    this.keep(on);
  }

  /** Another match: its corps have the numbers of the old ones. */
  startOver() {
    this.sent.clear();
    if (this.finished) this.following = false;
    this.finished = false;
    this.holding = "not yet";
    this.asked = null;
  }

  /**
   * Whether to pause the match, or to let it go on, if either. One corps alone is too weak (docs/first-match-plan.md), so
   * against the computer the match stands still from the start until every corps is ready. A match with another person is left
   * alone, also while that one is away. A player who lets it go on before that is not stopped again. One that stands still
   * already goes on at the end as well: a reload leaves it so, as the server pauses a match that nobody is in.
   */
  hold(followed: Followed | null, { computer, paused }: { computer: boolean; paused: boolean }): boolean | null {
    if (this.asked === paused) this.asked = null;
    const reading = followed !== null && followed.step.kind !== "done";
    if (this.holding === "not yet" && reading && computer && (paused || !followed.sent)) {
      this.holding = "now";
      return paused ? null : (this.asked = true);
    }
    if (this.holding !== "now" || reading) return null;
    this.holding = "over";
    return this.stands(paused) ? (this.asked = false) : null;
  }

  /** Whether the match stands still once the server has done what `hold` asked for. */
  stands(paused: boolean): boolean {
    return this.asked ?? paused;
  }

  /** What to do next, or null when there is nobody to lead or it is not followed. */
  next({ armies, manned, army, tool }: Scene): Followed | null {
    if (!this.following) return null;
    const corps = armies.filter((a) => !a.field && manned.has(a.id));
    if (!corps.length) return null;
    for (const c of corps) {
      // A corps without orders of its own goes by those of its field army.
      const led = independent(c) ? c : (armies.find((a) => a.id === c.parent) ?? c);
      if (led.running && destroys(led)) this.sent.add(named(c));
    }
    const left = corps.filter((c) => !this.sent.has(named(c)));
    const at = (step: Step): Followed => ({ step, sent: corps.length - left.length, all: corps.length });
    if (this.finished || !left.length) {
      if (!this.finished) this.keep(false); // a reload does not start over
      this.finished = true;
      return at({ kind: "done" });
    }
    const chosen = armies.find((a) => a.id === army);
    if (!chosen || !left.some((c) => c === chosen || (chosen.field && c.parent === chosen.id))) {
      return at({ kind: "pick", corps: left.map((c) => c.id) });
    }
    if (destroys(chosen)) return at({ kind: "run" });
    const last = chosen.queue.at(-1);
    if (last && (persistent(last) || last.kind === MissionKind.BREACHED)) return at({ kind: "clear", mission: last.kind });
    return at({ kind: tool === "destroy" ? "target" : "tool" });
  }

  private keep(on: boolean) {
    try {
      if (on) this.storage.removeItem(KEY);
      else this.storage.setItem(KEY, "off");
    } catch {
      // Full: this page still knows.
    }
  }
}
