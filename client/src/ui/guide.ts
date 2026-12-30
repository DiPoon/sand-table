// The card that leads through the first match (guide.ts): the three things to do, which one is next
// and why. What to press lights up by itself, by `data-guide` on the game and `asked` on the cards
// (style.css).

import { type Followed, savesUpTo, type Step } from "../guide";
import { factionColor } from "../palette";
import { type Store, switchable } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

/** Which of the three things a step belongs to. */
const PART = { pick: 0, found: 0, tool: 1, target: 1, clear: 1, run: 2, done: 3 } satisfies Record<Step["kind"], number>;

export class GuideCard {
  readonly root: HTMLElement;
  private readonly parts: HTMLElement[];
  private readonly count: HTMLElement;
  private readonly text: HTMLElement;
  private readonly close: HTMLButtonElement;
  private shown = "";

  constructor(parent: HTMLElement, close: () => void) {
    this.root = el("section", "guide", parent);
    this.root.hidden = true;
    this.root.setAttribute("aria-label", S.guide.title);
    const head = el("div", "guide-head", this.root);
    el("strong", "", head, S.guide.title);
    this.count = el("span", "guide-count", head);
    this.close = el("button", "guide-close", head);
    this.close.type = "button";
    this.close.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
    this.close.addEventListener("click", close);
    const parts = el("ol", "guide-parts", this.root);
    this.parts = S.guide.parts.map((name) => el("li", "", parts, name));
    this.text = el("p", "guide-text", this.root);
    this.text.setAttribute("role", "status");
  }

  /** Shows what is next, or nothing. `paused`: the match stands still, or is about to. */
  update(store: Store, followed: Followed | null, paused: boolean) {
    this.root.hidden = !followed;
    if (!followed) {
      this.close.blur(); // as in the lobby: a hidden button keeps the focus for a moment
      return;
    }
    const { step, sent, all } = followed;
    const enemy = store.static!.factions.find((f) => f.id !== store.factionId)!; // the only one: `teaches`
    const spends = store.production.list.lines.some(({ kind, on }) => on && switchable(kind));
    const text = step.kind === "pick" ? (sent ? S.guide.pickNext : `${S.guide.pick} ${paused ? S.guide.waits : S.guide.runs}`)
      : step.kind === "target" ? S.guide.target(enemy.name || enemy.key)
      : step.kind === "clear" ? S.guide.clear(step.mission)
      // The match goes on by itself now, unless the player paused it.
      : step.kind === "done" ? [S.guide.done, spends ? S.guide.spends(savesUpTo(store.production.list)) : "", S.guide.change, store.timeLimit ? S.guide.aim : "", paused ? S.guide.paused : ""].filter(Boolean).join(" ")
      : S.guide[step.kind]();
    // The text is read out when it changes, and only then.
    const key = [step.kind, sent, all, text].join("\n");
    if (key === this.shown) return;
    this.shown = key;
    this.parts.forEach((part, i) => {
      part.classList.toggle("now", i === PART[step.kind]);
      part.classList.toggle("did", i < PART[step.kind]);
      if (i === PART[step.kind]) part.setAttribute("aria-current", "step");
      else part.removeAttribute("aria-current");
    });
    this.count.textContent = S.guide.count(sent, all);
    this.close.textContent = step.kind === "done" ? S.guide.close : S.guide.skip;
    this.text.replaceChildren(text);
    if (step.kind === "target") this.text.prepend(swatch(factionColor(enemy.id)));
  }
}
