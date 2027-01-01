// Join screen: player name, faction choice from /api/match, and the phase of the room. The map
// beside it (/api/map) shows where each nation is, and its row how large it starts.

import type { JoinInfo } from "../net";
import { factionColor } from "../palette";
import { seatedHere } from "../seat";
import { S } from "../strings";
import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { el, swatch } from "./dom";
import { fetchMap, JoinMap } from "./join-map";

/** GET /api/match, see docs/protocol.md. */
export interface MatchInfo {
  id: string;
  phase: "LOBBY" | "RUNNING" | "ENDED" | string;
  tick: number;
  /** The name of the host, if anybody is connected. */
  host?: string;
  /** `away`: whose seat it is that is free, as their connection is lost. */
  factions: { key: string; name: string; taken: boolean; player?: string; away?: string; opponent?: boolean }[];
}

/** `waiting`: there is no seat for who asks, and they wait for one. The host is told. */
export async function fetchMatch(id: string, signal?: AbortSignal, waiting = false): Promise<MatchInfo> {
  const r = await fetch(`/api/match?id=${encodeURIComponent(id)}${waiting ? "&waiting=1" : ""}`, { signal, cache: "no-store" });
  if (!r.ok) throw new Error(`GET /api/match: ${r.status}`);
  return (await r.json()) as MatchInfo;
}

/** What there is to say of the free nations: none is, one is again, or only those of people who are lost. */
export interface Room { kind: "" | "full" | "over" | "away"; text: string }

/** `said`: what it was before. `name`: who is asking, as far as they have said. */
export function noRoom({ phase, host, factions }: MatchInfo, said: Room, name: string): Room {
  if (factions.every((f) => f.taken)) {
    // A new match takes the nations from the computer, but not from people.
    const why = !factions.some((f) => f.opponent) ? S.noRoom.people : phase === "ENDED" ? S.noRoom.ended(host) : S.noRoom.begun(host);
    return { kind: "full", text: why };
  }
  if (factions.some((f) => !f.taken && !f.away)) return said.kind ? { kind: "over", text: S.noRoom.over } : said;
  // Only the seat of somebody who is lost: it can be taken, but it is not for this to send anybody there.
  if (said.kind === "full") return said;
  const away = factions.flatMap((f) => (!f.taken && f.away) || []);
  return away.includes(name) ? { kind: "", text: "" } : { kind: "away", text: S.noRoom.away(away) }; // or it is theirs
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
  private readonly status: HTMLElement;
  private readonly list: HTMLElement;
  private readonly name: HTMLInputElement;
  private readonly button: HTMLButtonElement;
  private readonly message: HTMLElement;
  /** Why nobody can join now, and what to do about it. */
  private readonly full: HTMLElement;
  private room: Room = { kind: "", text: "" };
  private info: MatchInfo | null = null;
  private buttons: { key: string; button: HTMLButtonElement; state: HTMLElement; sizes: Record<Size, HTMLElement> }[] = [];
  private choice = "";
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

  constructor(
    container: HTMLElement,
    private readonly matchId: string,
    private readonly onJoin: (j: JoinInfo) => void,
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
    this.status = el("p", "join-status", card, S.loadingMatch);

    this.full = el("p", "join-full", card);
    this.full.setAttribute("role", "status");
    this.full.hidden = true;

    const label = el("label", "field", card);
    el("span", "", label, S.playerName);
    this.name = el("input", "", label);
    this.name.name = "player";
    this.name.placeholder = S.playerNamePlaceholder;
    this.name.maxLength = 32;
    this.name.autocomplete = "username";
    this.name.value = localStorage.getItem(NAME_KEY) ?? "";

    el("h2", "", card, S.chooseFaction);
    this.list = el("div", "factions", card);
    this.list.setAttribute("role", "radiogroup");
    this.list.setAttribute("aria-label", S.chooseFaction);

    this.message = el("p", "join-message", card);
    this.message.setAttribute("role", "alert");
    if (message) this.message.textContent = message;

    this.button = el("button", "primary", card, S.join);
    this.button.type = "submit";
    const query = new URLSearchParams(location.search);
    query.set("history", RECORD);
    const record = el("a", "join-record", card, S.history.open);
    record.href = `?${query}`;
    record.title = S.history.openHint;
    card.addEventListener("submit", (e) => {
      e.preventDefault();
      this.submit();
    });

    if (left) void left.then(() => this.refresh());
    else this.refresh();
    if (!this.name.value) this.name.focus();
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
          if (f && !f.taken) this.choose(f.key);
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
    this.caption.textContent = f ? S.starts.size(f.name || f.key, f.start.provinces, f.start.factoryLevels, f.start.divisions) : this.map ? S.starts.pick : S.starts.loading;
  }

  private async refresh() {
    if (this.abort.signal.aborted) return; // gone while it waited
    this.timer = null;
    try {
      const waiting = this.room.kind === "full" && !(await seatedHere(this.matchId));
      this.info = await fetchMatch(this.matchId, this.abort.signal, waiting);
      this.render();
    } catch (err) {
      if (this.abort.signal.aborted) return;
      this.info = null;
      this.status.textContent = S.matchLoadFailed;
      this.status.classList.add("error");
      this.list.replaceChildren();
      this.buttons = [];
      console.warn(err);
    }
    // Keep the taken/free state current while the player decides.
    if (!this.abort.signal.aborted) this.timer = setTimeout(() => this.refresh(), REFRESH_MS);
  }

  private render() {
    const info = this.info!;
    const phase = MatchPhase[info.phase as keyof typeof MatchPhase] ?? MatchPhase.UNSPECIFIED;
    this.status.classList.remove("error");
    this.status.textContent = S.matchLine(info.id, S.phase[phase], info.tick);
    if (info.factions.find((f) => f.key === this.choice)?.taken) this.choice = "";
    this.room = noRoom(info, this.room, this.name.value.trim());
    this.full.hidden = !this.room.kind;
    if (this.full.textContent !== this.room.text) this.full.textContent = this.room.text;
    this.button.disabled = info.factions.every((f) => f.taken);
    // Update the buttons in place: replacing them on every refresh would lose
    // a click that spans the refresh, and the keyboard focus.
    const keys = info.factions.map((f) => f.key).join("\n");
    if (keys !== this.buttons.map((b) => b.key).join("\n")) this.build(info);
    info.factions.forEach((f, i) => {
      const { button, state } = this.buttons[i];
      button.disabled = f.taken;
      button.setAttribute("aria-checked", String(f.key === this.choice));
      state.textContent = f.opponent ? S.takenByOpponent : f.taken ? S.takenBy(f.player || "?") : f.away ? S.seatOf(f.away) : S.free;
      state.title = f.away && !f.taken ? S.seatOfHint(f.away) : "";
    });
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
      el("span", "faction-name", button, f.name || f.key);
      const sizes = Object.fromEntries(SIZES.map((what) => [what, el("span", "faction-size", button, "–")])) as Record<Size, HTMLElement>;
      const state = el("span", "faction-state", button);
      button.addEventListener("click", () => this.choose(f.key));
      button.addEventListener("focus", () => this.point(i + 1));
      button.addEventListener("blur", () => this.point(0));
      return { key: f.key, button, state, sizes };
    });
  }

  private submit() {
    const name = this.name.value.trim();
    if (!name) {
      this.message.textContent = S.nameRequired;
      this.name.focus();
      return;
    }
    if (!this.choice) {
      this.message.textContent = S.factionRequired;
      return;
    }
    localStorage.setItem(NAME_KEY, name);
    this.onJoin({ matchId: this.matchId, faction: this.choice, playerName: name });
  }

  destroy() {
    this.abort.abort();
    this.map?.destroy();
    if (this.timer) clearTimeout(this.timer);
    this.root.remove();
  }
}
