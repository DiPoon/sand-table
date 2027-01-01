// Short notifications at the bottom of the map. New ones go on top, away from those that are up
// already, and while the pointer is on one nothing that is up moves: what goes leaves its place
// empty until the pointer is elsewhere. While the player aims an order they are only there to be read.

import { S } from "../strings";
import { el } from "./dom";

/** `great`: what decides the match, and is not to be lost among the rest. */
export type ToastKind = "info" | "error" | "great";

/** A notification that has just come up under the pointer is not what the player meant to click. */
const SETTLE_MS = 500;
/** How many are up at once. */
const MOST = 3;
/** One whose time is over stays for a hand that has moved on it within this time. */
const HELD_MS = 3000;
/** The place of one that went from under the pointer stays empty for so long: a click meant for it must not hit the next. */
const EMPTY_MS = 1500;
const FADE_MS = 300;
/** A click this soon after one with a tool in hand, and this near to it in pixels, is the second of a double click. */
const TWICE = { ms: 500, px: 6 };

export class Toasts {
  private readonly root: HTMLElement;
  private readonly links = new Map<Element, () => void>();
  private missed = new WeakMap<Element, () => boolean>();
  /** Says how many went by since the stack was last empty. It has a place of its own below them, so that it moves none. */
  private readonly more: HTMLElement;
  private folded = 0;
  /** Where the pointer is, in window coordinates, and when it last moved. */
  private pointer = { x: -1, y: -1, at: 0 };
  /** The place of the one that went from under the pointer, until when it stays empty, and whether a click took it away. */
  private left: { place: DOMRect; until: number; clicked: boolean } | null = null;
  /** Where the last click with a tool in hand was, and when. */
  private aimed = { x: -1, y: -1, at: -Infinity };
  private tidying: ReturnType<typeof setTimeout> | null = null;

  /** While `aiming` a click is an order for what lies below: none of them takes it, or holds the others in place. */
  constructor(parent: HTMLElement, private readonly aiming: () => boolean, private readonly list: () => void) {
    this.root = el("div", "toasts", parent);
    this.root.setAttribute("role", "status");
    this.root.setAttribute("aria-live", "polite");
    this.more = el("div", "folded", this.root);
    this.more.hidden = true;
  }

  /**
   * With `go`, a click on it goes there. It takes no pointer events itself:
   * the map below has every drag and stroke, and asks `follow` about clicks.
   * `missed` is called when others push it out before its time is over, and says whether that counts.
   */
  show(text: string, kind: ToastKind = "info", ms = 4000, go?: () => void, missed?: () => boolean): HTMLElement {
    const t = el("div", `toast ${kind}`, this.root, text);
    if (go) {
      setTimeout(() => {
        if (!up(t)) return;
        this.links.set(t, go);
        t.classList.add("link");
      }, SETTLE_MS);
    }
    // One under the pointer is about to be clicked, perhaps: the next older one goes, or one too many stays.
    // The great ones go last.
    const shown = this.stack().filter(up);
    const great = (o: Element) => Number(o.classList.contains("great"));
    const held = this.under();
    const first = shown.slice(0, -1).sort((a, b) => great(a) - great(b));
    for (const old of first.slice(0, Math.max(0, shown.length - MOST)).filter((o) => o !== held)) {
      if (this.missed.get(old)?.()) this.fold();
      this.drop(old);
    }
    if (missed) this.missed.set(t, missed);
    setTimeout(() => this.expire(t), ms);
    return t;
  }

  /**
   * Says something else in one that is up. False if there is none. While the pointer is on the stack it stays as it is:
   * a longer text would move the others.
   */
  rewrite(t: HTMLElement | undefined, text: string): boolean {
    if (!t || !this.shows(t)) return false;
    if (!this.under() && t.textContent !== text) t.textContent = text;
    return true;
  }

  /** Whether it is up, and stays for now. */
  shows(t: HTMLElement | undefined): boolean {
    return !!t && up(t) && !t.classList.contains("leaving");
  }

  /** All but the one that says how many more there were. The oldest is first. */
  private stack(): Element[] {
    return [...this.root.children].filter((t) => t !== this.more);
  }

  private fold() {
    this.folded++;
    this.more.textContent = S.notice.folded(this.folded);
    if (!this.more.hidden) return;
    this.more.hidden = false;
    setTimeout(() => !this.more.hidden && this.links.set(this.more, () => this.list()), SETTLE_MS);
  }

  /** Another match: what was told of the last one is no news here. */
  startOver() {
    for (const t of this.stack().filter(up)) this.drop(t);
    this.missed = new WeakMap();
    this.unfold();
  }

  /** They can be read in the list, or it stood alone. */
  unfold() {
    this.folded = 0;
    this.more.hidden = true;
    this.more.classList.remove("over");
    this.links.delete(this.more);
  }

  /** With the last of the stack it goes too, unless the pointer is on it. */
  private alone() {
    if (this.more.hidden || this.stack().some(up)) return;
    if (this.at(this.pointer.x, this.pointer.y) === this.more) setTimeout(() => this.alone(), FADE_MS);
    else this.unfold();
  }

  /** Takes one down before its time. */
  dismiss(t: HTMLElement | undefined) {
    if (t && up(t)) this.drop(t);
  }

  private expire(t: HTMLElement) {
    if (!up(t)) return;
    if (this.under() === t && performance.now() - this.pointer.at < HELD_MS) {
      setTimeout(() => this.expire(t), HELD_MS / 3);
      return;
    }
    t.classList.add("leaving");
    setTimeout(() => up(t) && this.drop(t), FADE_MS);
  }

  /** Takes it away, and closes the gap unless that would move another from or to under the pointer. */
  private drop(t: Element, clicked = false) {
    if (this.under() === t || clicked) this.left = { place: t.getBoundingClientRect(), until: performance.now() + EMPTY_MS, clicked };
    this.links.delete(t);
    t.className = "toast gone";
    this.tidy();
    this.alone();
  }

  /** Closes the gaps, or comes back later while the pointer holds everything in place. */
  private tidy() {
    if (this.tidying) clearTimeout(this.tidying);
    this.tidying = null;
    // At the top there is nothing to move.
    while (this.root.lastElementChild && !up(this.root.lastElementChild)) this.root.lastElementChild.remove();
    const gaps = this.stack().filter((t) => !up(t));
    if (!gaps.length) return;
    const left = (this.left?.until ?? 0) - performance.now();
    if (this.under() || left > 0) this.tidying = setTimeout(() => this.tidy(), Math.max(left, FADE_MS));
    else for (const t of gaps) t.remove();
  }

  /** The notification under the pointer, with the gap above it. */
  private under(): Element | undefined {
    const { x, y } = this.pointer;
    return this.stack().filter(up).find((t) => within(t, x, y, 6));
  }

  /** The notification to follow at this point of the window, if any. */
  private at(x: number, y: number): Element | undefined {
    return [...this.links.keys()].find((t) => within(t, x, y));
  }

  /**
   * Whether the click was on a notification, which then went where it leads. One on the place of a
   * notification that was just clicked does nothing: the second of a double click is not meant for the
   * map. Where one went by itself the map has the click. Nor is the second of a double click with a
   * tool, which the first may have put down, meant for the notification.
   */
  follow(x: number, y: number): boolean {
    const now = performance.now();
    if (this.aiming()) {
      this.aimed = { x, y, at: now };
      return false;
    }
    if (this.left?.clicked && now < this.left.until && inside(this.left.place, x, y)) return true;
    const t = this.at(x, y);
    const go = t && this.links.get(t);
    if (!go) return false;
    if (now - this.aimed.at < TWICE.ms && Math.hypot(x - this.aimed.x, y - this.aimed.y) < TWICE.px) return true;
    if (t !== this.more) this.drop(t, true);
    else this.left = { place: t.getBoundingClientRect(), until: now + EMPTY_MS, clicked: true };
    go();
    return true;
  }

  /** Marks the one under the pointer. Asked again when the player takes up a tool or puts it down. */
  point(x: number, y: number): boolean {
    const aiming = this.aiming();
    this.root.classList.toggle("aiming", aiming);
    if (aiming) [x, y] = [-1, -1];
    this.pointer = { x, y, at: performance.now() };
    if (this.left && !inside(this.left.place, x, y)) this.left = null;
    // It has left the stack, and the empty places in it.
    if (this.tidying && !this.stack().some((t) => within(t, x, y, 6))) this.tidy();
    const over = this.at(x, y);
    for (const t of this.links.keys()) t.classList.toggle("over", t === over);
    return !!over;
  }
}

/** Still to be read, rather than an empty place. */
const up = (t: Element) => t.isConnected && !t.classList.contains("gone");

const within = (t: Element, x: number, y: number, above = 0) => inside(t.getBoundingClientRect(), x, y, above);

function inside(box: DOMRect, x: number, y: number, above = 0): boolean {
  return x >= box.left && x < box.right && y >= box.top - above && y < box.bottom;
}
