// Dragging divisions from a list at the side to the card of a corps.

import { el } from "./dom";

const THRESHOLD = 6; // px before a press on a row becomes a drag

export interface Drag {
  /** The press has become a drag: what is written at the pointer. */
  begin(): string;
  /** The corps on whose card the divisions can be let go there, if the pointer is on one. */
  accepts(corps: number): boolean;
  /** The drag has ended by letting go, wherever that was. Not called when the browser took the pointer away. */
  released?(): void;
  drop(corps: number): void;
}

/** The card under the pointer, as ArmyBar draws them, of a corps that takes the divisions. */
function cardAt(e: PointerEvent, accepts: (corps: number) => boolean): HTMLElement | null {
  const card = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>(".army[data-army]:not(.field-army)");
  return card && accepts(Number(card.dataset.army)) ? card : null;
}

/** Follows a press on a row until it is let go. */
export function drag(press: PointerEvent, drag: Drag) {
  const { clientX: x, clientY: y, pointerId } = press;
  let ghost: HTMLElement | null = null;
  let over: HTMLElement | null = null;
  const done = new AbortController();
  const aim = (card: HTMLElement | null) => {
    over?.classList.remove("drop");
    over = card;
    over?.classList.add("drop");
  };
  const end = () => {
    done.abort();
    aim(null);
    ghost?.remove();
  };
  const { signal } = done;
  window.addEventListener("pointermove", (e) => {
    if (e.pointerId !== pointerId) return;
    if (!(e.buttons & 1)) return end(); // released outside the window
    if (!ghost) {
      if (Math.hypot(e.clientX - x, e.clientY - y) < THRESHOLD) return;
      ghost = el("div", "roster-drag", document.body, drag.begin());
    }
    ghost.style.left = `${e.clientX + 10}px`;
    ghost.style.top = `${e.clientY + 10}px`;
    aim(cardAt(e, drag.accepts));
  }, { signal });
  window.addEventListener("pointerup", (e) => {
    if (e.pointerId !== pointerId) return;
    const corps = ghost && cardAt(e, drag.accepts)?.dataset.army;
    if (ghost) drag.released?.();
    end();
    if (corps) drag.drop(Number(corps));
  }, { signal });
  window.addEventListener("pointercancel", end, { signal });
}
