// Lobby overlay: who is here, which nations opponents will lead, and the start button for the host.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { factionColor } from "../render";
import type { Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

export class Lobby {
  readonly root: HTMLElement;
  private readonly list: HTMLElement;
  private readonly fill: HTMLInputElement;
  private readonly hint: HTMLElement;
  private readonly start: HTMLButtonElement;

  constructor(parent: HTMLElement, onStart: () => void, onFill: (fill: boolean) => void) {
    this.root = el("div", "lobby", parent);
    this.root.hidden = true;
    const card = el("div", "lobby-card", this.root);
    el("h2", "", card, S.lobbyHeading);
    this.list = el("ul", "lobby-players", card);
    // Made once: a click on it may span an update.
    const label = el("label", "lobby-fill", card);
    label.title = S.fillWithOpponentsHint;
    this.fill = el("input", "", label);
    this.fill.type = "checkbox";
    el("span", "", label, S.fillWithOpponents);
    this.fill.addEventListener("change", () => onFill(this.fill.checked));
    this.hint = el("p", "lobby-hint", card);
    this.start = el("button", "primary", card, S.start);
    this.start.type = "button";
    this.start.addEventListener("click", onStart);
  }

  update(store: Store) {
    const status = store.status;
    const st = store.static;
    this.root.hidden = !status || !st || status.phase !== MatchPhase.LOBBY;
    // A browser leaves the focus on a button it hides until it draws the next
    // frame. A Space pressed before that, to pause, would go to the button.
    if (this.root.hidden) this.start.blur();
    if (this.root.hidden || !status || !st) return;
    this.list.replaceChildren();
    for (const p of status.players) {
      const li = el("li", "", this.list);
      swatch(factionColor(p.factionId), li);
      el("span", "name", li, p.name);
      const f = st.faction(p.factionId);
      el("span", "faction", li, f ? f.name || f.key : "");
      if (p.factionId === status.hostFaction) el("span", "tag", li, S.host);
      if (p.factionId === store.factionId) el("span", "tag self", li, S.you);
    }
    if (status.fillWithOpponents) {
      const held = new Set(status.players.map((p) => p.factionId));
      for (const f of st.factions.filter((f) => !held.has(f.id))) {
        const li = el("li", "opponent", this.list);
        swatch(factionColor(f.id), li);
        el("span", "name", li, f.name || f.key);
        el("span", "tag", li, S.opponent);
      }
    }
    const host = store.isHost;
    this.fill.checked = status.fillWithOpponents;
    this.fill.disabled = !host;
    this.start.hidden = !host;
    this.hint.textContent = host ? S.lobbyHostHint : S.lobbyWaiting;
  }
}
