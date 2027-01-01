// Top bar: clock, pause, speed, players, connection.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import type { ConnState } from "../net";
import { runDry } from "../notices";
import { ending, scoreline, standings } from "../outcome";
import { factionColor } from "../render";
import type { Store } from "../store";
import { clock, S, span } from "../strings";
import { el, stateTag, swatch, whole } from "./dom";
import { kept, percent } from "./nations";

export interface TopBarActions {
  setPause(paused: boolean): void;
  setSpeed(speed: number): void;
  surrender(): void;
  /** The host opens a new match. */
  renew(): void;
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
  private readonly remainingLabel: HTMLElement;
  private readonly remaining: HTMLElement;
  private readonly score: HTMLElement;
  private readonly surrender: HTMLButtonElement;
  private readonly renew: HTMLButtonElement;
  private readonly leave: HTMLButtonElement;
  /** What the place of `renew` was found for. */
  private placed = "";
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
    this.remainingLabel = el("span", "label", remaining);
    this.remaining = el("span", "value", remaining);
    this.remaining.dataset.room = span(99 * 24 + 23);
    this.score = el("span", "score", this.root);
    this.economy = el("span", "economy", this.root);
    const item = (cls: string, label: string) => {
      const box = el("span", cls, this.economy);
      el("span", "label", box, label);
      return el("span", "value", box);
    };
    this.stockpile = item("stockpile", S.stockpile);
    this.made = item("made", S.made);
    const spent = item("spent", S.spent);
    this.spent = el("span", "", spent);
    el("span", "unit", spent, S.anHour);
    this.standing = el("button", "standing", this.root);
    this.standing.type = "button";
    el("span", "label", this.standing, S.nations.chip);
    el("span", "value", this.standing).dataset.room = "100%";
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
    this.renew = el("button", "renew", this.root, S.renew);
    this.renew.type = "button";
    this.renew.title = S.renewHint;
    this.renew.addEventListener("click", () => actions.renew());
    this.surrender = el("button", "surrender", this.root, S.surrender);
    this.surrender.type = "button";
    this.surrender.title = S.surrenderHint;
    this.surrender.addEventListener("click", () => actions.surrender());
    this.leave = el("button", "leave", this.root, S.leave);
    this.leave.type = "button";
    this.leave.addEventListener("click", () => actions.leave());
    new ResizeObserver(() => this.place()).observe(this.root);
    // Mouse clicks do not move the focus here, so Space keeps meaning "pause" afterwards.
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
  }

  /**
   * "New match" stands beside "surrender" and "leave", and moves neither of them, however the bar wraps: to their left if
   * the line has room, and behind them if it has none. That is found again with another width of the window or other people
   * only: the numbers have room of their own (style.css), and move nothing as they change.
   */
  place() {
    if (this.renew.hidden) return;
    const shown = [...this.root.children].map((e) => Number(!(e as HTMLElement).hidden)).join("");
    const found = [this.root.clientWidth, this.players.offsetWidth, this.conn.offsetWidth, shown].join(" ");
    if (found === this.placed) return;
    this.placed = found;
    const at = () => [this.surrender, this.leave].map((e) => `${e.offsetLeft} ${e.offsetTop}`).join(" ");
    this.renew.classList.remove("last");
    const beside = at();
    this.renew.style.display = "none";
    const alone = at();
    this.renew.style.display = "";
    this.renew.classList.toggle("last", beside !== alone);
  }

  /** What the factories of every side make, the player's own first. */
  private showScore(store: Store, hint: string) {
    const { scores, static: st } = store;
    this.score.hidden = !scores.length || !st;
    if (this.score.hidden) return;
    const { sides, all } = scoreline(store);
    const best = Math.max(...scores);
    const name = (id: number) => st!.faction(id)?.name || st!.faction(id)?.key || "?";
    const key = sides.map((s) => s.id + s.text).join();
    const title = S.scoreHint(all.map((s) => `${name(s.id)} ${s.text}`).join(", "), hint);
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
    });
  }

  /** How much of its factories the player's nation has left, where losing them ends it. */
  private showStanding(store: Store) {
    const mine = store.joined ? standings(store).find((s) => s.id === store.factionId) : undefined;
    this.standing.hidden = !mine; // after a defeat it still opens the list of the others
    if (!mine) return;
    const share = mine.fallen ? "—" : kept(mine.share);
    const value = this.standing.querySelector(".value")!;
    if (value.textContent !== share) value.textContent = share;
    this.standing.classList.toggle("near", mine.near && !mine.fallen);
    const title = mine.fallen ? S.nations.title : S.nations.chipHint(mine.share > 1000 ? null : share, percent(store.static!.surrenderBelow), mine.left);
    if (this.standing.title !== title) this.standing.title = title;
  }

  /** Whether the nations are shown. */
  pressed(open: boolean) {
    this.standing.setAttribute("aria-pressed", String(open));
  }

  /** `played`: the player took part in the match. */
  update(store: Store, conn: ConnState, surrendered: boolean, played: boolean) {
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
    const limit = store.timeLimit;
    const ended = status?.phase === MatchPhase.ENDED;
    this.remaining.parentElement!.hidden = !limit && !ended;
    this.remaining.parentElement!.title = ended ? "" : S.remainingHint;
    this.remainingLabel.textContent = ended ? S.ended : S.remaining;
    this.remaining.textContent = ended ? (played ? whyEnded(store) : "") : span(limit - tick);
    this.remaining.classList.toggle("short", !ended && limit - tick <= LAST_DAYS);

    // The own faction's products, once joined. The whole map comes without them.
    this.economy.hidden = !store.joined || store.whole;
    const { stock, storage } = store.stockpile();
    const { potential, made, repaired, built, mustered, wasted } = store.books;
    const elsewhere = store.provinces.reduce((n, p) => n + (p.own && p.hub <= 0 ? p.own.stock : 0), 0);
    this.stockpile.textContent = whole(stock + elsewhere);
    this.stockpile.parentElement!.title = S.stockpileHint(whole(stock), whole(storage), whole(elsewhere));
    this.stockpile.classList.toggle("dry", runDry(store)); // as the news of it has it: what the hubs hold
    this.made.textContent = S.madeOf(whole(made), whole(potential));
    this.made.classList.toggle("wasting", wasted >= 1);
    const hint = S.madeHint(whole(made), whole(potential), whole(wasted));
    this.made.parentElement!.title = hint;
    // Where the output decides, it stands by the time that is left instead.
    this.made.parentElement!.hidden = store.scores.length > 0;
    this.showScore(store, hint);
    this.spent.textContent = S.spentNow(whole(repaired + built + mustered));
    this.spent.parentElement!.parentElement!.title = S.spentHint(whole(repaired), whole(built), whole(mustered));

    this.showStanding(store);

    const running = status?.phase === MatchPhase.RUNNING;
    const out = status?.defeats.some((d) => d.factionId === store.factionId);
    this.surrender.hidden = !running || !!out;
    this.renew.hidden = !running || !store.isHost;
    this.renew.disabled = conn !== "open";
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
        const nation = store.static?.faction(p.factionId);
        chip.title = nation?.name || nation?.key || "";
        if (status!.players.length > 1) stateTag(p, chip);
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
    this.place();
  }
}

function whyEnded({ status, static: st }: Store): string {
  const how = status && ending(status);
  if (!how) return "";
  const winner = st?.faction(status.result!.winner);
  return how === "last" ? S.endedBy.last(winner?.name || winner?.key || "?") : S.endedBy[how];
}
