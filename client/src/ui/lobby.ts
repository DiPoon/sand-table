// Lobby overlay: who is here, on what map, which nations opponents will lead, how long the match lasts, and the
// start button for the host. One who comes to a match of others that is over finds it too: there
// the host opens the next one.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { teaches } from "../guide";
import { fetchMenu, type Menu } from "../menu";
import { factionColor } from "../render";
import type { StaticInfo, Store } from "../store";
import { S } from "../strings";
import { el, stateTag, swatch } from "./dom";
import { invite } from "./invite";
import { LimitChoice } from "./limit";
import { MapChoice } from "./map-choice";

export interface LobbyActions {
  start(): void;
  /** Open the next match in a room whose match is over. */
  next(): void;
  /** Watch the match that is over. */
  watch(): void;
  /** Pick the map, by its scenario. */
  map(scenario: string): void;
  /** Sit down in a nation that is free, by its key. */
  move(faction: string): void;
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

  private readonly maps: MapChoice;
  private readonly note: HTMLElement;
  /** What there is to pick from, once the server has told. */
  private menu: Menu | null = null;
  private asking = false;
  /** One for each nation of `rowsOf`, in the order of their IDs. They stay: a button in one may be under a press. */
  private rows: { li: HTMLElement; dot: HTMLElement; move: HTMLButtonElement }[] = [];
  private rowsOf: StaticInfo | null = null;
  /** Draws it as it was last told. */
  private again = () => {};

  private over = false;

  constructor(parent: HTMLElement, private readonly actions: LobbyActions) {
    this.root = el("div", "lobby", parent);
    this.root.hidden = true;
    const card = el("div", "lobby-card", this.root);
    el("h2", "", card, S.lobbyHeading);
    this.ended = el("p", "lobby-over", card);
    this.invite = invite(card); // above the nations, which may be more than a low window has room for
    this.maps = new MapChoice(card, (scenario) => {
      this.say("");
      actions.map(scenario);
    }); // above them too: it changes them
    this.note = el("p", "lobby-note", card);
    this.note.setAttribute("role", "status");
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

  /** What just happened in the lobby, or why it did not. On the card: it lies over the place where the map tells its news. "" clears it. */
  say(text: string, error = false) {
    this.note.textContent = text;
    this.note.classList.toggle("error", error);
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
    if (status?.phase === MatchPhase.RUNNING) this.say("");
    if (this.root.hidden) {
      this.start.blur();
      this.watch.blur();
      this.guide.blur();
    }
    if (this.root.hidden || !status || !st) return;
    this.again = () => this.update(store, mine, later, guided, opened);
    if (!this.menu) void this.askMenu();
    const maps = this.menu?.maps ?? [];
    this.maps.root.hidden = this.over || maps.length < 2;
    this.maps.update(maps, status.scenario, store.isHost, status.players.length);
    if (this.rowsOf !== st) this.build(st);
    for (const f of st.factions) {
      const { li, dot, move } = this.rows[f.id - 1];
      const at = status.players.findIndex((p) => p.factionId === f.id);
      const p = status.players[at];
      const led = !p && status.fillWithOpponents;
      li.hidden = !p && this.over;
      li.className = p ? "" : led ? "opponent" : "free";
      li.style.order = String(p ? at : status.players.length + f.id); // those who are here first
      for (const e of [...li.children]) if (e !== dot && e !== move) e.remove();
      const said = document.createDocumentFragment();
      el("span", "name", said, p ? p.name : f.name || f.key);
      if (p) {
        el("span", "faction", said, f.name || f.key);
        if (p.factionId === status.hostFaction) el("span", "tag", said, S.host);
        if (p.factionId === store.factionId) el("span", "tag self", said, S.you);
        if (status.players.length > 1) stateTag(p, said);
      } else el("span", "tag", said, led ? S.opponent : S.free);
      move.before(said);
      if (p) move.blur(); // it hides, and would take the next press of a key
      move.hidden = !!p;
    }
    // The host picks again in the lobby of the next match.
    this.filling.hidden = this.over;
    this.guiding.hidden = this.over || !teaches(st);
    this.guide.checked = guided;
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

  private build(st: StaticInfo) {
    this.rowsOf = st;
    this.list.replaceChildren();
    this.rows = st.factions.map((f) => {
      const li = el("li", "", this.list);
      const dot = swatch(factionColor(f.id), li);
      const move = el("button", "move", li, S.move);
      move.type = "button";
      move.title = S.moveHint(f.name || f.key);
      move.setAttribute("aria-label", move.title);
      move.addEventListener("click", () => {
        this.say("");
        this.actions.move(f.key);
      });
      return { li, dot, move };
    });
  }

  /** Asked again with the next update if it fails: all but the choice of the map is there without it. */
  private async askMenu() {
    if (this.asking) return;
    this.asking = true;
    try {
      this.menu = await fetchMenu();
      this.again();
    } catch (err) {
      console.warn(err);
    } finally {
      this.asking = false;
    }
  }
}
