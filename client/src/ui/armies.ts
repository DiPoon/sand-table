// Select a corps or field army, assign missions, and edit the current or a queued order.

import { heldLands } from "../alarm";
import { nationNames } from "../area";
import { Stance } from "../gen/sandtable/v1/sandtable_pb";
import { MissionKind, ProductionProgress } from "../gen/sandtable/v1/staff_pb";
import { placeName } from "../names";
import { type ArmyCommand, type Tool, borderCells, frontSize, independent, LED_IN_FULL, MAX_WAYPOINTS, restOfCoast, startable, stoppable, unmanned } from "../ops";
import { armyColor } from "../render";
import { FLEET, fleetNumber, isFleet, MAX_FLEETS, organization, type Sorties, watchFacts, watchOf } from "../fleets";
import { type Doing, doing, listedIn } from "../roster";
import type { Army, Mission, StaticInfo, Store } from "../store";
import { directlyLed, standApart, standing } from "../standing";
import { missionName, S } from "../strings";
import { el, Press } from "./dom";
import { HolderList, splitNote } from "./party";

export interface ArmyActions {
  /** `add` is with Ctrl: pick this corps together with the others. */
  select(army: number, add: boolean): void;
  /** List the divisions that are in no corps. */
  loose(): void;
  /** Pick all warships of a fleet, or those in none (../fleets.ts). `add` is with Ctrl: together with what is picked. */
  fleet(fleet: number, add: boolean): void;
  /** Make a field army of the picked corps, or of the selected one. */
  group(): void;
  /** Dissolve the picked corps, or the selected one. */
  dissolve(): void;
  /** Take back all orders of the picked corps, or of the selected organization. */
  cancel(): void;
  /** Start or stop the operations of the picked corps, or of the selected organization. */
  run(start: boolean): void;
  tool(tool: Tool | null): void;
  edit(orderId?: bigint): void; // omit the ID to append
  brush(erase: boolean): void;
  brushSize(size: number): void;
  sector(corps: number): void;
  send(cmd: ArmyCommand): void;
  /** Select these divisions of the organization. */
  pick(divisions: number[]): void;
  /** Give corps to somebody else who leads the nation. */
  give(corps: Army[], seat: number): void;
}

interface ArmyBarState {
  selected: number;
  tool: Tool | null;
  editing: number;
  erase: boolean; // what is in hand now, with the key held down too
  size: number;
  sector: number;
  plans: Army[];
  picked: ReadonlySet<number>;
  loose: boolean; // the divisions in no corps are listed
  fleets: readonly number[]; // or these fleets
  marked: ReadonlySet<number>; // corps whose divisions are picked along with warships
  asked: readonly number[]; // the corps one of which is to be picked next, in a match that is followed along (guide.ts)
}

/** Why a corps that is to receive new divisions gets none, as long as the player does nothing about it. */
const BLOCKED: ReadonlySet<ProductionProgress> = new Set([
  ProductionProgress.NO_HUB, ProductionProgress.GATHERING, ProductionProgress.BARREN, ProductionProgress.GIVEN_UP,
]);

/** What to say of a fleet in one word: what the first of these that any of its ships does. */
const PRESSING: readonly Doing[] = ["fighting", "retreating", "blocked", "stranded", "moving", "sailing", "damaged", "recovering"];
const pressing = (all: readonly Doing[]) => PRESSING.find((what) => all.includes(what));

const DRAG_THRESHOLD = 6; // px before a press on a card becomes a drag

function button(parent: HTMLElement, cls: string, text?: string) {
  const b = el("button", cls, parent, text);
  b.type = "button";
  return b;
}

/** Numbers in a row as a span: 3, 5–6. */
function spans(numbers: readonly number[]): string {
  const out: number[][] = [];
  for (const n of numbers) {
    const last = out.at(-1);
    if (last && last[last.length - 1] === n - 1) last.push(n);
    else out.push([n]);
  }
  return out.map((s) => (s.length > 1 ? `${s[0]}–${s[s.length - 1]}` : s[0])).join(", ");
}

function property(parent: HTMLElement, cls: string, label: string) {
  const field = el("select", cls, parent);
  field.setAttribute("aria-label", label);
  field.title = label;
  return field;
}

/** Leave the native dropdown in place while game ticks arrive. */
function options(select: HTMLSelectElement, none: string, items: { id: number; name: string }[], value: number) {
  const key = items.map((a) => a.id + ":" + a.name).join(",");
  if (key !== select.dataset.items) {
    select.dataset.items = key;
    select.replaceChildren();
    el("option", "", select, none).value = "0";
    for (const { id, name } of items) el("option", "", select, name).value = String(id);
  }
  select.value = String(value);
}

/** All that a corps gets from this commander, or without one, line by line. */
function gives(st: StaticInfo, id: number): string[] {
  const stance = st.stance(id);
  const c = st.commander(id);
  return S.commanderGives(stance, st.thresholds[stance - Stance.CAUTIOUS], (c?.attackBonus ?? 0) / 10, (c?.defenseBonus ?? 0) / 10);
}

/** The same in one line, for the hint. */
const givesAll = (st: StaticInfo, id: number) => [...gives(st, id), ...(st.commander(id) ? [S.commanderShared(LED_IN_FULL)] : [])].join(" · ");

/** The commanders by kind, with what each kind gives, how many are left of it and which corps has the others. */
function commanders(select: HTMLSelectElement, st: StaticInfo, plans: readonly Army[], army: Army) {
  const seats = new Map(plans.filter((a) => a.commander && a.id !== army.id).map((a) => [a.commander, a.name]));
  const key = JSON.stringify([army.id, army.commander, [...seats]]);
  if (key !== select.dataset.items) {
    select.dataset.items = key;
    select.replaceChildren();
    el("option", "", select, S.noCommander).value = "0";
    el("option", "shared", select, S.commanderShared(LED_IN_FULL)).disabled = true;
    for (const stance of [Stance.CAUTIOUS, Stance.BALANCED, Stance.AGGRESSIVE]) {
      const kind = st.commanders.filter((c) => c.stance === stance);
      if (!kind.length) continue;
      const free = kind.filter((c) => c.id !== army.commander && !seats.has(c.id)).length;
      const group = el("optgroup", "", select);
      group.label = S.commanderKind(stance, free, kind.length);
      for (const line of gives(st, kind[0].id)) el("option", "gives", group, line).disabled = true;
      for (const c of kind) {
        const [name, corps] = [c.name || c.key, seats.get(c.id)];
        el("option", "", group, corps === undefined ? name : S.commanderTaken(name, corps)).value = String(c.id);
      }
    }
  }
  select.value = String(army.commander);
}

/** The cards that these have, and the frames around them. */
const cardsOf = (plans: Army[]) => plans.map((a) => `${a.id}:${a.parent}`).join(",");

export class ArmyBar {
  readonly root: HTMLElement;
  private readonly cards: HTMLElement;
  private readonly actionsRow: HTMLElement;
  private readonly orders: HTMLElement;
  private readonly slot: HTMLElement;
  private readonly summary: HTMLElement;
  private readonly queue: HTMLElement;
  private readonly tools = new Map<Tool, HTMLButtonElement>();
  private readonly append: HTMLButtonElement;
  private readonly attack: HTMLButtonElement;
  private readonly stop: HTMLButtonElement;
  private readonly cancel: HTMLButtonElement;
  private readonly brush: HTMLButtonElement;
  private readonly erase: HTMLButtonElement;
  private readonly size: HTMLSelectElement;
  private readonly commander: HTMLSelectElement;
  private readonly commanderOf: HTMLElement;
  private readonly holder: HolderList;
  /** What cannot be used on a corps that somebody else leads. */
  private readonly ofOwn: readonly HTMLElement[];
  private readonly runs: HTMLElement;
  private readonly parent: HTMLSelectElement;
  private readonly create: HTMLButtonElement;
  private readonly disband: HTMLButtonElement;
  private readonly dissolve: HTMLButtonElement;
  private readonly corpsTools: HTMLElement;
  private readonly favor: HTMLButtonElement;
  private readonly receive: HTMLButtonElement;
  private readonly sector: HTMLSelectElement;
  private shownArmies = "";
  /** The cards and frames by army ID. */
  private readonly boxes = new Map<number, HTMLElement>();
  /** The card of a corps ordered but not founded yet. */
  private readonly ghost: HTMLElement;
  /** The divisions in no corps, after the cards. */
  private readonly loose: HTMLElement;
  /** The cards of the corps, and those of the fleets: one row, or two while a corps is selected and its tools take the room beside. */
  private readonly rows: readonly [corps: HTMLElement, fleets: HTMLElement];
  /** One for every fleet there can be, and the last for the warships in none. */
  private readonly fleets: readonly HTMLElement[];
  private drag: { corps: number; x: number; y: number; id: number; ghost?: HTMLElement } | null = null;
  private dragged = false; // the click that ends a drag selects nothing
  private latest: Army[] = [];
  private picking = false; // several corps are picked
  /** The corps whose card is to be in view, or 0 for that of the fleet picked last. */
  private selected = 0;
  /** Its card may have moved: it is another, all of them were built anew while it was in view, or the player asked for it again. */
  private moved = false;
  private shownFleets = "";
  private shownOrders = "";
  private readonly held: Press;

  constructor(parent: HTMLElement, private readonly actions: ArmyActions, private readonly sorties: Sorties) {
    this.root = el("nav", "armybar", parent);
    this.root.setAttribute("aria-label", S.armies);
    this.root.hidden = true;
    this.held = new Press(this.root);
    this.cards = el("div", "army-cards", this.root);
    this.cards.setAttribute("role", "group");
    this.cards.setAttribute("aria-label", S.armies);
    this.ghost = el("div", "army founding");
    this.rows = [el("div", "card-row", this.cards), el("div", "card-row", this.cards)];
    // A narrower window, or tools beside them. Not when only a line comes to a card or goes: the player may have scrolled away.
    let width = 0;
    new ResizeObserver(() => {
      const now = this.cards.clientWidth;
      if (now !== width) this.show();
      width = now;
    }).observe(this.cards);
    this.loose = button(this.rows[0], "army loose");
    this.loose.dataset.army = "0";
    this.loose.title = S.roster.looseHint;
    this.loose.onclick = () => actions.loose();
    this.fleets = [...Array.from({ length: MAX_FLEETS }, (_, i) => FLEET + 1 + i), FLEET].map((fleet) => {
      const card = button(this.rows[1], "army fleet");
      card.dataset.army = String(fleet);
      card.title = fleet === FLEET ? S.roster.looseShipsHint : S.roster.fleetHint;
      card.onclick = (e) => actions.fleet(fleet, e.ctrlKey || e.metaKey);
      return card;
    });
    this.cards.addEventListener("wheel", (e) => {
      const box = this.cards.classList.contains("stacked") ? this.rows.find((r) => r.contains(e.target as Node)) : this.cards;
      if (!box || box.scrollWidth <= box.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
      e.preventDefault();
      box.scrollLeft += e.deltaMode === 1 ? e.deltaY * 16 : e.deltaY;
    }, { passive: false });

    this.actionsRow = el("div", "army-actions", this.root);
    const tools = el("div", "tools", this.actionsRow);
    tools.setAttribute("role", "group");
    tools.setAttribute("aria-label", S.tools);
    this.slot = el("strong", "slot", tools);
    for (const tool of ["front", "occupy", "destroy", "sector"] as const) {
      const b = button(tools, "tool", S.tool[tool]);
      b.dataset.tool = tool;
      b.title = S.hintTool[tool];
      if (S.toolKeys[tool]) {
        b.setAttribute("aria-keyshortcuts", S.toolKeys[tool]);
        el("kbd", "", b, S.toolKeys[tool]).setAttribute("aria-hidden", "true");
      }
      b.onclick = () => actions.tool(b.getAttribute("aria-pressed") === "true" ? null : tool);
      this.tools.set(tool, b);
    }
    this.sector = property(tools, "sector", S.sector);
    this.sector.onchange = () => actions.sector(Number(this.sector.value));
    this.brush = button(tools, "brush", S.brush);
    this.brush.title = S.brushHint;
    this.erase = button(tools, "erase", S.erase);
    this.erase.title = S.eraseHint;
    this.erase.setAttribute("aria-keyshortcuts", `${S.brushKeys.erase} ${S.brushKeys.hold}`);
    el("kbd", "", this.erase, S.brushKeys.erase).setAttribute("aria-hidden", "true");
    this.size = property(tools, "size", S.brushSize);
    this.size.title = S.brushSizeHint;
    S.sizes.forEach((size, i) => el("option", "", this.size, size).value = String(i + 1));
    this.brush.onclick = () => actions.brush(false);
    this.erase.onclick = () => actions.brush(true);
    this.size.onchange = () => actions.brushSize(Number(this.size.value));

    // Beside the tools, where there is room: in the row of the others they would make the bar a row higher.
    const corps = (this.corpsTools = el("div", "corps-tools", tools));
    this.receive = button(corps, "receive", S.receive);
    this.receive.title = S.receiveHint;
    this.dissolve = button(corps, "dissolve", S.dissolve);
    this.dissolve.title = S.dissolveHint;
    this.dissolve.onclick = () => actions.dissolve();

    const run = (this.runs = el("div", "run", this.actionsRow));
    this.attack = button(run, "attack", S.attack);
    this.attack.title = S.attackHint;
    this.stop = button(run, "stop", S.stop);
    this.stop.title = S.stopHint;
    this.cancel = button(run, "cancel", S.cancelOrders);
    this.cancel.title = S.cancelArmyHint;

    for (const key of ["attack", "stop", "cancel"] as const) {
      this[key].setAttribute("aria-keyshortcuts", S.runKeys[key]);
      el("kbd", "", this[key], S.runKeys[key]).setAttribute("aria-hidden", "true");
    }

    const formation = el("div", "formation", this.actionsRow);
    this.commanderOf = el("span", "commander-of", formation);
    this.commander = property(formation, "commander", S.commander);
    this.favor = button(formation, "favor", S.favor);
    this.favor.title = S.favorHint;
    this.parent = property(formation, "parent", S.parent);
    this.create = button(formation, "create-field", S.createField);
    this.create.onclick = () => actions.group();
    this.disband = button(formation, "disband-field", S.disbandField);
    this.holder = new HolderList(formation);
    this.ofOwn = [...tools.children, ...formation.children].filter((e): e is HTMLElement => e !== this.slot && e !== this.holder.root && e !== this.create);

    this.orders = el("section", "orders", this.root);
    this.orders.setAttribute("aria-label", S.orders);
    this.summary = el("div", "order-summary", this.orders);
    this.queue = el("ol", "queue", this.orders);
    this.append = button(this.orders, "append", S.append);
    this.append.onclick = () => actions.edit();
    this.root.addEventListener("pointerdown", (e) => {
      this.dragged = false; // the click of the last drag may have gone elsewhere
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
    // Once something is chosen the keys belong to the map again.
    this.root.addEventListener("change", (e) => (e.target as HTMLElement).blur());
  }

  // ---- Dragging a corps into a field army or out of one ----

  private press(e: PointerEvent, corps: number) {
    this.dropDrag(); // one whose release was lost
    if (e.button !== 0 || e.ctrlKey || e.metaKey) return;
    this.drag = { corps, x: e.clientX, y: e.clientY, id: e.pointerId };
    // From the start: a quick hand has left the card before it sees a move.
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  /** Forgets a drag and what it shows. */
  dropDrag() {
    this.drag?.ghost?.remove();
    this.drag = null;
    for (const box of this.boxes.values()) box.classList.remove("drop");
  }

  /** The field army whose frame is at a point: its ID, or 0 outside the frames. */
  private frameAt(e: PointerEvent): number {
    const at = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>(".field-frame");
    return Number(at?.dataset.field ?? 0);
  }

  private moveDrag(e: PointerEvent, card: HTMLElement) {
    const d = this.drag;
    if (!d || d.id !== e.pointerId) return;
    if (!(e.buttons & 1)) return this.dropDrag(); // released where no card could see it
    if (!d.ghost) {
      if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < DRAG_THRESHOLD) return;
      d.ghost = card.cloneNode(true) as HTMLElement;
      d.ghost.classList.add("dragging");
      document.body.append(d.ghost);
    }
    d.ghost.style.left = `${e.clientX + 8}px`;
    d.ghost.style.top = `${e.clientY + 8}px`;
    const over = this.frameAt(e);
    for (const [id, box] of this.boxes) box.classList.toggle("drop", id === over);
  }

  private endDrag(e: PointerEvent, drop: boolean) {
    const d = this.drag;
    if (!d || d.id !== e.pointerId) return;
    this.drag = null;
    if (!d.ghost) return;
    d.ghost.remove();
    for (const box of this.boxes.values()) box.classList.remove("drop");
    this.dragged = true;
    const field = this.frameAt(e);
    const parent = this.latest.find((a) => a.id === d.corps)?.parent;
    if (drop && parent !== undefined && parent !== field) {
      this.actions.send({ case: "attachCorps", value: { armyId: d.corps, field } });
    }
  }

  /** Frames with the cards of their corps in them, and the cards of the others, by the number of the first corps. */
  private buildCards(store: Store, plans: Army[]) {
    const [row] = this.rows;
    row.replaceChildren();
    this.boxes.clear();
    const card = (parent: HTMLElement, a: Army) => {
      const b = button(parent, "army");
      b.dataset.army = String(a.id);
      b.style.setProperty("--army", armyColor(store, a.id));
      b.onclick = (e) => {
        const add = e.ctrlKey || e.metaKey;
        // The head of a field army is no corps to pick: leave the picked ones alone.
        if (this.dragged || (add && a.field && this.picking)) return;
        this.actions.select(a.id, add && !a.field);
      };
      return b;
    };
    const first = (a: Army) => a.field ? store.corpsNumber(plans.find((c) => c.parent === a.id)?.id ?? 0) || Infinity : store.corpsNumber(a.id);
    const tops = plans.filter((a) => !a.parent).sort((a, b) => first(a) - first(b) || a.id - b.id);
    for (const a of tops) {
      let parent = row;
      if (a.field) {
        parent = el("div", "field-frame", row);
        parent.dataset.field = String(a.id);
        parent.style.setProperty("--army", armyColor(store, a.id));
        this.boxes.set(a.id, parent);
        card(parent, a).classList.add("field-army");
        el("span", "field-empty", parent, S.emptyField);
      }
      for (const c of a.field ? plans.filter((c) => c.parent === a.id) : [a]) {
        const b = card(parent, c);
        this.boxes.set(c.id, b);
        b.onpointerdown = (e) => {
          // One on its way into a field army stays with the others.
          if (!store.plans.creating(c.id) && !store.holderOf(c)) this.press(e, c.id);
        };
        b.onpointermove = (e) => this.moveDrag(e, b);
        b.onpointerup = (e) => this.endDrag(e, true);
        b.onpointercancel = (e) => this.endDrag(e, false);
      }
    }
    row.append(this.loose);
  }

  private showCards(store: Store, state: ArmyBarState) {
    const stacked = state.selected !== 0 && store.divisions.some((d) => d.own && store.isShip(d));
    this.cards.classList.toggle("stacked", stacked);
    const st = store.static!;
    const { plans, picked } = state;
    const troops = new Map<number, number>();
    for (const d of store.divisions) {
      const corps = d.own ? listedIn(store, d) : null;
      if (corps === null) continue;
      troops.set(corps, (troops.get(corps) ?? 0) + 1);
    }
    for (const army of plans) {
      const box = this.boxes.get(army.id);
      const card = army.field ? box?.querySelector<HTMLElement>(".field-army") : box;
      if (!box || !card) continue;
      const selected = army.id === state.selected;
      const under = army.parent !== 0 && army.parent === state.selected;
      box.classList.toggle("selected", selected);
      box.classList.toggle("under-selected", under);
      box.classList.toggle("picked", picked.has(army.id) || state.marked.has(army.id));
      card.setAttribute("aria-pressed", String(selected || picked.has(army.id) || state.marked.has(army.id)));
      card.classList.toggle("waiting", army !== store.army(army.id));
      card.classList.toggle("asked", state.asked.includes(army.id));
      card.replaceChildren();
      const holder = store.holderOf(army);
      card.classList.toggle("theirs", holder !== null);
      const name = el("span", "army-name", card);
      if (!army.field) {
        const number = store.corpsNumber(army.id);
        el("kbd", "army-number", name, String(number)).title = S.corpsKey(number);
      }
      name.append(army.name);
      if (holder) el("span", "army-holder", name, holder.name).title = S.charge.corps(holder.name);
      const { short, text, waits, cut, cutText } = standing(store, army, plans);
      if (cut) el("span", "army-cut", card, S.standing.cut(cut)).title = cutText ?? "";
      const note = (parent: HTMLElement) => {
        el("span", waits ? "army-wait" : "army-exec", parent, short).title = text;
      };
      if (army.field) {
        const members = plans.filter((a) => a.parent === army.id);
        const divisions = members.reduce((n, a) => n + (troops.get(a.id) ?? 0), 0);
        el("span", "army-strength", card, S.fieldStrength(members.length, divisions));
        const line = el("span", "army-line", card);
        if (waits && army.queue.length) el("span", "", line, S.mission[army.queue[0].kind]);
        note(line);
        box.classList.toggle("empty", !members.length);
        card.title = `${army.name} · ${S.fieldStrength(members.length, divisions)}`;
        continue;
      }
      // A corps with orders of its own does not take part in those of its field army.
      const own = army.parent !== 0 && independent(army);
      box.classList.toggle("own-orders", own);
      const c = st.commander(army.commander);
      const commander = c ? c.name || c.key : S.noCommander;
      const lead = el("span", "army-lead", card);
      el("span", "army-commander", lead, commander).title = `${commander} · ${givesAll(st, army.commander)}`;
      const line = el("span", "army-line", card);
      el("span", "", line, S.armyDivisions(troops.get(army.id) ?? 0));
      note(line);
      if (own) el("span", "army-own", card, S.ownOrders);
      if (store.supply.favored.includes(army.id)) el("span", "army-favored", line, S.favorTag).title = S.favorHint;
      const receiver = store.production.receivers.find((r) => r.army === army.id);
      if (receiver) {
        const blocked = BLOCKED.has(receiver.progress);
        el("span", blocked ? "army-receives blocked" : "army-receives", lead, blocked ? S.receiveBlocked : S.receiveTag).title = S.receiveWhy[receiver.progress];
      }
      // What a card has no room for ends in dots.
      card.title = [army.name, ...[...lead.children, ...line.children].map((e) => e.textContent)].join(" · ");
    }
    const founding = store.plans.lineup().flatMap(({ id, place }) => (id < 0 ? [place] : []));
    this.ghost.remove();
    if (founding.length) {
      const count = [...troops].reduce((n, [corps, k]) => n + (corps < 0 && !isFleet(corps) ? k : 0), 0);
      this.ghost.replaceChildren();
      const name = el("span", "army-name", this.ghost);
      el("kbd", "army-number", name, spans(founding));
      name.append(S.foundingCorps);
      el("span", "army-line", this.ghost, S.armyDivisions(count));
      this.loose.before(this.ghost);
    }
    const card = (box: HTMLElement, count: number, picked: boolean, name: string, line: string) => {
      box.hidden = !count;
      box.setAttribute("aria-pressed", String(picked));
      box.classList.toggle("picked", picked);
      box.replaceChildren();
      el("span", "army-name", box, name);
      el("span", "army-line", box, line);
    };
    const loose = troops.get(0) ?? 0;
    card(this.loose, loose, state.loose, S.noArmy, S.armyDivisions(loose));
    for (const box of this.fleets) {
      const fleet = Number(box.dataset.army);
      const ships = store.divisions.filter((d) => d.own && store.isShip(d) && listedIn(store, d) === fleet);
      const n = fleetNumber(fleet);
      card(box, ships.length, state.fleets.includes(fleet), S.fleet(n), S.shipCount(ships.length));
      if (!ships.length) continue;
      if (n) {
        const key = el("kbd", "army-number", undefined, `⇧${n}`);
        key.title = S.fleetKey(n);
        box.firstElementChild!.prepend(key);
      }
      const own = store.fleets.find((f) => f.number === n);
      const watch = own && watchOf(store, own);
      const { org, weary } = organization(store, ships);
      el("span", "mini org", el("span", "army-org", box)).style.width = `${org}%`;
      box.classList.toggle("weary", weary > 0);
      box.title = [S.fleetOrg(org, weary), ...(own ? watchFacts(store, own, this.sorties) : [])].join("\n");
      const busy = pressing(ships.map((d) => doing(store, d).what));
      const line = box.querySelector<HTMLElement>(".army-line")!;
      if (stacked && (busy === "fighting" || busy === "retreating")) { // room for one word: this, and the card is red as well
        line.replaceChildren();
        el("span", "army-exec", line, S.roster.doing[busy]);
        continue;
      }
      if (weary && stacked) line.replaceChildren();
      if (weary) el("span", "army-weary", line, stacked ? S.wearyOf(weary, ships.length) : S.wearyShips(weary));
      if (watch?.text) el("span", watch.stuck ? "army-watch stuck" : "army-watch", box, watch.short ?? watch.text);
      // The word on the watch says where it goes, and that it rests.
      const more = busy === "fighting" || busy === "retreating";
      if (busy && (!watch?.text || more) && !(weary && stacked)) {
        el("span", "army-exec", box.querySelector<HTMLElement>(".army-watch") ?? line, `${watch?.text ? " · " : ""}${S.roster.doing[busy]}`);
      }
    }
  }

  update(store: Store, state: ArmyBarState) {
    this.latest = state.plans;
    this.held.redraw(() => this.draw(store, state));
  }

  /** Whether there is a card for each of these, and for no other. */
  shows(plans: Army[]): boolean {
    return cardsOf(plans) === this.shownArmies;
  }

  private draw(store: Store, state: ArmyBarState) {
    const st = store.static;
    const { plans } = state;
    this.root.hidden = !st || (!plans.length && !store.divisions.some((d) => d.own && !store.plans.corpsOf(d)));
    if (!st || this.root.hidden) return;
    this.picking = state.picked.size > 0;
    const key = cardsOf(plans);
    // A drag holds on to its card: rebuild them when it is over.
    if (key !== this.shownArmies && !this.drag?.ghost) {
      this.shownArmies = key;
      // Not back to it if the player has moved the cards away from it.
      const seen = this.inView();
      this.buildCards(store, plans);
      this.moved ||= seen;
    }
    this.showCards(store, state);
    const fleet = state.fleets.join();
    if (state.selected !== this.selected || fleet !== this.shownFleets) this.moved = true;
    this.selected = state.selected;
    this.shownFleets = fleet;
    this.drawOrders(store, state);
    // Last, as the tools beside the cards take their room.
    if (this.moved) this.show();
  }

  /** Has the card of what is picked in view after the next update, wherever the player has moved the cards to. */
  reveal() {
    this.moved = true;
  }

  private show() {
    this.moved = false;
    this.picture()?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  /** The card of what is picked. */
  private picture(): HTMLElement | undefined {
    const fleet = Number(this.shownFleets.split(",").at(-1));
    return this.boxes.get(this.selected) ?? this.fleets.find((b) => this.shownFleets && Number(b.dataset.army) === fleet);
  }

  private inView(): boolean {
    const card = this.picture()?.getBoundingClientRect();
    if (!card) return false;
    const row = this.cards.classList.contains("stacked") ? this.rows.find((r) => r.contains(this.picture()!))! : this.cards;
    const { left, right } = row.getBoundingClientRect();
    return card.left >= left - 1 && card.right <= right + 1;
  }

  private drawOrders(store: Store, state: ArmyBarState) {
    const st = store.static!;
    const { plans, tool, editing, erase } = state;

    const army = plans.find((a) => a.id === state.selected);
    this.actionsRow.hidden = this.orders.hidden = !army;
    if (!army) return;
    const armyId = army.id;
    const head = army.queue[0];
    const holder = store.holderOf(army);
    const picked = state.picked.size ? plans.filter((a) => state.picked.has(a.id)) : [army];
    const commanded = picked.filter((a) => !store.holderOf(a));
    const partner = picked.map((a) => store.holderOf(a)).find((h) => h !== null);
    this.slot.textContent = partner && commanded.length && editing < 0 ? S.charge.someCorps(commanded.length) : holder ? S.charge.corps(holder.name) : editing >= 0 ? S.edit(editing) : head ? S.append : S.newOrder;
    this.slot.title = partner && commanded.length ? S.charge.someCorpsHint(partner.name) : "";
    this.slot.classList.toggle("theirs", holder !== null);
    this.slot.hidden = tool === "sector";
    this.slot.classList.toggle("editing", editing >= 0);
    for (const [key, b] of this.tools) b.setAttribute("aria-pressed", String(tool === key));
    this.brush.hidden = this.erase.hidden = this.size.hidden = tool !== "occupy";
    // In hand by the key it may be working on the first stroke, before there is an order.
    this.erase.disabled = !erase && army.queue[editing]?.kind !== MissionKind.OCCUPY;
    this.brush.setAttribute("aria-pressed", String(!erase));
    this.erase.setAttribute("aria-pressed", String(erase));
    this.size.value = String(state.size);
    for (const e of this.ofOwn) e.inert = holder !== null;
    this.actionsRow.classList.toggle("led-by-several", store.charge !== null);
    this.runs.inert = this.create.inert = !commanded.length;
    this.holder.update(store, army.field ? [] : picked.map((a) => store.holderOf(a)), (seat) => this.actions.give(picked, seat), splitNote(store, (d) => picked.some((a) => a.id === d.army)));
    this.attack.disabled = !commanded.some(startable);
    this.attack.onclick = () => this.actions.run(true);
    this.stop.disabled = !commanded.some(stoppable);
    this.stop.onclick = () => this.actions.run(false);
    this.cancel.disabled = !commanded.some(independent);
    this.cancel.onclick = () => this.actions.cancel();

    this.commanderOf.hidden = this.commander.hidden = this.parent.hidden = this.favor.hidden = army.field;
    // The brush takes their room while it is in hand.
    this.corpsTools.hidden = army.field || tool === "occupy";
    const several = state.picked.size ? commanded.length : 0;
    this.create.hidden = !several && (army.field || !!army.parent);
    this.disband.hidden = !army.field;
    this.sector.hidden = this.tools.get("sector")!.hidden = !army.field || head?.kind !== MissionKind.FRONT;
    if (army.field) {
      const members = plans.filter((a) => a.parent === armyId);
      options(this.sector, S.sectorAuto, members, state.sector);
      this.disband.onclick = () => this.actions.send({ case: "disbandField", value: { armyId } });
    } else {
      commanders(this.commander, st, plans, army);
      this.commanderOf.textContent = this.commanderOf.title = S.commanderOf(army.name);
      this.commander.onchange = () => this.actions.send({ case: "setCommander", value: { armyId, commander: Number(this.commander.value) } });
      this.commander.title = `${S.commander} · ${givesAll(st, army.commander)}`;
      // For the picked corps together: on for all of them, or off once all have it.
      const marks = [
        { b: this.favor, with: store.supply.favored, order: "favorCorps" },
        { b: this.receive, with: store.production.receivers.map((r) => r.army), order: "receiveDivisions" },
      ] as const;
      for (const { b, with: marked, order } of marks) {
        const all = commanded.every((a) => marked.includes(a.id));
        b.setAttribute("aria-pressed", String(all));
        b.onclick = () => {
          for (const a of commanded) if (marked.includes(a.id) === all) this.actions.send({ case: order, value: { armyId: a.id, on: !all } });
        };
      }
      const fields = plans.filter((a) => a.field && (a.id === army.parent || !store.holderOf(a)));
      options(this.parent, S.independent, fields, army.parent);
      this.parent.hidden = !fields.length;
      this.parent.disabled = store.plans.creating(armyId);
      // Once they are a field army there is nothing to make of them again.
      const parent = commanded[0]?.parent;
      const together = !!parent && commanded.every((a) => a.parent === parent) &&
        plans.filter((a) => a.parent === parent).length === commanded.length;
      this.create.disabled = together || commanded.some((a) => store.plans.creating(a.id));
      this.parent.onchange = () => this.actions.send({ case: "attachCorps", value: { armyId, field: Number(this.parent.value) } });
      this.create.textContent = !together && this.create.disabled ? S.creating : several && (several > 1 || !partner) ? S.groupCorps(several) : S.createField;
    }
    this.showOrders(store, army, plans, editing);
  }

  private showOrders(store: Store, army: Army, plans: Army[], editing: number) {
    const { queue, destination } = army;
    const { text, waits } = standing(store, army, plans);
    const holder = store.holderOf(army), theirs = holder !== null;
    const actual = store.army(army.id)!;
    const max = store.static!.maxQueued;
    // Always two lines: another would change the size of the map, and move what lies on it.
    this.summary.replaceChildren();
    const slots = el("strong", "slots", this.summary, S.reserved(Math.max(0, queue.length - 1), max));
    if (queue.length > max) el("span", "full", slots, S.full);
    if (army !== actual) el("span", "pending", slots, S.pending);
    const led = directlyLed(store, army, plans);
    if (led.length) {
      const b = button(slots, "directly-led", S.directly(led.length));
      b.title = S.directlyHint;
      b.onclick = () => this.actions.pick(led);
    }
    const apart = standApart(store, army, plans);
    if (apart.length) {
      const b = button(slots, "directly-led apart", S.apart(apart.length));
      b.title = S.apartHint;
      b.onclick = () => this.actions.pick(apart);
    }
    const line = el("span", "summary-line", this.summary);
    if (destination !== undefined) {
      const stops = [destination, ...army.waypoints].map((p) => placeName(store.static, p));
      el("span", "destination", line, S.standing.gathering + " · " + stops.join(" → "));
      if (army.waypoints.length) el("span", "waypoints", line, S.stops(army.waypoints.length, MAX_WAYPOINTS));
      if (!queue.length && army.parent) el("span", "muted", line, army.resumes ? S.rejoins : S.stays);
    }
    // On a narrow window the line ends in an ellipsis. The title is on what stays: the line is made anew at every tick.
    const whole = waits ? text : "";
    if (this.summary.title !== whole) this.summary.title = whole;
    if (waits) el("span", "army-wait", line, text);
    else if (army.unknown) line.append(""); // what it is to do has not been heard yet
    // The server keeps what was given to somebody until they have read it, which is not to be seen from here.
    else if (destination === undefined && !queue.length) el("span", "muted", line, holder && !holder.present ? S.tasksKept(holder.name) : S.noTasks);

    // Do not rebind a button under the pointer to another order between
    // pointerdown and click, even if the queue length is unchanged.
    const key = army.id + ":" + army.orderIds.join(",");
    if (key !== this.shownOrders) {
      this.queue.replaceChildren();
      this.shownOrders = key;
    }
    queue.forEach((mission, i) => {
      const orderId = army.orderIds[i];
      let item = this.queue.children[i];
      if (!item) {
        const li = el("li", "task", this.queue);
        li.dataset.index = String(i);
        li.dataset.orderId = String(orderId);
        li.setAttribute("aria-label", i ? S.nextOrder : S.currentOrder);
        const edit = button(li, "edit");
        edit.onclick = () => this.actions.edit(orderId);
        item = li;
      }
      const edit = item.querySelector("button")!;
      edit.disabled = mission.kind === MissionKind.BREACHED || theirs;
      edit.setAttribute("aria-pressed", String(editing === i));
      edit.replaceChildren();
      const name = el("strong", "task-name", edit);
      el("span", "ordinal", name, String(i + 1));
      name.append(taskLabel(store, mission));
      if (!edit.disabled) el("span", "edit-label", name, editing === i ? S.editing : S.editAction);
      const status = mission.kind === MissionKind.BREACHED ? S.queuedBreach
        : mission !== actual.queue[actual.orderIds.indexOf(orderId)] ? S.pending
        : i > 0 ? S.waiting : destination !== undefined ? (army.resumes ? S.resumes : S.meanwhile) : text;
      const stands = !i && !theirs && destination === undefined && mission.kind === MissionKind.FRONT ? " · " + coverage(store, army) : "";
      el("span", "task-status", edit, status + stands);
      edit.title = mission.ports.length || mission.coast.length ? `${S.coastHint}\n${S.editHint}` : S.editHint;
    });
    this.append.hidden = !queue.length || theirs;
    this.append.setAttribute("aria-pressed", String(editing < 0));
  }
}

/** Where the front of an army has divisions, and where not. */
function coverage(store: Store, army: Army): string {
  const front = army.queue[0], empty = unmanned(store, army);
  if (!front.ports.length && !front.coast.length) return S.coverage(empty.size);
  const bare = army.due.filter((p) => empty.has(p));
  const manned = new Set(bare.filter((p) => store.divisionsIn(p).some((d) => d.own && !d.retreating && !store.isShip(d))));
  const names = (of: number[]) => of.map((p) => placeName(store.static, p));
  const ports = [S.emptyPorts(names(bare.filter((p) => !manned.has(p)))), S.portsOfOthers(names([...manned]))].filter(Boolean).join(" · ");
  // "All in place" would sound as if the land in the middle were theirs too.
  const lands = heldLands(store, front);
  const [held] = [...lands.filter((land) => land.open.length), ...lands];
  const count = (of: "cells" | "open") => lands.reduce((n, land) => n + land[of].length, 0);
  if (held) return [empty.size ? S.coverage(empty.size) : "", ports, S.alarm.held(placeName(store.static, held.province), count("open"), count("cells") - count("open"))].filter(Boolean).join(" · ");
  return [S.coastCoverage(empty.size, borderCells(front).size > 0, army.due.length > 0, ...restOfCoast(store, army)), ports].filter(Boolean).join(" · ");
}

function taskLabel(store: Store, mission: Mission): string {
  const { kind, targets } = mission;
  if (kind === MissionKind.BREACHED) return S.mission[kind];
  const detail = kind === MissionKind.FRONT ? S.front(...frontSize(mission))
    : kind === MissionKind.OCCUPY ? S.progress(targets.filter((p) => store.provinces[p]?.controller === store.factionId).length, targets.length)
    : S.cells(targets.length);
  return missionName(mission, store.static ? nationNames(store.static, mission) : null) + " · " + detail;
}
