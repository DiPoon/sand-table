// The window of who leads what, in a nation that three or more lead together (docs/party-plan.md section 8.3): each of them with
// what they have, who commands and who deals things out, and for that one the lists to do it with.

import { type Handed, isNothing } from "../charge";
import { hostOf } from "../people";
import type { Army, Store } from "../store";
import { S } from "../strings";
import { el, setText, stateTag } from "./dom";
import { HolderList, splitNote } from "./party";

export interface CrewActions {
  handOver(what: Handed, seat: number): void;
  /** Name somebody to deal things out, or nobody with 0. */
  appoint(seat: number): void;
  remove(seat: number): void;
  show(corps: Army): void;
}

/** One who leads the nation with the player, or the player. */
interface Person {
  root: HTMLElement;
  name: HTMLElement;
  /** What the tags beside the name were made of. */
  said: string;
  note: HTMLElement;
  appoint: HTMLButtonElement;
  dismiss: HTMLButtonElement;
  take: HTMLButtonElement;
  remove: HTMLButtonElement;
  things: HTMLElement;
}

/** A corps, all that is in none, or production: it stays the same element when it goes to somebody else. */
interface Thing {
  row: HTMLElement;
  name: HTMLButtonElement;
  list: HolderList;
}

export class CrewWindow {
  readonly root: HTMLElement;
  private readonly head: HTMLElement;
  private readonly list: HTMLElement;
  private readonly people = new Map<number, Person>();
  private readonly things = new Map<string, Thing>();
  /** What was shown last. */
  private store: Store | null = null;

  /** `opened` makes room for it. */
  constructor(parent: HTMLElement, private readonly actions: CrewActions, private readonly opened: () => void) {
    this.root = el("section", "crew", parent);
    this.root.setAttribute("aria-label", S.crew.title);
    this.root.hidden = true;
    const bar = el("header", "", this.root);
    el("h2", "", bar, S.crew.title);
    const close = el("button", "close", bar, "×");
    close.type = "button";
    close.title = S.crew.close;
    close.setAttribute("aria-label", S.crew.close);
    close.addEventListener("click", () => this.open(false));
    this.head = el("p", "muted", this.root);
    this.list = el("div", "crew-list", this.root);
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault(); // keep Space for pausing
    });
  }

  open(open: boolean) {
    this.root.hidden = !open;
    if (open) this.opened();
  }

  update(store: Store) {
    const { charge, status } = store;
    if (!charge || !status) this.open(false);
    if (!charge || !status || this.root.hidden) return;
    this.store = store;
    const deals = charge.actingPersonnel === charge.me;
    const idle = charge.seats.filter((p) => p.present && isNothing(charge.allOf(p.seat))).map((p) => p.name);
    setText(this.head, [
      deals ? S.crew.youDeal : S.crew.deals(charge.partner(charge.actingPersonnel)?.name ?? "?"),
      idle.length ? S.crew.idle(idle) : "",
    ].filter(Boolean).join(" "));

    const shown = new Set<string>();
    const rows = charge.seats.map((partner) => {
      const { seat, name, present } = partner;
      const all = charge.allOf(seat);
      const person = this.person(seat);
      this.tag(person, store, seat, name);
      const mine = seat === charge.me;
      const commands = charge.actingCommander === charge.me;
      setText(person.note, present ? (isNothing(all) ? S.crew.nothing : "") : S.crew.away(isNothing(all)));
      person.appoint.hidden = !commands || mine || !present || charge.officer === seat;
      person.dismiss.hidden = !commands || charge.officer !== seat;
      person.take.hidden = !deals || mine || isNothing(all);
      person.remove.hidden = !deals || present || seat === charge.commander;
      const things: HTMLElement[] = [];
      const show = (key: string, text: string, what: Handed, note: string, corps?: Army) => {
        shown.add(key);
        const thing = this.thing(key);
        setText(thing.name, text);
        thing.name.disabled = !corps;
        thing.name.onclick = () => corps && this.actions.show(corps);
        thing.list.update(store, [mine ? null : partner], (to) => this.actions.handOver(what, to), note);
        things.push(thing.row);
      };
      const corps = store.corps().filter((a) => all.corps.some((c) => c.id === a.id && c.founded === a.founded));
      for (const a of corps.sort((a, b) => store.corpsNumber(a.id) - store.corpsNumber(b.id))) {
        show(`corps ${a.id}.${a.founded}`, a.name, { corps: [{ id: a.id, founded: a.founded }], divisions: [], works: false }, splitNote(store, (d) => d.army === a.id), a);
      }
      const { divisions } = all;
      if (divisions.length) show(`loose ${seat}`, S.crew.loose(divisions.length), { corps: [], divisions, works: false }, splitNote(store, (d) => divisions.includes(d.id)));
      if (all.works) show("works", S.charge.production, { corps: [], divisions: [], works: true }, "");
      fill(person.things, things);
      return person.root;
    });
    fill(this.list, rows);
    for (const key of this.things.keys()) if (!shown.has(key)) this.things.delete(key);
    for (const seat of this.people.keys()) if (!charge.partner(seat)) this.people.delete(seat);
  }

  private tag(person: Person, store: Store, seat: number, name: string) {
    const { charge, status } = store;
    const player = status!.players.find((p) => p.factionId === store.factionId && p.seat === seat);
    const host = hostOf(status!);
    const roles = [
      seat === charge!.me && S.you,
      seat === charge!.commander && S.crew.commander,
      seat === charge!.actingCommander && seat !== charge!.commander && S.crew.acting,
      seat === charge!.officer && S.crew.officer,
      !!host && host === player && S.host,
    ].filter((role) => role !== false);
    const said = JSON.stringify([name, roles, player?.absence, player?.reading, !player]);
    if (said === person.said) return;
    person.said = said;
    person.name.replaceChildren(name);
    for (const role of roles) el("span", "tag", person.name, role);
    if (player) stateTag(player, person.name, true);
    else el("span", "tag absent", person.name, S.people.gone); // they left of their own will
  }

  private person(seat: number): Person {
    const old = this.people.get(seat);
    if (old) return old;
    const root = el("section", "crew-person");
    root.dataset.seat = String(seat);
    const name = el("h3", "", root);
    const note = el("p", "muted", root);
    const things = el("div", "crew-things", root);
    const buttons = el("div", "crew-buttons", root);
    const button = (text: string, hint: string, act: () => void) => {
      const b = el("button", "", buttons, text);
      b.type = "button";
      b.title = hint;
      b.addEventListener("click", act);
      return b;
    };
    const person = {
      root, name, note, things, said: "",
      appoint: button(S.crew.appoint, S.crew.appointHint, () => this.actions.appoint(seat)),
      dismiss: button(S.crew.dismiss, S.crew.dismissHint, () => this.actions.appoint(0)),
      take: button(S.crew.take, S.crew.takeHint, () => this.takeAll(seat)),
      remove: button(S.crew.remove, S.crew.removeHint, () => this.actions.remove(seat)),
    };
    this.people.set(seat, person);
    return person;
  }

  private takeAll(seat: number) {
    const charge = this.store?.charge;
    if (charge) this.actions.handOver(charge.allOf(seat), charge.me);
  }

  private thing(key: string): Thing {
    const old = this.things.get(key);
    if (old) return old;
    const row = el("div", "crew-thing");
    const name = el("button", "link", row);
    name.type = "button";
    const thing = { row, name, list: new HolderList(row) };
    this.things.set(key, thing);
    return thing;
  }
}

/** Puts these in it, in this order. What is there already is not touched: a list may be open, or a press under way. */
function fill(parent: HTMLElement, children: HTMLElement[]) {
  if (children.length !== parent.children.length || children.some((child, i) => parent.children[i] !== child)) parent.replaceChildren(...children);
}
