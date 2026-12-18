// How far each nation is from surrendering, in a match where one that has lost most of its
// factories does: what it has now against what it started with, and where the line is.

import { type Standing, standings } from "../outcome";
import { factionColor } from "../palette";
import type { Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

/** The share in permille as the screen shows it: never at the line while it is still above it. */
export const percent = (share: number) => `${Math.floor(share / 10)}%`;

export class Nations {
  readonly root: HTMLElement;
  private readonly list: HTMLElement;
  private readonly line: HTMLElement;
  private shown = "";

  constructor(parent: HTMLElement, close: () => void) {
    this.root = el("section", "nations", parent);
    this.root.hidden = true;
    this.root.setAttribute("aria-label", S.nations.title);
    const head = el("div", "nations-head", this.root);
    el("h2", "", head, S.nations.title);
    const button = el("button", "nations-close", head, "×");
    button.type = "button";
    button.setAttribute("aria-label", S.nations.close);
    button.addEventListener("click", close);
    this.line = el("p", "", this.root);
    this.list = el("ul", "", this.root);
  }

  update(store: Store) {
    if (this.root.hidden) return;
    const { factionId } = store;
    const all = standings(store).sort((a, b) => Number(b.id === factionId) - Number(a.id === factionId));
    const key = JSON.stringify(all);
    if (key === this.shown) return;
    this.shown = key;
    const limit = store.static!.surrenderBelow;
    this.line.textContent = S.nations.rule(percent(limit));
    this.root.style.setProperty("--limit", percent(limit));
    this.list.replaceChildren();
    for (const s of all) this.row(s, store);
  }

  private row(s: Standing, store: Store) {
    const f = store.static!.faction(s.id)!;
    const li = el("li", s.id === store.factionId ? "self" : "", this.list);
    li.dataset.key = f.key;
    swatch(factionColor(s.id), li);
    el("span", "name", li, f.name || f.key);
    const track = el("span", "nation-track", li);
    const fill = el("span", "nation-fill", track);
    fill.style.width = `${Math.min(100, s.share / 10)}%`;
    el("span", "share", li, s.fallen ? "—" : percent(s.share));
    el("span", "left", li, s.fallen ? S.nations.fallen : S.nations.left(s.left));
    li.classList.toggle("fallen", s.fallen);
    li.classList.toggle("near", s.near);
  }
}
