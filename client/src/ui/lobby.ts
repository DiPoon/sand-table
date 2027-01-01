// Lobby overlay: who is here, which nations opponents will lead, how long the match lasts, and the
// start button for the host. One who comes to a match of others that is over finds it too: there
// the host opens the next one.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { teaches } from "../guide";
import { factionColor } from "../render";
import type { Store } from "../store";
import { S } from "../strings";
import { el, stateTag, swatch } from "./dom";
import { invite } from "./invite";
import { LimitChoice } from "./limit";

export interface LobbyActions {
  start(): void;
  /** Open the next match in a room whose match is over. */
  next(): void;
  /** Watch the match that is over. */
  watch(): void;
  /** Pick how long the match is to last, in ticks, 0 for no limit. */
  limit(ticks: number): void;
  /** Pick whether opponents take the nations that nobody holds at the start. */
  fill(fill: boolean): void;
  /** Pick whether this player is led through the match. It is no matter of the others. */
  guide(on: boolean): void;
}

export class Lobby {
  readonly root: HTMLElement;
  private readonly list: HTMLElement;
  private readonly filling: HTMLElement;
  private readonly fill: HTMLInputElement;
  private readonly guiding: HTMLElement;
  private readonly guide: HTMLInputElement;
  private readonly ended: HTMLElement;
  private readonly limit: LimitChoice;
  private readonly invite: HTMLElement;
  private readonly hint: HTMLElement;
  private readonly fills: HTMLElement;
  private readonly buttons: HTMLElement;
  private readonly watch: HTMLButtonElement;
  private readonly start: HTMLButtonElement;

  private over = false;

  constructor(parent: HTMLElement, actions: LobbyActions) {
    this.root = el("div", "lobby", parent);
    this.root.hidden = true;
    const card = el("div", "lobby-card", this.root);
    el("h2", "", card, S.lobbyHeading);
    this.ended = el("p", "lobby-over", card);
    this.invite = invite(card); // above the nations, which may be more than a low window has room for
    this.list = el("ul", "lobby-players", card);
    // Made once: a click on it may span an update.
    const label = (this.filling = el("label", "lobby-fill", card));
    label.title = S.fillWithOpponentsHint;
    this.fill = el("input", "", label);
    this.fill.type = "checkbox";
    el("span", "", label, S.fillWithOpponents);
    this.fill.addEventListener("change", () => actions.fill(this.fill.checked));
    this.fills = el("p", "lobby-fills", card, S.lobbyFills); // by the box it goes with, and above what a low window cuts off
    this.limit = new LimitChoice(card, (ticks) => actions.limit(ticks));
    const guide = (this.guiding = el("label", "lobby-guide", card));
    guide.title = S.guide.offerHint;
    this.guide = el("input", "", guide);
    this.guide.type = "checkbox";
    el("span", "", guide, S.guide.title);
    this.guide.addEventListener("change", () => actions.guide(this.guide.checked));
    this.hint = el("p", "lobby-hint", card);
    const row = this.buttons = el("div", "lobby-buttons", card);
    this.watch = el("button", "watch", row, S.replay.open);
    this.watch.type = "button";
    this.watch.title = S.replay.openHint;
    this.watch.addEventListener("click", () => actions.watch());
    this.start = el("button", "primary", row, S.start);
    this.start.type = "button";
    this.start.addEventListener("click", () => (this.over ? actions.next : actions.start)());
  }

  /** `mine`: the player took part in the match. `later`: something else is to be read first. `guided`: this player is led through it. `opened`: how the last match came to an end, if that is to be told. */
  update(store: Store, mine: boolean, later: boolean, guided: boolean, opened: string) {
    const status = store.status;
    const st = store.static;
    this.over = status?.phase === MatchPhase.ENDED && !mine;
    this.root.hidden = later || !status || !st || !(status.phase === MatchPhase.LOBBY || this.over);
    this.ended.textContent = this.over ? S.lobbyOver : opened;
    this.ended.hidden = !this.ended.textContent;
    // A browser leaves the focus on a button it hides until it draws the next
    // frame. A Space pressed before that, to pause, would go to the button.
    if (this.root.hidden) {
      this.start.blur();
      this.watch.blur();
      this.guide.blur();
    }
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
      if (status.players.length > 1) stateTag(p, li);
    }
    // The host picks again in the lobby of the next match.
    this.filling.hidden = this.over;
    this.guiding.hidden = this.over || !teaches(st);
    this.guide.checked = guided;
    if (status.fillWithOpponents && !this.over) {
      const held = new Set(status.players.map((p) => p.factionId));
      for (const f of st.factions.filter((f) => !held.has(f.id))) {
        const li = el("li", "opponent", this.list);
        swatch(factionColor(f.id), li);
        el("span", "name", li, f.name || f.key);
        el("span", "tag", li, S.opponent);
      }
    }
    this.fills.hidden = this.over || !status.fillWithOpponents || status.players.length >= st.factions.length;
    const host = store.isHost;
    this.fill.checked = status.fillWithOpponents;
    this.fill.disabled = !host;
    this.invite.hidden = this.over || !host || status.players.length >= st.factions.length;
    this.limit.root.hidden = this.over;
    if (!this.over) this.limit.update(store.timeLimit, [st.timeLimit], host); // everybody sees how long it will be
    this.watch.hidden = !this.over;
    this.start.hidden = !host;
    this.buttons.hidden = !this.over && !host;
    this.start.textContent = this.over ? S.openNext : S.start;
    this.hint.textContent = this.over ? (host ? S.lobbyOverHost : S.lobbyOverWaiting) : host ? S.lobbyHostHint : S.lobbyWaiting;
  }
}
