// Lobby overlay: who is here, and the start button for the host. One who comes to a match of others
// that is over finds it too: there the host opens the next one.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { factionColor } from "../render";
import type { Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

export class Lobby {
  readonly root: HTMLElement;
  private readonly list: HTMLElement;
  private readonly ended: HTMLElement;
  private readonly hint: HTMLElement;
  private readonly start: HTMLButtonElement;

  private over = false;

  constructor(parent: HTMLElement, onStart: () => void, onNext: () => void) {
    this.root = el("div", "lobby", parent);
    this.root.hidden = true;
    const card = el("div", "lobby-card", this.root);
    el("h2", "", card, S.lobbyHeading);
    this.ended = el("p", "lobby-over", card, S.lobbyOver);
    this.list = el("ul", "lobby-players", card);
    this.hint = el("p", "lobby-hint", card);
    this.start = el("button", "primary", card, S.start);
    this.start.type = "button";
    this.start.addEventListener("click", () => (this.over ? onNext : onStart)());
  }

  /** `mine`: the player took part in the match. `later`: something else is to be read first. */
  update(store: Store, mine: boolean, later: boolean) {
    const status = store.status;
    const st = store.static;
    this.over = status?.phase === MatchPhase.ENDED && !mine;
    this.root.hidden = later || !status || !st || !(status.phase === MatchPhase.LOBBY || this.over);
    this.ended.hidden = !this.over;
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
    const host = store.isHost;
    this.start.hidden = !host;
    this.start.textContent = this.over ? S.openNext : S.start;
    this.hint.textContent = this.over ? (host ? S.lobbyOverHost : S.lobbyOverWaiting) : host ? S.lobbyHostHint : S.lobbyWaiting;
  }
}
