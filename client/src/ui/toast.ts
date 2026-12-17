// Short notifications at the bottom of the map.

import { el } from "./dom";

export type ToastKind = "info" | "error";

/** A notification that has just come up under the pointer is not what the player meant to click. */
const SETTLE_MS = 500;

export class Toasts {
  private readonly root: HTMLElement;
  private readonly links = new Map<Element, () => void>();

  constructor(parent: HTMLElement) {
    this.root = el("div", "toasts", parent);
    this.root.setAttribute("role", "status");
    this.root.setAttribute("aria-live", "polite");
  }

  /**
   * With `go`, a click on it goes there. It takes no pointer events itself:
   * the map below has every drag and stroke, and asks `follow` about clicks.
   */
  show(text: string, kind: ToastKind = "info", ms = 4000, go?: () => void) {
    const t = el("div", `toast ${kind}`, this.root, text);
    if (go) {
      setTimeout(() => {
        this.links.set(t, go);
        t.classList.add("link");
      }, SETTLE_MS);
    }
    while (this.root.children.length > 5) this.root.firstElementChild?.remove();
    setTimeout(() => {
      t.classList.add("leaving");
      setTimeout(() => t.remove(), 300);
    }, ms);
    return t;
  }

  /** The notification to follow at this point of the window, if any. */
  private at(x: number, y: number): Element | undefined {
    for (const t of this.links.keys()) if (!t.isConnected) this.links.delete(t);
    return [...this.links.keys()].find((t) => {
      const box = t.getBoundingClientRect();
      return x >= box.left && x < box.right && y >= box.top && y < box.bottom;
    });
  }

  /** Whether the click was on a notification, which then went where it leads. */
  follow(x: number, y: number): boolean {
    const t = this.at(x, y);
    const go = t && this.links.get(t);
    if (!go) return false;
    t.remove();
    go();
    return true;
  }

  /** Marks the one under the pointer. */
  point(x: number, y: number): boolean {
    const over = this.at(x, y);
    for (const t of this.links.keys()) t.classList.toggle("over", t === over);
    return !!over;
  }
}
