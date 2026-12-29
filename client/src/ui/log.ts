// The notices that went by: a button beside the map modes, and the list it opens. The newest is at
// the end, so that what comes while the player reads, or is about to click, moves nothing.

import { S } from "../strings";
import { el } from "./dom";
import type { ToastKind } from "./toast";

/** How many are kept. */
const KEPT = 60;

export class NoticeLog {
  readonly root: HTMLElement;
  private readonly button: HTMLButtonElement;
  private readonly badge: HTMLElement;
  private readonly list: HTMLElement;
  private readonly empty: HTMLElement;
  /** How many went by before they could be read. */
  private unread = 0;
  /** The first great one among them. */
  private great: HTMLElement | null = null;

  /** The button goes into `bar`, the list over `map`. `opened` makes room for it. */
  constructor(bar: HTMLElement, map: HTMLElement, private readonly opened: () => void) {
    this.button = el("button", "log-button", bar, S.log.title);
    this.button.type = "button";
    this.button.title = S.log.hint;
    this.button.setAttribute("aria-expanded", "false");
    this.badge = el("span", "badge", this.button);
    this.badge.hidden = true;
    this.button.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
    this.button.addEventListener("click", () => this.open(!!this.root.hidden));
    this.root = el("section", "notice-log", map);
    this.root.setAttribute("aria-label", S.log.title);
    this.root.hidden = true;
    this.empty = el("p", "muted", this.root, S.log.none);
    this.list = el("ol", "", this.root);
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
  }

  /** `when` is the time of the match, in words. With `go`, a click leads there as it did on the notice. Returns the line. */
  add(text: string, kind: ToastKind, when: string, go?: () => void): HTMLElement {
    const end = this.list.scrollTop + this.list.clientHeight >= this.list.scrollHeight - 4;
    const li = el("li", kind, this.list);
    el("time", "", li, when);
    if (go) {
      const b = el("button", "link", li, text);
      b.type = "button";
      b.onclick = go;
    } else el("span", "", li, text);
    while (this.list.children.length > KEPT) this.oldest().remove();
    this.empty.hidden = true;
    // Reading further up, or with the pointer on a line, it stays where it is.
    if (end && !this.list.matches(":hover")) this.list.scrollTop = this.list.scrollHeight;
    return li;
  }

  /** The one to go: the small ones do not push out the great ones, unless these fill half the list. */
  private oldest(): Element {
    const great = this.list.querySelectorAll(":scope > .great");
    return (great.length > KEPT / 2 ? great[0] : this.list.querySelector(":scope > :not(.great)")) ?? this.list.firstElementChild!;
  }

  /** Says something else in a line. With `when` it is the newest again, unless the player may be about to click in the list. False if it is gone. */
  rewrite(li: HTMLElement, text: string, when?: string): boolean {
    if (li.parentElement !== this.list) return false;
    const [time, line] = [...li.children] as HTMLElement[];
    if (line.textContent !== text) line.textContent = text;
    if (when === undefined || this.list.matches(":hover")) return true;
    time.textContent = when;
    if (li === this.list.lastElementChild) return true;
    const end = this.list.scrollTop + this.list.clientHeight >= this.list.scrollHeight - 4;
    this.list.append(li);
    if (end) this.list.scrollTop = this.list.scrollHeight;
    return true;
  }

  /** One of them was pushed out by others. False while the list is open: there it can be read. */
  missed(line?: HTMLElement): boolean {
    if (!this.root.hidden) return false;
    this.unread++;
    if (line?.classList.contains("great")) this.great ??= line;
    this.mark();
    return true;
  }

  open(open: boolean) {
    this.root.hidden = !open;
    this.button.setAttribute("aria-expanded", String(open));
    this.button.classList.toggle("active", open);
    if (!open) return;
    this.opened();
    this.list.scrollTop = this.list.scrollHeight;
    // From the first great one that was missed, however much came after it.
    if (this.great?.isConnected) this.list.scrollTop = Math.min(this.list.scrollTop, this.great.offsetTop - this.list.offsetTop);
    this.forget();
  }

  private forget() {
    this.unread = 0;
    this.great = null;
    this.mark();
  }

  private mark() {
    this.badge.hidden = !this.unread;
    this.badge.textContent = String(this.unread);
    this.badge.classList.toggle("great", !!this.great);
    this.button.title = this.unread ? S.log.missed(this.unread) : S.log.hint;
  }

  /** Another match: what happened in the last one leads nowhere. */
  clear() {
    this.list.replaceChildren();
    this.empty.hidden = false;
    this.forget();
  }
}
