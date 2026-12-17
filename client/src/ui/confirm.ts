// Asks once more before something that cannot be taken back.

import { S } from "../strings";
import { el } from "./dom";

export class Confirm {
  private readonly root: HTMLElement;
  private readonly title: HTMLElement;
  private readonly text: HTMLElement;
  private readonly yes: HTMLButtonElement;
  private readonly no: HTMLButtonElement;

  constructor(parent: HTMLElement) {
    this.root = el("div", "confirm", parent);
    this.root.hidden = true;
    const card = el("div", "confirm-card", this.root);
    card.setAttribute("role", "alertdialog");
    this.title = el("h2", "", card);
    this.text = el("p", "", card);
    const row = el("div", "confirm-buttons", card);
    this.no = el("button", "", row, S.keep);
    this.yes = el("button", "danger", row);
    this.no.type = this.yes.type = "button";
    this.no.onclick = () => this.close();
    // The keys of the map rest while it asks, and Escape is a no.
    this.root.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") this.close();
    });
  }

  ask(title: string, text: string, yes: string, then: () => void) {
    this.title.textContent = title;
    this.text.textContent = text;
    this.yes.textContent = yes;
    this.yes.onclick = () => {
      this.close();
      then();
    };
    this.root.hidden = false;
    this.no.focus();
  }

  close() {
    (document.activeElement as HTMLElement | null)?.blur(); // the keys belong to the map again
    this.root.hidden = true;
  }
}
