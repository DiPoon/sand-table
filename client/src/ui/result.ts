// What a match came to: who won and why, what each side made and lost, and
// the host's button for the next one. Also tells a player who is out while
// the others play on.

import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { fallStory, fallText, amounts, verdict as verdictOf } from "../outcome";
import { factionColor } from "../render";
import type { Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

export class ResultCard {
  readonly root: HTMLElement;
  private readonly title: HTMLElement;
  private readonly body: HTMLElement;
  private readonly again: HTMLButtonElement;
  private readonly waiting: HTMLElement;
  private readonly fold: HTMLButtonElement;
  private shown: unknown = null; // the status the card was made from
  private over = false;

  constructor(parent: HTMLElement, again: () => void) {
    this.root = el("section", "result", parent);
    this.root.hidden = true;
    this.title = el("h2", "", this.root);
    this.body = el("div", "result-body", this.root);
    this.waiting = el("p", "muted", this.root, S.end.waiting);
    const row = el("div", "result-buttons", this.root);
    this.fold = el("button", "", row);
    this.again = el("button", "primary", row, S.end.again);
    this.again.title = S.end.againHint;
    this.fold.type = this.again.type = "button";
    this.again.onclick = again;
    this.fold.onclick = () => this.open(!!this.body.hidden);
    this.open(true);
    row.addEventListener("pointerdown", (e) => e.preventDefault()); // keep the keys for the map
  }

  private open(open: boolean) {
    this.body.hidden = !open;
    this.fold.textContent = open ? S.end.fold : S.end.unfold;
  }

  update(store: Store) {
    const { status } = store;
    const st = store.static;
    const out = status?.defeats.find((d) => d.factionId === store.factionId);
    const ended = status?.phase === MatchPhase.ENDED;
    if (!status || !st || !(ended || out)) {
      this.root.hidden = true;
      this.shown = null;
      return;
    }
    this.root.hidden = false;
    this.again.hidden = !ended || !store.isHost;
    this.waiting.hidden = !ended || store.isHost;
    if (status === this.shown) return;
    // Folded away by a player who was out early, it opens again for the result.
    if (!this.shown || ended !== this.over) this.open(true);
    this.over = ended;
    this.shown = status;
    const { result } = status;
    const name = (id: number) => st.faction(id)?.name || st.faction(id)?.key || "?";
    const verdict = verdictOf(status, store.factionId);
    this.title.textContent = S.end[verdict];
    this.root.dataset.verdict = verdict;
    this.body.replaceChildren();
    const fell = new Map(status.defeats.map((d) => [d.factionId, d]));
    const standing = st.factions.length - fell.size;
    const why = !result ? S.end.playOn
      : standing === 0 ? S.end.nobody
      : standing === 1 && result.winner ? S.end.last(name(result.winner))
      : !result.winner ? S.end.timeDraw : fell.size ? S.end.timeLeft : S.end.time;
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
      el("td", "number", tr, fall && standing > 0 ? "—" : S.perTick("", output[i]));
      el("td", "number", tr, String(f.lost));
    }
  }
}
