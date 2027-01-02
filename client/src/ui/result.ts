// What a match came to: who won and why, what each side made and lost, and
// the host's button for the next one. Also tells a player who is out while
// the others play on. When the host opens the next match the card of the others
// stays until each of them closes it.

import { DefeatCause, MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { amounts, ending, endText, fallStory, fallText, verdict as verdictOf } from "../outcome";
import { factionColor } from "../render";
import type { StaticInfo, Status, Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

export class ResultCard {
  readonly root: HTMLElement;
  private readonly title: HTMLElement;
  private readonly body: HTMLElement;
  private readonly again: HTMLButtonElement;
  private readonly watch: HTMLButtonElement;
  private readonly waiting: HTMLElement;
  private readonly fold: HTMLButtonElement;
  /** Says that the next match is open, above the result of the last one. */
  private readonly next: HTMLElement;
  private readonly close: HTMLButtonElement;
  /** To the host: somebody could join if they opened another match. */
  private readonly newcomer: HTMLElement;
  /** The result still shown while the store is at another match already. */
  private last: { matchKey: string; status: Status; st: StaticInfo; factionId: number } | null = null;
  /** The match this player ended with the button: its card goes at once. */
  private left = "";
  private shown: unknown = null; // the status the card was made from
  private over = false;
  /** The match in which the nation was last seen to go on, and who gave it up of those who lead it with the player. */
  private stood = "";
  private gaveUp = { matchKey: "", name: "" };
  /** The map behind it shows everything now: the card must not lie over it. */
  private whole = false;

  /** `closed`: the player is done with the result of a match that another has followed. */
  constructor(parent: HTMLElement, again: () => void, watch: () => void, private readonly closed: () => void) {
    this.root = el("section", "result", parent);
    this.root.hidden = true;
    this.next = el("p", "next-match", this.root);
    this.next.setAttribute("role", "status");
    this.title = el("h2", "", this.root);
    this.body = el("div", "result-body", this.root);
    this.waiting = el("p", "muted", this.root, S.end.waiting);
    const row = el("div", "result-buttons", this.root);
    this.fold = el("button", "", row);
    this.watch = el("button", "watch", row, S.replay.open);
    this.watch.title = S.replay.openHint;
    this.watch.onclick = watch;
    this.again = el("button", "primary", row, S.end.again);
    this.again.title = S.end.againHint;
    this.close = el("button", "go-on", row);
    // Under the buttons: it comes and goes, and they must not move.
    this.newcomer = el("p", "newcomer", this.root, S.end.newcomer);
    this.newcomer.setAttribute("role", "status");
    this.fold.type = this.watch.type = this.again.type = this.close.type = "button";
    this.again.onclick = () => {
      this.left = this.last?.matchKey ?? "";
      again();
    };
    this.close.onclick = () => {
      this.last = null;
      this.closed();
    };
    this.fold.onclick = () => this.open(!!this.body.hidden);
    this.open(true);
    row.addEventListener("pointerdown", (e) => e.preventDefault()); // keep the keys for the map
  }

  private open(open: boolean) {
    this.body.hidden = !open;
    this.root.classList.toggle("folded", !open);
    this.fold.textContent = open ? S.end.fold : S.end.unfold;
  }

  /** Whether it shows the result of a match that another has followed. */
  get behind(): boolean {
    return !this.next.hidden;
  }

  /** Only one of them can give the nation up, and who that is may change later: it is taken down as it happens. */
  private watchSurrender({ status, factionId, matchKey, charge }: Store) {
    if (!status?.defeats.some((d) => d.factionId === factionId)) {
      if (status?.phase === MatchPhase.RUNNING) this.stood = matchKey;
    } else if (this.stood === matchKey) {
      this.stood = "";
      const by = charge && charge.actingCommander !== charge.me ? charge.partner(charge.actingCommander) : undefined;
      this.gaveUp = { matchKey, name: by?.name ?? "" };
    }
  }

  /** `mine`: the player took part in the match of the store. What others did is nothing to show. */
  update(store: Store, mine: boolean) {
    const now = store.status;
    if (now?.phase === MatchPhase.ENDED && store.static && mine) {
      this.last = { matchKey: store.matchKey, status: now, st: store.static, factionId: store.factionId };
    }
    if (this.last && (this.last.matchKey === this.left || this.last.factionId !== store.factionId)) this.last = null;
    const past = this.last && this.last.matchKey !== store.matchKey ? this.last : null;
    const status = past ? past.status : now;
    const st = past ? past.st : store.static;
    const out = status?.defeats.find((d) => d.factionId === store.factionId);
    const ended = status?.phase === MatchPhase.ENDED;
    this.watchSurrender(store);
    this.next.hidden = this.close.hidden = !past;
    if (!status || !st || (ended ? !mine && !past : !out)) {
      this.root.hidden = true;
      this.shown = null;
      return;
    }
    const begun = now?.phase !== MatchPhase.LOBBY;
    this.next.textContent = begun ? S.end.nextBegun : S.end.nextOpen;
    this.close.textContent = begun ? S.end.toMatch : S.end.toLobby;
    this.root.hidden = false;
    this.fold.hidden = !!past;
    this.watch.hidden = !!past || !ended; // who fell early waits for the others
    this.again.hidden = !!past || !ended || !store.isHost;
    this.waiting.hidden = !!past || !ended || store.isHost;
    this.newcomer.hidden = this.again.hidden || !now?.newcomer;
    if (past && this.body.hidden) this.open(true);
    if (store.whole && !this.whole && !ended) this.open(false);
    this.whole = store.whole;
    if (status === this.shown) return;
    // Folded away by a player who was out early, it opens again for the result.
    if (!this.shown || ended !== this.over) this.open(ended || !store.whole);
    this.over = ended;
    this.shown = status;
    const { result } = status;
    const name = (id: number) => st.faction(id)?.name || st.faction(id)?.key || "?";
    const verdict = verdictOf(status, store.factionId);
    this.title.textContent = S.end[verdict];
    this.root.dataset.verdict = verdict;
    this.body.replaceChildren();
    const fell = new Map(status.defeats.map((d) => [d.factionId, d]));
    const why = endText(status, name);
    if (out?.cause === DefeatCause.SURRENDERED && this.gaveUp.name && this.gaveUp.matchKey === (past ?? store).matchKey) {
      el("p", "why", this.body, S.charge.surrendered(this.gaveUp.name));
    }
    if (!result && out) el("p", "why", this.body, fallText(out, store.factionId, name));
    el("p", "why", this.body, why);
    if (!result) return;
    const table = el("table", "", this.body);
    const head = el("tr", "", el("thead", "", table));
    for (const text of [S.end.faction, S.end.output, S.end.losses]) el("th", "", head, text);
    (head.children[1] as HTMLElement).title = S.end.outputHint;
    const rows = el("tbody", "", table);
    const output = amounts(result.factions.map((f) => f.output));
    for (const [i, f] of result.factions.entries()) {
      const tr = el("tr", f.factionId === result.winner ? "winner" : "", rows);
      const who = el("td", "", tr);
      swatch(factionColor(f.factionId), who);
      who.append(name(f.factionId));
      if (f.factionId === store.factionId) el("span", "tag self", who, S.you);
      const fall = fell.get(f.factionId);
      if (fall) {
        el("span", "tag", who, S.end.defeat[fall.cause]);
        // The one that ended the match had no notice of its own: it is told here.
        el("p", "fall", who, fallStory(fall, store.factionId, name));
      }
      // Who fell before the end was not compared: a number there could be larger than the winner's.
      el("td", "number", tr, fall && ending(status) !== "nobody" ? "—" : S.perTick("", output[i]));
      el("td", "number", tr, String(f.lost));
    }
  }
}
