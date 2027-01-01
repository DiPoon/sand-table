// Small DOM helpers shared by the screens.

import { Absence } from "../gen/sandtable/v1/sandtable_pb";
import type { Player } from "../store";
import { S } from "../strings";

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls?: string,
  parent?: HTMLElement,
  text?: string,
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  parent?.appendChild(e);
  return e;
}

/** A coloured dot for a faction. */
export function swatch(color: string, parent?: HTMLElement): HTMLSpanElement {
  const s = el("span", "swatch", parent);
  s.style.background = color;
  return s;
}

/** Says of a player in a list that they are not there, and how, or that they read the guide. `shared`: others lead the nation with them. */
export function stateTag({ absence, reading }: Player, parent: HTMLElement, shared = false) {
  if (absence === Absence.UNSPECIFIED) {
    if (reading) el("span", "tag reader", parent, S.people.reader);
    return;
  }
  const gone = absence === Absence.GONE;
  el("span", "tag absent", parent, gone ? S.people.gone : S.people.quiet).title = S.people.awayHint(gone, shared);
}

/** A number of products as the screen shows it: whole, with separators. */
export const whole = (n: number) => Math.floor(n + 1e-6).toLocaleString("ko-KR");

/**
 * Puts off redrawing a part of the screen while a button is down on it. A
 * click needs its element to stay from the press to the release, and a view
 * that arrives in between would replace it.
 */
export class Press {
  private down = false;
  /** The last update put off, unless the click itself brought a newer one. */
  private late: (() => void) | null = null;

  constructor(root: HTMLElement) {
    root.addEventListener("pointerdown", (e) => {
      // An open list takes the release for itself. The elements of a list stay anyway.
      if ((e.target as HTMLElement).closest("select")) return;
      this.down = true;
      const over = new AbortController();
      const release = () => {
        over.abort();
        this.down = false;
        setTimeout(() => this.late?.()); // after the click
      };
      const { signal } = over;
      window.addEventListener("pointerup", release, { signal });
      window.addEventListener("pointercancel", release, { signal });
      // Released outside the window, where nobody could see it.
      window.addEventListener("pointermove", (e) => e.buttons || release(), { signal });
    });
  }

  /** Redraws now, or once the button is up. */
  redraw(update: () => void) {
    this.late = this.down ? update : null;
    if (!this.down) update();
  }
}

/** Only where it differs: a text that is written anew breaks off a press on it. */
export const setText = (e: HTMLElement, text: string) => {
  if (e.textContent !== text) e.textContent = text;
};
