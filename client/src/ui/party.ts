// What a nation that several lead together has on the screen and one that is led alone has not (docs/party-plan.md): who leads
// what, a list to give it to another of them, and the rows that wait for an answer.

import { isNothing, type Handed, type Partner } from "../charge";
import { MatchPhase } from "../gen/sandtable/v1/sandtable_pb";
import { splitOff } from "../fleets";
import type { Division, Store } from "../store";
import { S } from "../strings";
import { el, setText } from "./dom";

/** The choice shown while what is picked is led by several. */
const MIXED = "mixed";

/** So long, in ms, a press goes through a row that has just come up or moved: it was meant for what was there. */
const FRESH_MS = 500;

/** What it says under the list while a crossing would end by giving away what `goes` picks. */
export function splitNote(store: Store, goes: (d: Division) => boolean): string {
  const n = store.charge ? splitOff(store, goes) : 0;
  return n ? S.charge.splitsEscort(n) : "";
}

/** Who leads something, and a list to give it to somebody else. It stays in place while ticks arrive, and an open list stays open. */
export class HolderList {
  readonly root: HTMLLabelElement;
  private readonly select: HTMLSelectElement;
  private readonly note: HTMLElement;

  constructor(parent: HTMLElement) {
    this.root = el("label", "holder", parent);
    this.root.hidden = true;
    el("span", "", this.root, S.charge.holder);
    this.select = el("select", "", this.root);
    this.select.setAttribute("aria-label", S.charge.holder);
    this.note = el("span", "holder-note", this.root);
  }

  /** `holders`: of all that is picked, null for what is the player's own. Hidden where the player leads alone, and without any. `note`: what giving it away would end. */
  update(store: Store, holders: readonly (Partner | null)[], give: (seat: number) => void, note = "") {
    const { charge } = store;
    this.root.hidden = !charge || !holders.length;
    if (!charge || this.root.hidden) return;
    setText(this.note, note);
    const now = new Set(holders.map((h) => h?.seat ?? charge.me));
    const items: [string, string][] = charge.seats.map((p) => [String(p.seat), S.charge.seat(p.name, p.seat === charge.me, p.present)]);
    if (now.size > 1) items.unshift([MIXED, S.charge.mixed]);
    // Nothing can be given to who is away (Room::hand_over): what they have stands.
    const away = new Set(charge.seats.filter((p) => !p.present).map((p) => String(p.seat)));
    const key = JSON.stringify(items);
    if (key !== this.select.dataset.items) {
      this.select.dataset.items = key;
      this.select.replaceChildren();
      for (const [value, text] of items) {
        const option = el("option", "", this.select, text);
        option.value = value;
        option.disabled = away.has(value);
      }
      if (now.size > 1) this.select.options[0].disabled = true;
    }
    this.select.value = now.size > 1 ? MIXED : String([...now][0]);
    // What somebody else has only one of them deals out.
    this.select.disabled = charge.actingPersonnel !== charge.me && holders.some((h) => h !== null);
    this.select.title = this.select.disabled ? S.charge.holderFixed : S.charge.holderHint;
    this.select.onchange = () => {
      const seat = Number(this.select.value);
      this.select.blur(); // the keys belong to the map again
      if (seat) give(seat);
    };
  }
}

export interface PartyActions {
  /** Let somebody in who asks to lead the nation too, or not. */
  answer(request: number, accept: boolean): void;
  handOver(what: Handed, seat: number): void;
}

/** Those who ask to come in, what somebody left behind who is away, and who has nothing to lead. */
export class PartyRows {
  readonly root: HTMLElement;
  private readonly rows = new Map<string, HTMLElement>();

  constructor(parent: HTMLElement, private readonly actions: PartyActions) {
    this.root = el("div", "party-rows", parent);
    this.root.setAttribute("role", "status");
    this.root.hidden = true;
  }

  update(store: Store) {
    const rows = rowsOf(store);
    this.root.hidden = !rows.length;
    // A row that is there stays as it is, and a new one goes under it: a press on its button may be under way.
    const keys = new Map(rows.map((r) => [JSON.stringify([r.key, r.text]), r]));
    let moved = false;
    for (const [key, row] of this.rows) {
      if (keys.has(key)) {
        if (moved) fresh(row); // or the second press of a double click answers the next one
        continue;
      }
      row.remove();
      this.rows.delete(key);
      moved = true;
    }
    for (const [key, { text, buttons }] of keys) {
      if (this.rows.has(key)) continue;
      const row = el("div", "party-row", this.root);
      this.rows.set(key, row);
      fresh(row);
      el("span", "", row, text);
      for (const { label, primary, act } of buttons) {
        const b = el("button", primary ? "primary" : "", row);
        b.type = "button";
        setText(b, label);
        b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
        b.addEventListener("click", () => act(this.actions));
      }
    }
  }
}

function fresh(row: HTMLElement) {
  const since = String(performance.now());
  row.dataset.fresh = since;
  setTimeout(() => {
    if (row.dataset.fresh === since) delete row.dataset.fresh;
  }, FRESH_MS);
}

interface PartyRow {
  key: string;
  text: string;
  buttons: { label: string; primary?: boolean; act: (actions: PartyActions) => void }[];
}

/** The rows for this player. Of what somebody has who is away it is told only to who can take it over. */
export function rowsOf(store: Store): PartyRow[] {
  const { charge, requests, status, static: st } = store;
  const running = status?.phase === MatchPhase.RUNNING;
  if (!running && status?.phase !== MatchPhase.LOBBY) return [];
  const nation = st?.faction(store.factionId);
  // By the name alone: whoever gives the name of one who is away gets that seat, and it may be somebody else.
  const seatOf = (name: string) => charge?.others.find((p) => !p.present && name && p.name === name);
  const claims = (name: string) => {
    const seat = seatOf(name);
    return seat && charge && S.charge.returns(name, !isNothing(charge.allOf(seat.seat)));
  };
  // The seat that somebody new gets is that of who is away, if there is one (Room::free_seat). In a match that runs it is not given
  // while anything is left to them.
  const given = charge?.others.find((p) => !p.present && p.name && (!running || isNothing(charge.allOf(p.seat))));
  const asks = (name: string) => {
    const place = nation?.name || nation?.key || "?";
    return given ? S.charge.asksForSeat(name, place, given.name) : S.charge.asks(name, place);
  };
  const rows = requests.map(({ request, name }): PartyRow => ({
    key: `request ${request}`, text: claims(name) ?? asks(name),
    buttons: [
      { label: seatOf(name) ? S.charge.giveBack : S.charge.accept, primary: true, act: (actions) => actions.answer(request, true) },
      { label: S.charge.refuse, act: (actions) => actions.answer(request, false) },
    ],
  }));
  if (!charge || !running || store.whole || status.defeats.some((d) => d.factionId === store.factionId)) return rows;
  const deals = charge.actingPersonnel === charge.me;
  const dealer = charge.partner(charge.actingPersonnel);
  if (isNothing(charge.allOf(charge.me))) rows.push({ key: "nothing", text: S.charge.nothing(deals ? "" : (dealer?.name ?? "")), buttons: [] });
  for (const { seat, name, present } of deals ? charge.others : []) {
    // Taking over stands apart from the answer to one who wants that very seat.
    if (requests.some((r) => seatOf(r.name)?.seat === seat)) continue;
    const all = charge.allOf(seat);
    if (present === isNothing(all)) rows.push(present
      ? { key: `idle ${seat}`, text: S.charge.idle(name), buttons: [] }
      : { key: `away ${seat}`, text: S.charge.away(name), buttons: [{ label: S.charge.takeOver(name), primary: true, act: (actions) => actions.handOver(all, charge.me) }] });
  }
  return rows;
}
