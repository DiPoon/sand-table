// The title, and the way into a match. Who opens the address first picks what to play: the
// tutorial, or a match of their own on a map they pick, which starts at once with the computer in the other nations, or
// waits in the lobby for friends. Who comes to a match that somebody
// opened is told whose it is, and has only one way to go: a name, and a nation from /api/match. The
// map beside it (/api/map) shows where each nation is, and its row how large it starts.

import { abandon } from "../abandon";
import { Guide, teaches } from "../guide";
import { fetchMenu, named, type MapInfo, type Menu } from "../menu";
import type { JoinInfo } from "../net";
import { factionColor } from "../palette";
import { lostIn, names, ownSeat, playedHere, playedWith, unnamed } from "../returning";
import { seatedHere } from "../seat";
import { S } from "../strings";
import { ErrorCode, MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { Confirm } from "./confirm";
import { el, swatch } from "./dom";
import { fetchMap, JoinMap } from "./join-map";
import { lasts, LimitChoice } from "./limit";
import { MapChoice } from "./map-choice";
import type { StaticInfo } from "../store";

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
  /** Someone looks for an opponent: who it is is not told, and only another one who does can come in. */
  searching?: boolean;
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
  const info = (await r.json()) as MatchInfo;
  named(info.factions);
  return info;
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
  if (factions.every((f) => f.taken)) {
    const ways = factions.filter((f) => asksFor(f, mine));
    const open = ways.find((f) => seatIn(f, mine)) ?? ways[0];
    if (open && (phase === "LOBBY" || seatIn(open, mine))) return { kind: "", text: "" };
    // Somebody new to a match that runs may ask to lead a nation with who has it, or wait for one of their own.
    const led = factions.some((f) => f.opponent);
    if (ways.length > 1) return { kind: "full", text: S.noRoom.shareAny(led, host) };
    if (open) return { kind: "full", text: S.noRoom.share(open.player ?? "?", open.name || open.key, led, host) };
    // A new match takes the nations from the computer, but not from people.
    const why = !led ? S.noRoom.people : phase === "ENDED" ? S.noRoom.ended(host) : S.noRoom.begun(host);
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
/** The map picked last for a match of their own in this browser. */
const MAP_KEY = "sandtable.map";
const REFRESH_MS = 2000;
const STALE_MS = 1000;
const AGAIN_MS = 100;

/** Which list of nations this is: two maps may have the same ones, in other places. */
const listOf = (scenario: string, factions: readonly { key: string }[]) => [scenario, ...factions.map((f) => f.key)].join("\n");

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
  private readonly versus: HTMLButtonElement;
  private readonly custom: HTMLButtonElement;
  private readonly back: HTMLButtonElement;
  /** The name, the nations and the button. */
  private readonly seats: HTMLElement;
  private readonly named: HTMLElement;
  /** What is picked in the lobby, for one who does not stop there. */
  private readonly options: HTMLElement;
  private readonly fill: HTMLInputElement;
  private readonly limit: LimitChoice;
  private readonly maps: MapChoice;
  /** What there is to pick from. It does not change while the server runs. */
  private menu: Menu | null = null;
  /** The map picked here, now or the last time, or "". */
  private scenario = localStorage.getItem(MAP_KEY) ?? "";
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
  /** Until then, whoever is said to look for an opponent may be this player, who has just given it up. */
  private stale = 0;
  private buttons: { key: string; button: HTMLButtonElement; state: HTMLElement; /** Those who can be asked. */ people: HTMLElement; sizes: Record<Size, HTMLElement> }[] = [];
  private choice = "";
  /** The same if somebody leads it, and it was so when it was chosen: they are to be asked. Else "". */
  private asking = "";
  /** Who was in each nation when it was shown last, by its key. */
  private people = new Map<string, string[]>();
  /** The message asks for a nation to be picked again. It is about the map that was there then. */
  private again = false;
  /** The nation that was picked for the player, as the only way in, or "". */
  private offered = "";
  /** What the message says of who came into this nation. It holds until there is room in it again. */
  private cameIn = { key: "", text: "" };
  /** The nation that this browser played in the match that is there, or "". */
  private own = "";
  /** The nation somebody is in where a seat beside them is theirs, or "". */
  private beside = "";
  /** The nation under the pointer, on the map or in the list, by its ID. 0 = none. */
  private over = 0;
  private map: JoinMap | null = null;
  /** What the list, the map and the map on its way are of: the scenario and its nations, as `render` joins them. */
  private listOf = "";
  private mapOf = "";
  private loadingOf = "";
  /** The maps that were shown, by their scenario: one who compares them goes back and forth. */
  private readonly atlases = new Map<string, StaticInfo>();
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
    /** An opponent was being looked for in that match. */
    sought = false,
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
    const button = (press: () => void, title: string, hint: string) => {
      const button = el("button", "join-way", this.ways);
      button.type = "button";
      el("strong", "", button, title);
      button.addEventListener("click", press);
      el("span", "", button, hint);
      return button;
    };
    this.tutorial = button(() => this.take("tutorial"), S.title.tutorial, S.title.tutorialHint);
    this.versus = button(() => this.seek(), S.title.versus, S.title.versusHint);
    if (this.guide.unread) el("span", "join-new", this.versus, S.title.versusNew);
    this.custom = button(() => this.take("custom"), S.title.custom, S.title.customHint);

    this.seats = el("div", "join-seats", card);
    const label = (this.named = el("label", "field", this.seats));
    el("span", "", label, S.playerName);
    this.name = el("input", "", label);
    this.name.name = "player";
    this.name.placeholder = S.playerNamePlaceholder;
    this.name.maxLength = 32;
    this.name.autocomplete = "username";
    this.name.value = localStorage.getItem(NAME_KEY) ?? "";

    this.name.addEventListener("input", () => {
      if (this.message.textContent === S.nameRequired) this.message.textContent = "";
    });

    this.maps = new MapChoice(this.seats, (scenario) => {
      if (scenario === this.shown?.scenario) return;
      const had = this.timeLimit;
      this.scenario = scenario;
      localStorage.setItem(MAP_KEY, scenario);
      this.timeLimit = null; // each map has its own
      this.message.textContent = "";
      this.render();
      const now = this.shown!.time_limit;
      if (had !== null && had !== now) el("span", "limit-back", this.message, (this.message.textContent && " ") + S.title.limitBack(lasts(now)));
    });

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
      this.message.querySelector(".limit-back")?.remove(); // it is another one now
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

    if (left) void left.then(() => {
      if (sought) this.stale = performance.now() + STALE_MS;
      void this.refresh();
    });
    else this.refresh();
    this.show();
  }

  /** Looks for an opponent. Nothing is asked: who has never given a name gets one. */
  private seek() {
    this.onJoin({ matchId: this.matchId, faction: "", playerName: this.name.value.trim() || unnamed(localStorage, S.title.nobody), versus: true });
  }

  /** The player picks how to play, or goes back to that. */
  private take(way: Way) {
    this.way = way;
    this.message.textContent = "";
    this.again = false;
    this.render();
    // The button that was pressed is gone.
    if (way === "custom" && !this.name.value) this.name.focus();
    else if (way) this.back.focus();
    else this.ways.querySelector<HTMLElement>("button:enabled")!.focus();
  }

  /**
   * The match as it is to open, for one who picks their own: on the map they picked last, or the one the server was started
   * with. The room may have another one, left by the tutorial or by who was there before. For the others it is the room as it is.
   */
  private get shown(): MatchInfo | null {
    const { info, way, menu } = this;
    if (!info || !(way ? way !== "guest" : unopened(info))) return info;
    const find = (scenario?: string) => menu?.maps.find((m) => m.scenario === scenario);
    const map = way === "tutorial" ? find(this.taught) : (find(this.scenario) ?? find(menu?.first));
    return map ? { ...info, scenario: map.scenario, time_limit: map.time_limit, factions: map.factions.map((f) => ({ ...f, taken: false })) } : info;
  }

  /** The map of the tutorial, or "". */
  private get taught(): string {
    const led = (scenario?: string) => this.menu?.maps.find((m: MapInfo) => m.scenario === scenario && teaches(m));
    return (led(this.menu?.tutorial) ?? led(this.info?.scenario))?.scenario ?? "";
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
    const view = this.shown;
    if (!info || !view) return;
    const maps = this.menu?.maps ?? [];
    this.maps.root.hidden = !custom || maps.length < 2;
    this.maps.update(maps, view.scenario, true);
    this.guiding.hidden = !teaches(view);
    this.tutorial.hidden = !this.taught;
    this.versus.hidden = !this.menu?.versus;
    this.tutorial.disabled = this.custom.disabled = !!info.searching;
    this.fill.checked = this.filling ?? info.fill;
    this.limit.update(this.timeLimit ?? view.time_limit, [view.time_limit], true);
  }

  /**
   * The names are enough to join: the map comes when it comes. Asked again with the next refresh
   * when it fails, or when the server has other nations on it by now.
   */
  private async loadMap(scenario: string) {
    const of = (this.loadingOf = this.listOf);
    try {
      const st = this.atlases.get(scenario) ?? (await fetchMap(this.matchId, scenario, this.abort.signal));
      if (this.abort.signal.aborted || listOf(scenario, st.factions) !== of) return;
      this.atlases.set(scenario, st);
      if (of !== this.listOf || of === this.mapOf) return; // another one was picked meanwhile
      this.mapOf = of;
      this.map = new JoinMap(this.atlas, st, {
        over: (faction) => this.point(faction),
        pick: (faction) => {
          const f = this.shown?.factions[faction - 1];
          if (f && (!f.taken || asksFor(f, this.mine))) this.choose(f.key);
        },
      });
      this.size();
      this.highlight();
    } catch (err) {
      if (!this.abort.signal.aborted) console.warn(err);
    } finally {
      if (this.loadingOf === of) this.loadingOf = "";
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
    this.offered = "";
    this.asking = this.shown?.factions.find((f) => f.key === key)?.taken ? key : "";
    this.message.textContent = "";
    this.again = false;
    this.render();
  }

  /** The nation under the pointer stands out on the map and in the list, or the one chosen. */
  private highlight() {
    const chosen = (this.shown?.factions.findIndex((f) => f.key === this.choice) ?? -1) + 1;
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
      // A server that was started again may have others.
      if (!this.menu?.maps.some((m) => m.scenario === info.scenario)) this.menu = await fetchMenu(this.abort.signal);
      if (info.searching && performance.now() < this.stale) {
        if (!this.abort.signal.aborted) this.timer = setTimeout(() => this.refresh(), AGAIN_MS);
        return;
      }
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
      this.listOf = "";
      console.warn(err);
    }
    // Keep the taken/free state current while the player decides.
    if (!this.abort.signal.aborted) this.timer = setTimeout(() => this.refresh(), round === this.round ? REFRESH_MS : 0);
  }

  private render() {
    const room = this.info!;
    const phase = MatchPhase[room.phase as keyof typeof MatchPhase] ?? MatchPhase.UNSPECIFIED;
    this.status.classList.remove("error");
    // It is over soon, one way or the other. Until then there is one thing to play.
    const sought = !!room.searching;
    const free = sought || unopened(room);
    // For good: should that one leave again, this player is not sent back to the start with half of it filled in.
    const comes = !free && this.way !== "guest";
    const picked = this.way === "custom" || this.way === "tutorial";
    if (comes) this.way = "guest";
    if (sought) this.way = "";
    this.show();
    const info = this.shown!;
    const map = S.maps[info.scenario] ?? info.scenario;
    const mine = (this.mine = names(localStorage, this.name.value.trim()));
    const host = info.phase !== "LOBBY" && info.host && mine.includes(info.host) ? undefined : info.host; // who is waited for, and is back
    this.status.textContent = sought ? S.title.sought : free ? S.title.map(map, info.factions.length) : S.title.match(host, map, phase, info.tick);
    // What was picked here does not go without a word.
    const { cameIn } = this;
    if (cameIn.text && this.message.textContent === cameIn.text && info.factions.some((f) => f.key === cameIn.key && (!f.taken || asksFor(f, mine)))) {
      this.message.textContent = "";
      this.again = false;
    }
    const news = comes && picked && info.host ? [S.title.first(info.host)] : [];
    // Update the buttons in place: replacing them on every refresh would lose
    // a click that spans the refresh, and the keyboard focus.
    const list = listOf(info.scenario, info.factions);
    if (list !== this.listOf) {
      const lost = !!this.choice && !info.factions.some((f) => f.key === this.choice);
      if (lost) this.choice = "";
      // Who has been told to pick again and has not yet is told of each map after that one: the host may try them all.
      if (this.way === "guest" && (this.choice || lost || this.again)) {
        this.again = !this.choice;
        news.push(S.title.otherMap(map, this.again));
      } else if (lost && this.way === "custom") news.push(S.title.notThere);
      this.build(info, list);
    }
    // Whoever was to be asked is lost. To sit down in their place is something else, and not for the same press.
    if (this.asking && info.factions.some((f) => f.key === this.asking && !f.taken && f.away)) this.choice = "";
    const held = info.factions.find((f) => f.key === this.choice && f.taken && !(this.asking === f.key && asksFor(f, mine)));
    // A partner who was away as well may be back first. The seat beside them is still this player's.
    const back = held && asksFor(held, mine) && seatIn(held, mine);
    if (back) news.push(S.title.partnerBack(held.player ?? "?"));
    const gone = back ? undefined : held;
    if (gone) {
      this.choice = "";
      // Who was there already did not just come, and with nobody new the lines above say why it cannot be had.
      const before = this.people.get(gone.key) ?? [];
      const came = gone.player ? peopleIn(gone).filter((name) => !before.includes(name)) : [];
      if (came.length) news.push(S.title.gone(came, info.factions.some((f) => !f.taken || asksFor(f, mine))));
      this.again = true;
    }
    this.people = new Map(info.factions.map((f) => [f.key, f.player ? peopleIn(f) : []]));
    if (news.length) this.message.textContent = news.join(" ");
    if (gone && news.length) this.cameIn = { key: gone.key, text: news.join(" ") };
    this.own = this.way === "guest" ? ownSeat(localStorage, info, mine) : "";
    this.beside = this.way === "guest" ? (info.factions.find((f) => f.taken && !f.opponent && seatIn(f, mine))?.key ?? "") : "";
    // What the player did not pick does not stay picked once there is another way.
    if (this.offered && this.choice === this.offered) this.choice = "";
    this.offered = "";
    this.choice ||= this.own || this.beside;
    // The one way into a match that runs is picked, so that the button says what it does. Not for one who came for another nation
    // and is to pick again: this one may be led by their opponent.
    if (!this.choice && !this.again && phase === MatchPhase.RUNNING && info.factions.every((f) => f.taken)) {
      const ways = info.factions.filter((f) => asksFor(f, mine));
      if (ways.length === 1) this.choice = this.offered = ways[0].key;
    }
    if (this.beside && this.message.textContent === S.error[ErrorCode.UNKNOWN_FACTION]) {
      const there = info.factions.find((f) => f.key === this.beside)!;
      this.message.textContent = S.title.movedSeat(there.name || there.key);
    }
    if (this.message.textContent === S.error[ErrorCode.FACTION_TAKEN]) {
      const last = info.factions.find((f) => f.key === playedHere(localStorage, info) && f.player);
      const known = [...playedWith(localStorage, info), ...mine];
      const came = last ? peopleIn(last).filter((name) => !known.includes(name)) : [];
      if (last && came.length) this.cameIn = { key: last.key, text: (this.message.textContent = S.title.seatGiven(came)) };
    }
    this.room = sought ? { kind: "", text: "" } : noRoom(info, this.room, mine);
    this.full.hidden = !this.room.kind;
    if (this.full.textContent !== this.room.text) this.full.textContent = this.room.text;
    this.asking = info.factions.find((f) => f.key === this.choice && asksFor(f, mine))?.key ?? "";
    this.button.disabled = info.factions.every((f) => f.taken && !asksFor(f, mine));
    this.button.textContent = this.way !== "guest" ? S.start : this.asking ? S.askToShare : phase === MatchPhase.RUNNING && this.own && this.choice === this.own ? S.title.goOn : S.join;
    this.drop.hidden = this.way !== "guest" || !forsaken(info, mine);
    this.drop.textContent = phase === MatchPhase.ENDED ? S.title.back : S.title.drop;
    this.confirm.update();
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
    if (this.mapOf !== list && this.loadingOf !== list) void this.loadMap(info.scenario);
  }

  /** Creates one button per faction. Once for a map, as its factions do not change. */
  private build(info: MatchInfo, list: string) {
    this.listOf = list;
    // The map first: a row that has the focus loses it on its way out, and another nation would stand out on the old map.
    this.map?.destroy();
    this.map = null;
    this.mapOf = "";
    this.over = 0; // the number of a nation of the old map
    this.list.replaceChildren();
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
      text: () => {
        if (this.info?.phase !== "RUNNING" || this.drop.hidden) return null;
        const partners = playedWith(localStorage, this.info);
        const others = !playedHere(localStorage, this.info) ? [S.title.dropOthers] : partners.length ? [S.title.dropShared(partners)] : [];
        return [S.renewText, ...others].join(" ");
      },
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
    const { way, shown: info } = this;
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
    // Which of several answers is not told to those outside.
    const asked = info.factions.find((f) => f.key === this.asking);
    if (way === "guest") return this.onJoin(this.asking ? { ...join, beside: true, askedOf: asked?.partners?.length ? undefined : asked?.player } : join);
    if (way === "tutorial") this.guide.follow(true);
    const fill = way === "tutorial" || (this.filling ?? info.fill);
    const timeLimit = way === "tutorial" ? info.time_limit : this.timeLimit ?? info.time_limit;
    this.onJoin({ ...join, scenario: info.scenario }, { timeLimit, fill, start });
  }

  destroy() {
    this.abort.abort();
    this.confirm.close();
    this.map?.destroy();
    if (this.timer) clearTimeout(this.timer);
    this.root.remove();
  }
}
