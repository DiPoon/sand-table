// Asks once more before something that cannot be taken back.

import { el } from "./dom";

export interface Question {
  title: string;
  /** Read again with every view: the match goes on while it asks. Null when there is nothing left to ask. */
  text: () => string | null;
  yes: string;
  no: string;
  then: () => void;
  /** Another way to say yes, to less than `yes` does. */
  less?: { label: string; then: () => void };
}

export class Confirm {
  private readonly root: HTMLDialogElement;
  private readonly title: HTMLElement;
  private readonly text: HTMLElement;
  private readonly yes: HTMLButtonElement;
  private readonly less: HTMLButtonElement;
  private readonly no: HTMLButtonElement;
  private question: Question | null = null;

  constructor(parent: HTMLElement) {
    this.root = el("dialog", "confirm", parent);
    this.root.setAttribute("role", "alertdialog");
    this.title = el("h2", "", this.root);
    this.text = el("p", "", this.root);
    this.title.id = "confirm-title";
    this.text.id = "confirm-text";
    this.root.setAttribute("aria-labelledby", this.title.id);
    this.root.setAttribute("aria-describedby", this.text.id);
    const row = el("div", "confirm-buttons", this.root);
    this.no = el("button", "", row);
    this.less = el("button", "", row);
    this.yes = el("button", "danger", row);
    this.no.type = this.less.type = this.yes.type = "button";
    this.no.onclick = () => this.close();
    // The browser can close it too: the way back of a phone.
    this.root.addEventListener("close", () => this.root.open || this.close());
    const answer = (then?: () => void) => {
      this.close();
      then?.();
    };
    this.yes.onclick = () => answer(this.question?.then);
    this.less.onclick = () => answer(this.question?.less?.then);
  }

  /** The keys of the map rest while it asks, wherever the focus is, and Escape is a no. */
  private readonly key = (e: KeyboardEvent) => {
    e.stopPropagation();
    if (e.key !== "Escape") return;
    e.preventDefault();
    this.close();
  };

  ask(question: Question) {
    this.question = question;
    this.title.textContent = question.title;
    this.yes.textContent = question.yes;
    this.no.textContent = question.no;
    this.less.hidden = !question.less;
    this.less.textContent = question.less?.label ?? "";
    this.update();
    if (!this.question) return;
    this.root.showModal(); // the focus goes to the first button, the no
    window.addEventListener("keydown", this.key, true);
  }

  update() {
    if (!this.question) return;
    const text = this.question.text();
    if (text === null) this.close();
    else if (this.text.textContent !== text) this.text.textContent = text;
  }

  close() {
    this.question = null;
    window.removeEventListener("keydown", this.key, true);
    if (!this.root.open) return;
    this.root.close();
    (document.activeElement as HTMLElement | null)?.blur(); // the keys belong to the map again
  }
}
