// Lobby overlay: who is here, on what map, which nations opponents will lead, how long the match lasts, and the
// start button for the host. One who comes to a match of others that is over finds it too: there
// the host opens the next one.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { teaches } from "../guide";
import { fetchMenu, type Menu } from "../menu";
import { factionColor } from "../render";
import type { StaticInfo, Store } from "../store";
import { S } from "../strings";
import type { Army } from "../store";
import { byNation, hostOf } from "../people";
import { el, stateTag, swatch } from "./dom";
import { invite } from "./invite";
import { lasts, LimitChoice } from "./limit";
import { MapChoice } from "./map-choice";
import { HolderList, type PartyActions, PartyRows } from "./party";

export interface LobbyActions extends PartyActions {
  start(): void;
  /** Open the next match in a room whose match is over. */
  next(): void;
  /** Watch the match that is over. */
  watch(): void;
  /** Pick the map, by its scenario. Returns whether it was sent. */
  map(scenario: string): boolean;
  /** Sit down in a nation that is free, by its key. */
  move(faction: string): void;
  /** Pick how long the match is to last, in ticks, 0 for no limit. */
  limit(ticks: number): void;
  /** Pick whether opponents take the nations that nobody holds at the start. */
  fill(fill: boolean): void;
  /** Pick whether this player is led through the match. It is no matter of the others. */
  guide(on: boolean): void;
}

const LATE_MS = 3000;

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
  /** The map was changed while this page was in the lobby. */
  private moved = false;
  /** And what several had dealt out among them went with the old one. */
  private undealt = false;
  /** Why the last press did nothing, and what it was about: once that is another, it is no longer true. */
  private refusal = "";
  private about = "";
  /** The map picked here that has yet to come. What is pressed meanwhile would be about a lobby that is gone, and come to nothing. */
  private coming = "";
  private late: ReturnType<typeof setTimeout> | undefined;
  /** What there is to pick from, once the server has told. */
  private menu: Menu | null = null;
  private asking = false;
  /** The map that is there. */
  private scenario = "";
  /** One for each nation of `rowsOf`, in the order of their IDs. They stay: a button in one may be under a press. */
  private rows: { people: { li: HTMLElement; dot: HTMLElement }[]; move: HTMLButtonElement }[] = [];
  private rowsOf: StaticInfo | null = null;
  /** Draws it as it was last told. */
  private again = () => {};

  private over = false;
  /** Who asks to lead the nation too. */
  private readonly asks: PartyRows;
  /** Who of them is to lead what. The lists stay, as one may be open. */
  private readonly share: HTMLElement;
  private readonly shares = new Map<number, { row: HTMLElement; name: HTMLElement; list: HolderList }>();

  constructor(parent: HTMLElement, private readonly actions: LobbyActions) {
    this.root = el("div", "lobby", parent);
    this.root.hidden = true;
    const card = el("div", "lobby-card", this.root);
    el("h2", "", card, S.lobbyHeading);
    this.ended = el("p", "lobby-over", card);
    this.asks = new PartyRows(card, actions);
    this.invite = invite(card); // above the nations, which may be more than a low window has room for
    this.maps = new MapChoice(card, (scenario) => {
      this.refusal = "";
      if (actions.map(scenario)) this.await(scenario);
    }); // above them too: it changes them
    this.note = el("p", "lobby-note", card);
    this.note.setAttribute("role", "status");
    this.list = el("ul", "lobby-players", card);
    this.share = el("div", "lobby-share", card);
    el("h3", "", this.share, S.charge.share);
    el("p", "", this.share, S.charge.shareHint);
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

  // What just happened in the lobby, or why it did not, is read on the card: it lies over the place where the map tells its news.

  /** The map was changed. */
  tellMap() {
    this.moved = true;
  }

  /** A snapshot came. `same`: of the match that was there before, so that what was asked for on the last connection may be lost. */
  arrived(scenario: string, same: boolean, shared: boolean) {
    if (!same) this.undealt = shared;
    if (same || scenario === this.coming) this.coming = "";
  }

  /** Nothing but another map can be picked until this one is there, or for so long. */
  private await(scenario: string) {
    if (!this.coming && scenario === this.scenario) return; // it is there
    this.coming = scenario;
    clearTimeout(this.late);
    this.late = setTimeout(() => {
      this.coming = "";
      this.again();
    }, LATE_MS);
    this.again();
  }

  /** The server did not do what was asked for. */
  refuse(text: string) {
    this.refusal = text;
    this.coming = "";
    this.again();
  }

  /** Written anew with every state of the room: what stays to be read is never of one that is over. */
  private tell(store: Store) {
    const { status, static: st, timeLimit, factionId } = store;
    const about = [status!.phase, status!.scenario, status!.hostFaction, ...status!.players.map((p) => p.factionId)].join();
    if (about !== this.about) this.refusal = "";
    this.about = about;
    const nation = st!.faction(factionId);
    const map = S.maps[status!.scenario] ?? status!.scenario;
    const news = this.moved ? S.map.changed(map, nation?.name || nation?.key || "", timeLimit ? lasts(timeLimit) : "", this.undealt && !!store.charge) : "";
    const text = this.refusal || news;
    if (this.note.textContent !== text) this.note.textContent = text;
    this.note.classList.toggle("error", !!this.refusal);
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
    if (status && status.phase !== MatchPhase.LOBBY) this.moved = false;
    if (this.root.hidden) {
      this.start.blur();
      this.watch.blur();
      this.guide.blur();
    }
    if (this.root.hidden || !status || !st) return;
    this.again = () => this.update(store, mine, later, guided, opened);
    if (!this.menu) void this.askMenu();
    const maps = this.menu?.maps ?? [];
    const nations = byNation(status.players);
    this.maps.root.hidden = this.over || maps.length < 2;
    // Those who lead a nation together need one.
    this.maps.update(maps, status.scenario, store.isHost, nations.size, status.players.length > nations.size);
    this.tell(store);
    this.scenario = status.scenario;
    const busy = !!this.coming || !store.joined;
    if (this.rowsOf !== st) this.build(st);
    const order = [...nations.keys()];
    // What one leaves behind goes to who commands then. After one who commands now it is who came first of the others: that is not known here.
    const { charge } = store;
    const rest = charge?.others.filter((p) => p.present);
    const next = charge?.actingCommander === charge?.me ? (rest?.length === 1 ? rest[0].seat : undefined) : charge?.actingCommander;
    const leaves = next === undefined ? undefined : charge?.partner(next)?.name;
    for (const f of st.factions) {
      const { people, move } = this.rows[f.id - 1];
      const here = nations.get(f.id) ?? [];
      // A row for each of them. The first is there without anybody, too.
      while (people.length < here.length) {
        const li = el("li");
        people[people.length - 1].li.after(li);
        people.push({ li, dot: swatch(factionColor(f.id), li) });
      }
      for (const { li } of people.splice(Math.max(here.length, 1))) li.remove();
      people.forEach(({ li, dot }, i) => {
        const p = here.at(i);
        const led = !p && status.fillWithOpponents;
        li.hidden = !p && this.over;
        li.className = p ? "" : led ? "opponent" : "free";
        li.style.order = String(p ? order.indexOf(f.id) : status.players.length + f.id); // those who are here first
        for (const e of [...li.children]) if (e !== dot && e !== move) e.remove();
        const said = document.createDocumentFragment();
        el("span", "name", said, p ? p.name : f.name || f.key);
        if (p) {
          el("span", "faction", said, f.name || f.key);
          if (p === hostOf(status)) el("span", "tag", said, S.host);
          if (store.isMe(p)) el("span", "tag self", said, S.you);
          if (status.players.length > 1) stateTag(p, said, here.length > 1);
        } else el("span", "tag", said, led ? S.opponent : S.free);
        dot.after(said);
      });
      if (here.length) move.blur(); // it hides, and would take the next press of a key
      move.hidden = !!here.length;
      move.disabled = busy;
      const hint = S.moveHint(f.name || f.key) + (leaves ? ` ${S.charge.moveHint(leaves)}` : "");
      if (move.title !== hint) {
        move.title = hint;
        move.setAttribute("aria-label", hint);
      }
    }
    this.asks.update(store);
    this.showShares(store);
    this.asks.root.inert = this.share.inert = busy;
    // The host picks again in the lobby of the next match.
    this.filling.hidden = this.over;
    this.guiding.hidden = this.over || !teaches(st);
    this.guide.checked = guided;
    this.fills.hidden = this.over || !status.fillWithOpponents || nations.size >= st.factions.length;
    const host = store.isHost;
    this.fill.checked = status.fillWithOpponents;
    this.fill.disabled = !host || busy;
    this.invite.hidden = this.over || !host; // a friend can also lead a nation together with somebody
    this.limit.root.hidden = this.over;
    this.limit.root.disabled = busy; // all in it
    if (!this.over) this.limit.update(store.timeLimit, [st.timeLimit], host); // everybody sees how long it will be
    this.watch.hidden = !this.over;
    this.start.hidden = !host;
    this.start.disabled = busy;
    this.buttons.hidden = !this.over && !host;
    this.start.textContent = this.over ? S.openNext : S.start;
    this.hint.textContent = this.over ? (host ? S.lobbyOverHost : S.lobbyOverWaiting) : host ? S.lobbyHostHint : S.lobbyWaiting;
  }

  /** The corps, and production with supply, each with who is to lead it. */
  private showShares(store: Store) {
    const { charge } = store;
    this.share.hidden = this.over || !charge;
    if (!charge || this.over) return;
    const corps = [...store.corps()].sort((a, b) => store.corpsNumber(a.id) - store.corpsNumber(b.id));
    for (const [id, { row }] of this.shares) {
      if (id === 0 || corps.some((a) => a.id === id)) continue;
      row.remove();
      this.shares.delete(id);
    }
    const show = (of: Army | null) => {
      const id = of?.id ?? 0; // 0 for production
      let share = this.shares.get(id);
      if (!share) {
        const row = el("div", "share-row");
        this.shares.set(id, (share = { row, name: el("span", "", row), list: new HolderList(row) }));
        this.share.insertBefore(row, id ? (this.shares.get(0)?.row ?? null) : null);
      }
      const name = of?.name ?? S.charge.production;
      if (share.name.textContent !== name) share.name.textContent = name;
      share.list.update(store, [of ? store.holderOf(of) : store.worksHolder()], (seat) =>
        this.actions.handOver({ corps: of ? [of] : [], divisions: [], works: !of }, seat));
    };
    for (const a of corps) show(a);
    show(null);
  }

  private build(st: StaticInfo) {
    this.rowsOf = st;
    this.list.replaceChildren();
    this.rows = st.factions.map((f) => {
      const li = el("li", "", this.list);
      const dot = swatch(factionColor(f.id), li);
      const move = el("button", "move", li, S.move);
      move.type = "button";
      move.addEventListener("click", () => {
        this.refusal = "";
        this.actions.move(f.key);
      });
      return { people: [{ li, dot }], move };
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
