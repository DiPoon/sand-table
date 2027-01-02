// The title, and the way into a match. Who opens the address first picks what to play: the
// tutorial, or a match of their own, which starts at once with the computer in the other nations, or
// waits in the lobby for friends. Who comes to a match that somebody
// opened is told whose it is, and has only one way to go: a name, and a nation from /api/match. The
// map beside it (/api/map) shows where each nation is, and its row how large it starts.

import { abandon } from "../abandon";
import { Guide, teaches } from "../guide";
import type { JoinInfo } from "../net";
import { factionColor } from "../palette";
import { lostIn, names, ownSeat, playedHere, unnamed } from "../returning";
import { seatedHere } from "../seat";
import { S } from "../strings";
import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { Confirm } from "./confirm";
import { el, swatch } from "./dom";
import { GUIDE_TO_FRIENDS } from "./invite";
import { fetchMap, JoinMap } from "./join-map";
import { LimitChoice } from "./limit";

/** GET /api/match, see docs/protocol.md. */
export interface MatchInfo {
  id: string;
  /** Which match is played in it: another one with every new match. */
  match_key: string;
  /** The name of the scenario. */
  scenario: string;
  /** How long it is to last, in ticks, 0 for no limit. */
  time_limit: number;
  /** Whether the computer takes the nations that are free at the start. */
  fill: boolean;
  phase: "LOBBY" | "RUNNING" | "ENDED" | string;
  tick: number;
  /** The name of the host, if anybody is connected. */
  host?: string;
  /** `away`: whose seat it is that is free, as their connection is lost. The others who led it with that one are `missing`. */
  factions: { key: string; name: string; taken: boolean; player?: string; away?: string; opponent?: boolean;
    /** Who leads it together with `player`, and who did and is away. `shares`: somebody new can ask to. */
    partners?: string[]; missing?: string[]; shares?: boolean }[];
}

type Nation = MatchInfo["factions"][number];

/** Whether one with these names can ask to lead a nation that somebody leads: as somebody new, or as one whose seat is there. */
export const asksFor = (f: Nation, mine: string[]) => f.taken && !f.opponent && (!!f.shares || seatIn(f, mine));
const seatIn = (f: Nation, mine: string[]) => !!f.missing?.some((name) => mine.includes(name));
const peopleIn = (f: Nation) => [f.player ?? "?", ...(f.partners ?? [])];

/** `waiting`: there is no seat for who asks, and they wait for one. The host is told. */
export async function fetchMatch(id: string, signal?: AbortSignal, waiting = false): Promise<MatchInfo> {
  const r = await fetch(`/api/match?id=${encodeURIComponent(id)}${waiting ? "&waiting=1" : ""}`, { signal, cache: "no-store" });
  if (!r.ok) throw new Error(`GET /api/match: ${r.status}`);
  return (await r.json()) as MatchInfo;
}

/** Nobody has opened it: who comes now picks how to play. */
export const unopened = ({ phase, host, factions }: MatchInfo) => phase === "LOBBY" && !host && factions.every((f) => !f.taken);

/**
 * A match that is there though nobody is in it, and that nobody else may come back to: whoever is here can give it up for a new one.
 * `mine`: as for `noRoom`.
 */
export const forsaken = ({ phase, factions }: MatchInfo, mine: string[]) =>
  phase !== "LOBBY" && factions.every((f) => (f.taken ? f.opponent : lostIn(f).every((name) => mine.includes(name))));

/** What was picked for the match before joining, as in the lobby. `start`: it is to start as soon as the player is in, without a stop there. */
export interface Opening { timeLimit: number; fill: boolean; start: boolean }

/** What the card asks for. "": what to play. "guest": to join the match of others. */
type Way = "" | "tutorial" | "custom" | "guest";

/** What there is to say of the free nations: none is, one is again, or only those of people who are lost. */
export interface Room { kind: "" | "full" | "over" | "away"; text: string }

/** `said`: what it was before. `mine`: the names of who is asking, as far as is known. */
export function noRoom({ phase, host, factions }: MatchInfo, said: Room, mine: string[]): Room {
  if (factions.some((f) => asksFor(f, mine)) && factions.every((f) => f.taken)) return { kind: "", text: "" };
  if (factions.every((f) => f.taken)) {
    // A new match takes the nations from the computer, but not from people.
    const why = !factions.some((f) => f.opponent) ? S.noRoom.people : phase === "ENDED" ? S.noRoom.ended(host) : S.noRoom.begun(host);
    return { kind: "full", text: why };
  }
  if (factions.some((f) => !f.taken && !f.away)) return said.kind ? { kind: "over", text: S.noRoom.over } : said;
  const away = factions.flatMap((f) => (f.taken ? [] : lostIn(f)));
  const theirs = away.some((name) => mine.includes(name));
  // Only the seat of somebody who is lost: it can be taken, but it is not for this to send anybody there. Without a host there is
  // nobody to ask for a new match.
  if (said.kind === "full" && host && !theirs) return said;
  return theirs ? { kind: "", text: "" } : { kind: "away", text: S.noRoom.away(away) }; // or it is theirs
}

/** The record of a real campaign, as `?history=` names it (main.ts). */
export const RECORD = "1941-east";

const NAME_KEY = "sandtable.name";
const REFRESH_MS = 2000;

/** What tells how large a nation starts, a column each. */
const SIZES = ["land", "factories", "divisions"] as const;
type Size = (typeof SIZES)[number];

export class JoinScreen {
  readonly root: HTMLElement;
  private way: Way = "";
  /** What the game is. One who has picked how to play has read it, and the room goes to the nations. */
  private readonly about: HTMLElement;
  private readonly status: HTMLElement;
  /** What to play, and how to get back to that. */
  private readonly ways: HTMLElement;
  private readonly tutorial: HTMLButtonElement;
  private readonly tutorialHint: HTMLElement;
  private readonly otherMap: HTMLAnchorElement;
  private readonly back: HTMLButtonElement;
  /** The name, the nations and the button. */
  private readonly seats: HTMLElement;
  private readonly named: HTMLElement;
  /** What is picked in the lobby, for one who does not stop there. */
  private readonly options: HTMLElement;
  private readonly fill: HTMLInputElement;
  private readonly limit: LimitChoice;
  /** As picked here, or null: as the room has it. */
  private timeLimit: number | null = null;
  private filling: boolean | null = null;
  private readonly guide = new Guide(localStorage);
  private readonly guiding: HTMLElement;
  private readonly list: HTMLElement;
  private readonly name: HTMLInputElement;
  private readonly button: HTMLButtonElement;
  /** Opens the lobby for friends. */
  private readonly wait: HTMLButtonElement;
  private readonly waitHint: HTMLElement;
  /** Gives up the match that is there, where nobody is in it. */
  private readonly drop: HTMLButtonElement;
  private readonly confirm: Confirm;
  /** While it is being given up, what the server says of it is not shown. `round`: how often that was, for answers on their way. */
  private dropping = false;
  private round = 0;
  private readonly message: HTMLElement;
  /** Why nobody can join now, and what to do about it. */
  private readonly full: HTMLElement;
  private room: Room = { kind: "", text: "" };
  private info: MatchInfo | null = null;
  private buttons: { key: string; button: HTMLButtonElement; state: HTMLElement; /** Those who can be asked. */ people: HTMLElement; sizes: Record<Size, HTMLElement> }[] = [];
  private choice = "";
  /** The same if somebody leads it, and it was so when it was chosen: they are to be asked. Else "". */
  private asking = "";
  /** The nation that this browser played in the match that is there, or "". */
  private own = "";
  /** The nation somebody is in where a seat beside them is theirs, or "". */
  private beside = "";
  /** The nation under the pointer, on the map or in the list, by its ID. 0 = none. */
  private over = 0;
  private map: JoinMap | null = null;
  /** The factions the map is of, as `render` joins their keys, and whether one is on its way. */
  private mapOf = "";
  private loading = false;
  private readonly atlas: HTMLElement;
  private readonly caption: HTMLElement;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private abort = new AbortController();
  /** The names of who is here, as far as is known. */
  private mine: string[] = [];

  constructor(
    container: HTMLElement,
    private readonly matchId: string,
    private readonly onJoin: (j: JoinInfo, opening?: Opening) => void,
    message?: string,
    /** After leaving a match, kept when that connection is closed: asked before, the server may still count the player in. */
    left: Promise<void> | null = null,
  ) {
    this.root = el("div", "join", container);
    const page = el("div", "join-page", this.root);
    // Shown on a narrow screen only (style.css): an address sent by a friend is opened on a phone first.
    el("p", "join-narrow", page, S.openOnPc);
    this.atlas = el("div", "join-atlas", page);
    // Its place is kept from the start: the list must not move under a press when the map comes.
    this.caption = el("p", "join-caption", this.atlas, S.starts.loading);
    const card = el("form", "join-card", page);
    el("h1", "", card, S.appTitle);
    this.about = el("p", "join-about", card, S.title.about);
    const line = el("div", "join-line", card);
    this.status = el("p", "join-status", line, S.loadingMatch);
    this.back = el("button", "back", line, S.title.back);
    this.back.type = "button";
    this.back.addEventListener("click", () => this.take(""));

    this.full = el("p", "join-full", card);
    this.full.setAttribute("role", "status");
    this.full.hidden = true;

    this.ways = el("div", "join-ways", card);
    const button = (way: Way, title: string, hint: string) => {
      const button = el("button", "join-way", this.ways);
      button.type = "button";
      el("strong", "", button, title);
      button.addEventListener("click", () => this.take(way));
      return { button, hint: el("span", "", button, hint) };
    };
    ({ button: this.tutorial, hint: this.tutorialHint } = button("tutorial", S.title.tutorial, S.title.tutorialHint));
    this.otherMap = el("a", "join-other-map", this.ways, S.title.otherMap);
    this.otherMap.href = `${GUIDE_TO_FRIENDS}#1-서버를-켠다`;
    this.otherMap.target = "_blank";
    this.otherMap.rel = "noopener";
    button("custom", S.title.custom, S.title.customHint);

    this.seats = el("div", "join-seats", card);
    const label = (this.named = el("label", "field", this.seats));
    el("span", "", label, S.playerName);
    this.name = el("input", "", label);
    this.name.name = "player";
    this.name.placeholder = S.playerNamePlaceholder;
    this.name.maxLength = 32;
    this.name.autocomplete = "username";
    this.name.value = localStorage.getItem(NAME_KEY) ?? "";

    el("h2", "", this.seats, S.chooseFaction);
    this.list = el("div", "factions", this.seats);
    this.list.setAttribute("role", "radiogroup");
    this.list.setAttribute("aria-label", S.chooseFaction);

    this.options = el("div", "join-options", this.seats);
    const box = (title: string, hint: string) => {
      const label = el("label", "lobby-fill", this.options);
      label.title = hint;
      const input = el("input", "", label);
      input.type = "checkbox";
      el("span", "", label, title);
      return { label, input };
    };
    this.fill = box(S.fillWithOpponents, S.fillWithOpponentsHint).input;
    this.fill.addEventListener("change", () => (this.filling = this.fill.checked));
    this.limit = new LimitChoice(this.options, (ticks) => {
      this.timeLimit = ticks;
      this.show();
    });
    const { label: guiding, input: follow } = box(S.guide.title, S.guide.offerHint);
    this.guiding = guiding;
    follow.checked = this.guide.on;
    follow.addEventListener("change", () => this.guide.follow(follow.checked));

    const query = new URLSearchParams(location.search);
    query.set("history", RECORD);
    const record = el("a", "join-record", card, S.history.open);
    record.href = `?${query}`;
    record.title = S.history.openHint;

    const foot = el("div", "join-foot", card);
    this.message = el("p", "join-message", foot);
    this.message.setAttribute("role", "alert");
    if (message) this.message.textContent = message;

    this.waitHint = el("p", "join-hint", foot, S.title.waitHint);
    const row = el("div", "join-buttons", foot);
    this.wait = el("button", "", row, S.title.wait);
    this.wait.type = "button";
    this.wait.addEventListener("click", () => this.submit(false));
    this.drop = el("button", "", row, S.title.drop);
    this.drop.type = "button";
    this.drop.addEventListener("click", () => this.askDrop());
    this.button = el("button", "primary", row, S.join);
    this.button.type = "submit";
    card.addEventListener("submit", (e) => {
      e.preventDefault();
      this.submit(true);
    });

    this.confirm = new Confirm(this.root);

    if (left) void left.then(() => this.refresh());
    else this.refresh();
    this.show();
  }

  /** The player picks how to play, or goes back to that. */
  private take(way: Way) {
    this.way = way;
    this.message.textContent = "";
    this.render();
    // The button that was pressed is gone.
    if (way === "custom" && !this.name.value) this.name.focus();
    else if (way) this.back.focus();
    else this.ways.querySelector<HTMLElement>("button:enabled")!.focus();
  }

  /** What the card shows, by the way taken. Nothing is asked before the server has said whether somebody is there. */
  private show() {
    const { info, way } = this;
    const custom = way === "custom";
    this.ways.hidden = !info || !!way;
    this.seats.hidden = this.button.hidden = !way;
    this.about.hidden = custom || way === "tutorial";
    this.back.hidden = !way || !info || !unopened(info);
    this.status.classList.toggle("theirs", way === "guest");
    this.named.hidden = way === "tutorial";
    if (!info || way !== "guest") this.drop.hidden = true;
    this.options.hidden = this.wait.hidden = this.waitHint.hidden = !custom;
    if (!info) return;
    const led = teaches(info);
    this.guiding.hidden = !led;
    this.tutorial.disabled = !led;
    this.otherMap.hidden = led;
    this.tutorialHint.textContent = led ? S.title.tutorialHint : S.title.tutorialNot(S.maps[info.scenario] ?? info.scenario);
    this.fill.checked = this.filling ?? info.fill;
    this.limit.update(this.timeLimit ?? info.time_limit, [info.time_limit], true);
  }

  /**
   * The names are enough to join: the map comes when it comes. Asked again with the next refresh
   * when it fails, or when the server has another scenario by now.
   */
  private async loadMap(factions: string) {
    this.loading = true;
    try {
      const st = await fetchMap(this.matchId, this.abort.signal);
      if (this.abort.signal.aborted || st.factions.map((f) => f.key).join("\n") !== factions) return;
      this.mapOf = factions;
      this.map = new JoinMap(this.atlas, st, {
        over: (faction) => this.point(faction),
        pick: (faction) => {
          const f = this.info?.factions[faction - 1];
          if (f && (!f.taken || asksFor(f, this.mine))) this.choose(f.key);
        },
      });
      this.size();
      this.highlight();
    } catch (err) {
      if (!this.abort.signal.aborted) console.warn(err);
    } finally {
      this.loading = false;
    }
  }

  /** Writes how large each nation starts into its row. The buttons stay: one may be under a press. */
  private size() {
    const nations = this.map!.st.factions;
    const sizes = [
      ["land", (id: number) => nations[id - 1].start.provinces],
      ["factories", (id: number) => nations[id - 1].start.factoryLevels],
      ["divisions", (id: number) => nations[id - 1].start.divisions],
    ] as const;
    this.buttons.forEach(({ sizes: cells }, i) => {
      for (const [what, of] of sizes) {
        const most = Math.max(...nations.map((n) => of(n.id)), 1);
        cells[what].textContent = of(i + 1).toLocaleString("ko-KR");
        cells[what].style.setProperty("--share", `${(100 * of(i + 1)) / most}%`);
      }
    });
  }

  private point(faction: number) {
    if (faction === this.over) return;
    this.over = faction;
    this.highlight();
  }

  private choose(key: string) {
    this.choice = key;
    this.asking = this.info?.factions.find((f) => f.key === key)?.taken ? key : "";
    this.message.textContent = "";
    this.render();
  }

  /** The nation under the pointer stands out on the map and in the list, or the one chosen. */
  private highlight() {
    const chosen = (this.info?.factions.findIndex((f) => f.key === this.choice) ?? -1) + 1;
    const shown = this.over || chosen;
    this.map?.show(shown);
    this.buttons.forEach(({ button }, i) => button.classList.toggle("over", i + 1 === this.over));
    const f = this.map?.st.faction(shown);
    this.caption.textContent = f ? S.starts.size(f.name || f.key, f.start.provinces, f.start.factoryLevels, f.start.divisions) : !this.map ? S.starts.loading : this.way ? S.starts.pick : S.starts.look;
  }

  private async refresh() {
    if (this.abort.signal.aborted) return; // gone while it waited
    this.timer = null;
    const { round } = this;
    try {
      const waiting = this.room.kind === "full" && !(await seatedHere(this.matchId));
      const info = await fetchMatch(this.matchId, this.abort.signal, waiting);
      if (!this.dropping && round === this.round) {
        this.info = info;
        this.render();
      }
    } catch (err) {
      if (this.abort.signal.aborted) return;
      this.info = null;
      this.show();
      this.status.textContent = S.matchLoadFailed;
      this.status.classList.add("error");
      this.list.replaceChildren();
      this.buttons = [];
      console.warn(err);
    }
    // Keep the taken/free state current while the player decides.
    if (!this.abort.signal.aborted) this.timer = setTimeout(() => this.refresh(), round === this.round ? REFRESH_MS : 0);
  }

  private render() {
    const info = this.info!;
    const phase = MatchPhase[info.phase as keyof typeof MatchPhase] ?? MatchPhase.UNSPECIFIED;
    this.status.classList.remove("error");
    const map = S.maps[info.scenario] ?? info.scenario;
    const free = unopened(info);
    // For good: should that one leave again, this player is not sent back to the start with half of it filled in.
    const comes = !free && this.way !== "guest";
    const picked = this.way === "custom" || this.way === "tutorial";
    if (comes) this.way = "guest";
    this.show();
    const mine = (this.mine = names(localStorage, this.name.value.trim()));
    const host = info.phase !== "LOBBY" && info.host && mine.includes(info.host) ? undefined : info.host; // who is waited for, and is back
    this.status.textContent = free ? S.title.map(map, info.factions.length) : S.title.match(host, map, phase, info.tick);
    // What was picked here does not go without a word.
    const news = comes && picked && info.host ? [S.title.first(info.host)] : [];
    const gone = info.factions.find((f) => f.key === this.choice && f.taken && !(this.asking === f.key && asksFor(f, mine)));
    if (gone) {
      this.choice = "";
      if (gone.player) news.push(S.title.gone(gone.player));
    }
    if (news.length) this.message.textContent = news.join(" ");
    this.own = this.way === "guest" ? ownSeat(localStorage, info, mine) : "";
    this.beside = this.way === "guest" ? (info.factions.find((f) => f.taken && !f.opponent && seatIn(f, mine))?.key ?? "") : "";
    this.choice ||= this.own || this.beside;
    this.room = noRoom(info, this.room, mine);
    this.full.hidden = !this.room.kind;
    if (this.full.textContent !== this.room.text) this.full.textContent = this.room.text;
    this.asking = info.factions.find((f) => f.key === this.choice && asksFor(f, mine))?.key ?? "";
    this.button.disabled = info.factions.every((f) => f.taken && !asksFor(f, mine));
    this.button.textContent = this.way !== "guest" ? S.start : this.asking ? S.askToShare : phase === MatchPhase.RUNNING && this.own && this.choice === this.own ? S.title.goOn : S.join;
    this.drop.hidden = this.way !== "guest" || !forsaken(info, mine);
    this.drop.textContent = phase === MatchPhase.ENDED ? S.title.back : S.title.drop;
    this.confirm.update();
    // Update the buttons in place: replacing them on every refresh would lose
    // a click that spans the refresh, and the keyboard focus.
    const keys = info.factions.map((f) => f.key).join("\n");
    if (keys !== this.buttons.map((b) => b.key).join("\n")) this.build(info);
    info.factions.forEach((f, i) => {
      const { button, state, people } = this.buttons[i];
      const asks = asksFor(f, mine);
      button.disabled = f.taken && !asks;
      button.setAttribute("aria-checked", String(f.key === this.choice));
      state.textContent = f.opponent ? S.takenByOpponent : asks ? (seatIn(f, mine) ? S.title.own : S.askToShare) : f.taken ? S.takenBy(peopleIn(f).join(" · ")) : f.key === this.own ? S.title.own : f.away ? S.seatOf(lostIn(f).join(" · ")) : S.free;
      people.textContent = asks ? peopleIn(f).join(" · ") : "";
      state.title = asks ? S.sharedHint(peopleIn(f)[0]) : f.away && !f.taken && f.key !== this.own ? S.seatOfHint(lostIn(f).join(", ")) : "";
    });
    if (comes && (this.own || this.beside)) this.button.focus();
    else if (comes && !this.name.value) this.name.focus();
    this.highlight();
    if (this.mapOf !== keys && !this.loading) void this.loadMap(keys);
  }

  /** Creates one button per faction. The match's factions do not change, so this runs once, unless the server is started again with others. */
  private build(info: MatchInfo) {
    this.list.replaceChildren();
    this.map?.destroy(); // of other factions, if there was one
    this.map = null;
    this.mapOf = "";
    const head = el("div", "faction-head", this.list);
    head.title = S.starts.hint;
    for (const what of SIZES) el("span", "", head, S.starts[what]);
    this.buttons = info.factions.map((f, i) => {
      // Around the button: one that is taken is disabled, and tells nothing of the pointer.
      const row = el("div", "faction-row", this.list);
      row.addEventListener("pointerenter", () => this.point(i + 1));
      row.addEventListener("pointerleave", () => this.point(0));
      const button = el("button", "faction", row);
      button.type = "button";
      button.setAttribute("role", "radio");
      button.dataset.key = f.key;
      swatch(factionColor(i + 1), button);
      const name = el("span", "faction-name", button, f.name || f.key);
      const people = el("small", "faction-people", name);
      const sizes = Object.fromEntries(SIZES.map((what) => [what, el("span", "faction-size", button, "–")])) as Record<Size, HTMLElement>;
      const state = el("span", "faction-state", button);
      button.addEventListener("click", () => this.choose(f.key));
      button.addEventListener("focus", () => this.point(i + 1));
      button.addEventListener("blur", () => this.point(0));
      return { key: f.key, button, state, people, sizes };
    });
  }

  private askDrop() {
    if (this.info?.phase === "ENDED") return void this.giveUp(); // nothing is lost that could go on
    this.confirm.ask({
      title: S.title.dropAsk,
      text: () => (this.info?.phase === "RUNNING" && !this.drop.hidden ? [S.renewText, ...(playedHere(localStorage, this.info) ? [] : [S.title.dropOthers])].join(" ") : null),
      yes: S.title.drop,
      no: S.title.dropNo,
      then: () => void this.giveUp(),
    });
  }

  private async giveUp() {
    const info = this.info!;
    const seat = this.own || info.factions.find((f) => !f.taken)?.key;
    if (!seat || this.dropping) return;
    this.dropping = this.drop.disabled = this.button.disabled = true;
    this.drop.textContent = S.title.dropping;
    this.message.textContent = "";
    let failed = false;
    try {
      const player = info.factions.find((f) => f.key === seat)!.away ?? unnamed(localStorage, S.title.nobody);
      await abandon({ matchId: this.matchId, faction: seat, playerName: player });
      this.way = "";
      this.choice = "";
    } catch (err) {
      console.warn(err);
      failed = true;
    }
    if (this.abort.signal.aborted) return;
    this.dropping = this.drop.disabled = false;
    this.round++;
    if (failed) this.message.textContent = S.title.dropFailed;
    if (!this.timer) return; // an answer is on its way, and the next one is asked for after it
    clearTimeout(this.timer);
    await this.refresh();
    if (!failed && !this.way) this.ways.querySelector<HTMLElement>("button:enabled")?.focus();
  }

  /** `start`: not to wait for friends. Only for the one who opens the match. */
  private submit(start: boolean) {
    const { way, info } = this;
    if (!way || !info) return;
    const name = this.name.value.trim();
    // Who starts at once is seen by nobody for now, and who goes on with that is known. The others want to know who it is.
    if (!name && (way === "guest" ? !this.choice || ![this.own, this.beside].includes(this.choice) : !start)) {
      this.message.textContent = S.nameRequired;
      this.name.focus();
      return;
    }
    if (!this.choice) {
      this.message.textContent = S.factionRequired;
      return;
    }
    if (name) localStorage.setItem(NAME_KEY, name);
    const join = { matchId: this.matchId, faction: this.choice, playerName: name || unnamed(localStorage, S.title.nobody) };
    if (way === "guest") return this.onJoin(this.asking ? { ...join, beside: true, askedOf: info.factions.find((f) => f.key === this.asking)?.player } : join);
    if (way === "tutorial") this.guide.follow(true);
    const fill = way === "tutorial" || (this.filling ?? info.fill);
    this.onJoin(join, { timeLimit: this.timeLimit ?? info.time_limit, fill, start });
  }

  destroy() {
    this.abort.abort();
    this.confirm.close();
    this.map?.destroy();
    if (this.timer) clearTimeout(this.timer);
    this.root.remove();
  }
}
