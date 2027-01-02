// How long a match lasts, as a row of buttons: in the lobby, and where one who plays alone picks a nation.

import { S } from "../strings";
import { el } from "./dom";

/** Ticks of a minute at speed 2, which a match with a limit opens with. */
const MINUTE = 120;
const LIMITS = [10 * MINUTE, 20 * MINUTE, 30 * MINUTE, 0];

/** How long that is, for a button or a sentence. */
export const lasts = (ticks: number) => (ticks ? S.limit.minutes(Math.round((10 * ticks) / MINUTE) / 10) : S.limit.none);

export class LimitChoice {
  readonly root: HTMLFieldSetElement;
  private readonly choices: HTMLElement;
  private readonly hint: HTMLElement;

  /** `pick`: how long it is to last, in ticks, 0 for no limit. */
  constructor(parent: HTMLElement, pick: (ticks: number) => void) {
    this.root = el("fieldset", "lobby-limit", parent);
    el("legend", "", this.root, S.limit.title);
    this.choices = el("div", "limit-choices", this.root);
    this.hint = el("p", "limit-hint", this.root);
    this.choices.addEventListener("click", (e) => {
      const ticks = (e.target as HTMLElement).closest<HTMLElement>("button")?.dataset.ticks;
      if (ticks !== undefined) pick(Number(ticks));
    });
  }

  /** `others`: limits that need not be among ours, as that of the scenario, or one picked with another client. */
  update(picked: number, others: number[], host: boolean) {
    const limits = [...new Set([...LIMITS, ...others, picked])].sort((a, b) => (a || Infinity) - (b || Infinity));
    const key = limits.join();
    if (key !== this.choices.dataset.limits) {
      this.choices.dataset.limits = key;
      this.choices.replaceChildren();
      for (const ticks of limits) {
        const b = el("button", "", this.choices, lasts(ticks));
        b.type = "button";
        b.dataset.ticks = String(ticks);
      }
    }
    for (const b of this.choices.children as HTMLCollectionOf<HTMLButtonElement>) {
      const chosen = Number(b.dataset.ticks) === picked;
      b.setAttribute("aria-pressed", String(chosen));
      b.classList.toggle("active", chosen);
      b.disabled = !host;
      b.title = host ? "" : S.limit.hostOnly;
    }
    this.hint.textContent = picked ? S.limit.timed : S.limit.endless;
  }
}
