// Short notifications at the bottom of the map.

import { el } from "./dom";

export type ToastKind = "info" | "error";

/** A notification that has just come up under the pointer is not what the player meant to click. */
const SETTLE_MS = 500;
const DRAG = 4; // px, as on the map

export class Toasts {
  private readonly root: HTMLElement;

  /** `map` lies behind: whatever is not a click on a notification belongs to it. */
  constructor(parent: HTMLElement, private readonly map: HTMLElement) {
    this.root = el("div", "toasts", parent);
    this.root.setAttribute("role", "status");
    this.root.setAttribute("aria-live", "polite");
  }

  /** With `open`, a click on it goes there. */
  show(text: string, kind: ToastKind = "info", ms = 4000, open?: { hint: string; go: () => void }) {
    const t = el("div", `toast ${kind}`, this.root, text);
    if (open) {
      t.title = open.hint;
      t.addEventListener("click", () => {
        t.remove();
        open.go();
      });
      this.letThrough(t);
      setTimeout(() => t.classList.add("link"), SETTLE_MS);
    }
    while (this.root.children.length > 5) this.root.firstElementChild?.remove();
    setTimeout(() => {
      t.classList.add("leaving");
      setTimeout(() => t.remove(), 300);
    }, ms);
    return t;
  }

  /** Drags, strokes, the wheel and the other buttons go on to the map. */
  private letThrough(t: HTMLElement) {
    let pressed: PointerEvent | null = null;
    t.addEventListener("pointerdown", (e) => {
      if (e.button === 0) pressed = e;
      else this.map.dispatchEvent(new PointerEvent(e.type, e));
    });
    t.addEventListener("pointermove", (e) => {
      if (!pressed || Math.hypot(e.clientX - pressed.clientX, e.clientY - pressed.clientY) < DRAG) return;
      // The map captures the pointer, and gets the rest of the drag and the release itself.
      this.map.dispatchEvent(new PointerEvent("pointerdown", pressed));
      this.map.dispatchEvent(new PointerEvent("pointermove", e));
      pressed = null;
    });
    for (const over of ["pointerup", "pointercancel", "pointerleave"]) t.addEventListener(over, () => (pressed = null));
    t.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      this.map.dispatchEvent(new MouseEvent(e.type, e));
    });
    t.addEventListener("wheel", (e) => {
      e.preventDefault();
      this.map.dispatchEvent(new WheelEvent(e.type, e));
    }, { passive: false });
  }
}
