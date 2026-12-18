// Top bar: clock, pause, speed, players, connection.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import type { ConnState } from "../net";
import { runDry } from "../notices";
import { amounts, standings } from "../outcome";
import { factionColor } from "../render";
import type { Store } from "../store";
import { clock, S, span } from "../strings";
import { el, swatch, whole } from "./dom";
import { percent } from "./nations";

export interface TopBarActions {
  setPause(paused: boolean): void;
  setSpeed(speed: number): void;
  surrender(): void;
  leave(): void;
  /** Shows or hides how far every nation is from surrendering. */
  nations(): void;
}

export const SPEEDS = [1, 2, 3, 4, 5];

/** The remaining time stands out for the last five days. */
const LAST_DAYS = 5 * 24;

export class TopBar {
  readonly root: HTMLElement;
  private readonly me: HTMLElement;
  private readonly clock: HTMLElement;
  private readonly remaining: HTMLElement;
  private readonly score: HTMLElement;
  private readonly surrender: HTMLButtonElement;
  private readonly economy: HTMLElement;
  private readonly stockpile: HTMLElement;
  private readonly made: HTMLElement;
  private readonly spent: HTMLElement;
  private readonly standing: HTMLButtonElement;
  private readonly pause: HTMLButtonElement;
  private readonly speeds: HTMLButtonElement[];
  private readonly players: HTMLElement;
  private readonly conn: HTMLElement;
  private shown: unknown = null; // the status object the player list was built from

  constructor(parent: HTMLElement, actions: TopBarActions) {
    this.root = el("header", "topbar", parent);
    el("span", "brand", this.root, S.appTitle);
    this.me = el("span", "me", this.root);
    this.clock = el("span", "clock", this.root);
    const remaining = el("span", "remaining", this.root);
    remaining.title = S.remainingHint;
    el("span", "label", remaining, S.remaining);
    this.remaining = el("span", "value", remaining);
    this.score = el("span", "score", this.root);
    this.economy = el("span", "economy", this.root);
    const item = (cls: string, label: string) => {
      const box = el("span", cls, this.economy);
      el("span", "label", box, label);
      return el("span", "value", box);
    };
    this.stockpile = item("stockpile", S.stockpile);
    this.made = item("made", S.made);
    this.spent = item("spent", S.spent);
    this.standing = el("button", "standing", this.root);
    this.standing.type = "button";
    el("span", "label", this.standing, S.nations.chip);
    el("span", "value", this.standing);
    this.standing.addEventListener("click", () => actions.nations());

    const controls = el("div", "controls", this.root);
    this.pause = el("button", "pause", controls);
    this.pause.type = "button";
    this.pause.addEventListener("click", () => actions.setPause(this.pause.dataset.paused !== "true"));
    const speed = el("div", "speeds", controls);
    speed.setAttribute("role", "group");
    speed.setAttribute("aria-label", S.speed);
    el("span", "label", speed, S.speed);
    this.speeds = SPEEDS.map((n) => {
      const b = el("button", "speed", speed, String(n));
      b.type = "button";
      b.addEventListener("click", () => actions.setSpeed(n));
      return b;
    });

    this.players = el("div", "players", this.root);
    this.conn = el("span", "conn", this.root);
    this.surrender = el("button", "surrender", this.root, S.surrender);
    this.surrender.type = "button";
    this.surrender.title = S.surrenderHint;
    this.surrender.addEventListener("click", () => actions.surrender());
    const leave = el("button", "leave", this.root, S.leave);
    leave.type = "button";
    leave.addEventListener("click", () => actions.leave());
    // Mouse clicks do not move the focus here, so Space keeps meaning "pause" afterwards.
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
  }

  /** What the running factories of every side make, the player's own first. */
  private showScore(store: Store, hint: string) {
    const { scores, static: st, factionId } = store;
    this.score.hidden = !scores.length || !st;
    if (this.score.hidden) return;
    const texts = amounts(scores);
    const all = st!.factions.map((f, i) => ({ ...f, text: texts[i], score: scores[i] }))
      .sort((a, b) => Number(b.id === factionId) - Number(a.id === factionId) || b.score - a.score);
    // Where many play, the own and the two that make the most: the others would take a second row.
    const sides = all.slice(0, 3);
    const best = Math.max(...scores);
    // What stands still shows beside the own score: it is what the player can do something about.
    const { potential } = store.books;
    const idle = all[0]?.id === factionId && potential >= all[0].score + 1 ? S.scoreOf(whole(potential)) : "";
    const key = sides.map((s) => s.id + s.text).join() + idle;
    const title = S.scoreHint(all.map((s) => `${s.name || s.key} ${s.text}`).join(", "), hint);
    if (title !== this.score.title) this.score.title = title;
    if (key === this.score.dataset.key) return;
    this.score.dataset.key = key;
    this.score.replaceChildren();
    el("span", "label", this.score, S.made);
    sides.forEach((side, i) => {
      if (i) el("span", "versus", this.score, ":");
      const value = el("span", "value", this.score, side.text);
      value.style.borderColor = factionColor(side.id);
      value.classList.toggle("leads", side.score === best);
      if (!i && idle) el("span", "idle", this.score, idle);
    });
  }

  /** How much of its factories the player's nation has left, where losing them ends it. */
  private showStanding(store: Store) {
    const mine = store.joined ? standings(store).find((s) => s.id === store.factionId) : undefined;
    this.standing.hidden = !mine; // after a defeat it still opens the list of the others
    if (!mine) return;
    const share = mine.fallen ? "—" : percent(mine.share);
    const value = this.standing.querySelector(".value")!;
    if (value.textContent !== share) value.textContent = share;
    this.standing.classList.toggle("near", mine.near && !mine.fallen);
    const title = mine.fallen ? S.nations.title : S.nations.chipHint(share, percent(store.static!.surrenderBelow), mine.left);
    if (this.standing.title !== title) this.standing.title = title;
  }

  /** Whether the nations are shown. */
  pressed(open: boolean) {
    this.standing.setAttribute("aria-pressed", String(open));
  }

  update(store: Store, conn: ConnState, surrendered: boolean) {
    const st = store.static;
    const status = store.status;
    const mine = st?.faction(store.factionId);
    this.me.replaceChildren();
    if (mine) {
      swatch(factionColor(mine.id), this.me);
      el("span", "", this.me, mine.name || mine.key);
      this.me.title = mine.name || mine.key;
    }

    const tick = store.tick >= 0 ? store.tick : (status?.tick ?? 0);
    this.clock.textContent = clock(tick);
    const limit = st?.timeLimit ?? 0;
    const ended = status?.phase === MatchPhase.ENDED;
    this.remaining.parentElement!.hidden = !limit && !ended;
    this.remaining.textContent = ended ? S.ended : span(limit - tick);
    this.remaining.classList.toggle("short", !ended && limit - tick <= LAST_DAYS);

    // The own faction's products, once joined.
    this.economy.hidden = !store.joined;
    const { stock, storage } = store.stockpile();
    const { potential, made, repaired, built, mustered, wasted } = store.books;
    const elsewhere = store.provinces.reduce((n, p) => n + (p.own && p.hub <= 0 ? p.own.stock : 0), 0);
    this.stockpile.textContent = whole(stock + elsewhere);
    this.stockpile.parentElement!.title = S.stockpileHint(whole(stock), whole(storage), whole(elsewhere));
    this.stockpile.classList.toggle("dry", runDry(store));
    this.made.textContent = S.madeOf(whole(made), whole(potential));
    this.made.classList.toggle("wasting", wasted >= 1);
    const hint = S.madeHint(whole(potential), whole(wasted));
    this.made.parentElement!.title = hint;
    // Where the output decides, it stands by the time that is left instead.
    this.made.parentElement!.hidden = store.scores.length > 0;
    this.showScore(store, hint);
    this.spent.textContent = S.perTick("−", whole(repaired + built + mustered));
    this.spent.parentElement!.title = S.spentHint(whole(repaired), whole(built), whole(mustered));

    this.showStanding(store);

    const running = status?.phase === MatchPhase.RUNNING;
    const out = status?.defeats.some((d) => d.factionId === store.factionId);
    this.surrender.hidden = !running || !!out;
    this.surrender.disabled = conn !== "open" || surrendered;
    const paused = !!status?.paused;
    this.pause.dataset.paused = String(paused);
    this.pause.textContent = paused ? S.resume : S.pause;
    this.pause.disabled = !running || conn !== "open";
    this.pause.classList.toggle("active", paused && running);
    this.clock.classList.toggle("paused", paused && running);
    this.clock.title = paused && running ? S.paused : "";

    const host = store.isHost;
    for (const [i, b] of this.speeds.entries()) {
      b.disabled = !host || conn !== "open";
      b.title = host ? `${S.speed} ${i + 1}` : S.speedHostOnly;
      b.classList.toggle("active", status?.speed === i + 1);
      b.setAttribute("aria-pressed", String(status?.speed === i + 1));
    }

    if (status !== this.shown) {
      this.shown = status;
      this.players.replaceChildren();
      el("span", "label", this.players, S.players);
      for (const p of status?.players ?? []) {
        const chip = el("span", "player", this.players);
        swatch(factionColor(p.factionId), chip);
        chip.append(p.name);
        if (p.factionId === status?.hostFaction) el("span", "tag", chip, S.host);
        if (p.factionId === store.factionId) chip.classList.add("self");
      }
      const led = status?.opponents ?? [];
      if (led.length) {
        const names = led.map((id) => store.static?.faction(id)?.name).filter((name) => name);
        const chip = el("span", "player opponents", this.players, S.opponents(led.length));
        chip.title = S.opponentsHint(names.join(", "));
      }
    }

    this.conn.className = `conn ${conn}`;
    this.conn.textContent = S.conn[conn];
    this.conn.title = S.conn[conn];
  }
}
