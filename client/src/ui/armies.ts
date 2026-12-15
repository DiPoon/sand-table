// Select a corps or field army, assign missions, and edit the current or a queued order.

import { MissionKind, Wait } from "../gen/sandtable/v1/sandtable_pb";
import { type ArmyCommand, type Tool, blocked, unmanned } from "../ops";
import { armyColor } from "../render";
import type { Army, Mission, Store } from "../store";
import { S, waitLabel } from "../strings";
import { el } from "./dom";

export interface ArmyActions {
  select(army: number): void;
  tool(tool: Tool | null): void;
  edit(orderId?: bigint): void; // omit the ID to append
  brush(erase: boolean, size: number): void;
  sector(corps: number): void;
  send(cmd: ArmyCommand): void;
}

interface ArmyBarState {
  selected: number;
  tool: Tool | null;
  editing: number;
  erase: boolean;
  size: number;
  sector: number;
  plans: Army[];
}

function button(parent: HTMLElement, cls: string, text?: string) {
  const b = el("button", cls, parent, text);
  b.type = "button";
  return b;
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
  private readonly temperament: HTMLElement;
  private readonly parent: HTMLSelectElement;
  private readonly create: HTMLButtonElement;
  private readonly disband: HTMLButtonElement;
  private readonly sector: HTMLSelectElement;
  private shownArmies = "";
  private shownOrders = "";

  constructor(parent: HTMLElement, private readonly actions: ArmyActions) {
    this.root = el("nav", "armybar", parent);
    this.root.setAttribute("aria-label", S.armies);
    this.root.hidden = true;
    this.cards = el("div", "army-cards", this.root);
    this.cards.setAttribute("role", "group");
    this.cards.setAttribute("aria-label", S.armies);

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
    this.erase = button(tools, "erase", S.erase);
    this.erase.title = S.eraseHint;
    this.size = property(tools, "size", S.brushSize);
    S.sizes.forEach((size, i) => el("option", "", this.size, size).value = String(i + 1));
    this.brush.onclick = () => actions.brush(false, Number(this.size.value));
    this.erase.onclick = () => actions.brush(true, Number(this.size.value));

    const run = el("div", "run", this.actionsRow);
    this.attack = button(run, "attack", S.attack);
    this.attack.title = S.attackHint;
    this.stop = button(run, "stop", S.stop);
    this.stop.title = S.stopHint;
    this.cancel = button(run, "cancel", S.cancelOrders);
    this.cancel.title = S.cancelArmyHint;

    const formation = el("div", "formation", this.actionsRow);
    this.commander = property(formation, "commander", S.commander);
    this.temperament = el("span", "temperament", formation);
    this.parent = property(formation, "parent", S.parent);
    this.create = button(formation, "create-field", S.createField);
    this.disband = button(formation, "disband-field", S.disbandField);

    this.orders = el("section", "orders", this.root);
    this.orders.setAttribute("aria-label", S.orders);
    this.summary = el("div", "order-summary", this.orders);
    this.queue = el("ol", "queue", this.orders);
    this.append = button(this.orders, "append", S.append);
    this.append.onclick = () => actions.edit();
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
  }

  update(store: Store, state: ArmyBarState) {
    const st = store.static;
    const { plans, tool, editing, erase } = state;
    this.root.hidden = !st || !plans.length;
    if (!st || !plans.length) return;
    const key = plans.map((a) => a.id).join(",");
    if (key !== this.shownArmies) {
      this.shownArmies = key;
      this.cards.replaceChildren();
      for (const a of plans) {
        const card = button(this.cards, "army");
        card.dataset.army = String(a.id);
        card.style.setProperty("--army", armyColor(a.id));
        card.classList.toggle("field-army", a.field);
        card.onclick = () => this.actions.select(a.id);
      }
    }
    plans.forEach((army, i) => {
      const card = this.cards.children[i] as HTMLElement;
      const selected = army.id === state.selected;
      card.classList.toggle("selected", selected);
      card.setAttribute("aria-pressed", String(selected));
      card.classList.toggle("waiting", army !== store.army(army.id));
      card.replaceChildren();
      el("span", "army-name", card, army.name);
      card.title = army.name;
      const parent = plans.find((a) => a.id === army.parent);
      const members = plans.filter((a) => a.parent === army.id);
      const c = st.commander(army.commander);
      const detail = army.field ? S.corpsCount(members.length) : parent?.name || (c ? c.name || c.key : S.noCommander);
      el("span", "army-commander", card, detail).title = detail;
      const line = el("span", "army-line", card);
      const count = army.field ? members.reduce((n, a) => n + store.armyDivisions(a.id).length, 0) : store.armyDivisions(army.id).length;
      el("span", "", line, S.armyDivisions(count));
      const blocked = army.wait !== Wait.UNSPECIFIED;
      const status = army.destination !== undefined ? S.moving : army.queue.length ? S.mission[army.queue[0].kind]
        : parent ? S.delegated : S.holding;
      const note = el("span", blocked ? "army-wait" : "army-exec", line, blocked ? S.idle : status);
      note.title = blocked ? waitLabel(army.wait, army.queue[0]?.kind) : status;
    });

    const army = plans.find((a) => a.id === state.selected);
    this.actionsRow.hidden = this.orders.hidden = !army;
    if (!army) return;
    const armyId = army.id;
    const head = army.queue[0];
    this.slot.textContent = editing >= 0 ? S.edit(editing) : head ? S.append : S.newOrder;
    this.slot.hidden = tool === "sector";
    this.slot.classList.toggle("editing", editing >= 0);
    for (const [key, b] of this.tools) b.setAttribute("aria-pressed", String(tool === key));
    this.brush.hidden = this.erase.hidden = this.size.hidden = tool !== "occupy";
    this.erase.disabled = army.queue[editing]?.kind !== MissionKind.OCCUPY;
    this.brush.setAttribute("aria-pressed", String(!erase));
    this.erase.setAttribute("aria-pressed", String(erase));
    this.size.value = String(state.size);
    this.size.onchange = () => this.actions.brush(erase, Number(this.size.value));
    this.attack.disabled = army.running || (!head && !blocked(army));
    this.attack.onclick = () => this.actions.send({ case: "startOperations", value: { armyId } });
    this.stop.disabled = !army.running;
    this.stop.onclick = () => this.actions.send({ case: "stopOperations", value: { armyId } });
    this.cancel.disabled = !head && army.destination === undefined && army.wait === Wait.UNSPECIFIED;
    this.cancel.onclick = () => this.actions.send({ case: "cancelOrders", value: { armyId } });

    this.commander.hidden = this.temperament.hidden = this.parent.hidden = army.field;
    this.create.hidden = army.field || !!army.parent;
    this.disband.hidden = !army.field;
    this.sector.hidden = this.tools.get("sector")!.hidden = !army.field || head?.kind !== MissionKind.FRONT;
    if (army.field) {
      const members = plans.filter((a) => a.parent === armyId);
      options(this.sector, S.sectorAuto, members, state.sector);
      this.disband.onclick = () => this.actions.send({ case: "disbandField", value: { armyId } });
    } else {
      options(this.commander, S.noCommander, st.commanders.map((c) => ({ id: c.id, name: c.name || c.key })), army.commander);
      this.commander.onchange = () => this.actions.send({ case: "setCommander", value: { armyId, commander: Number(this.commander.value) } });
      const shift = st.commander(army.commander)?.modeShift ?? 0;
      this.temperament.textContent = S.temperament(shift);
      this.temperament.title = S.temperamentHint(shift);
      const fields = plans.filter((a) => a.field);
      options(this.parent, S.independent, fields, army.parent);
      this.parent.hidden = !fields.length;
      this.parent.disabled = this.create.disabled = store.plans.creating(armyId);
      this.parent.onchange = () => this.actions.send({ case: "attachCorps", value: { armyId, field: Number(this.parent.value) } });
      this.create.textContent = this.create.disabled ? S.creating : S.createField;
      this.create.onclick = () => this.actions.send({ case: "createField", value: { armyId } });
    }
    this.showOrders(store, army, editing);
  }

  private showOrders(store: Store, army: Army, editing: number) {
    const { queue, wait, destination } = army;
    const reason = waitLabel(wait, queue[0]?.kind);
    const actual = store.army(army.id)!;
    const max = store.static!.maxQueued;
    const delay = army.readyTick - store.tick;
    this.summary.replaceChildren();
    const slots = el("strong", "slots", this.summary, S.reserved(Math.max(0, queue.length - 1), max));
    if (queue.length > max) el("span", "full", slots, S.full);
    if (army !== actual) el("span", "pending", slots, S.pending);
    else if (delay > 0) el("span", "army-delay", slots, S.delay(delay));
    if (wait !== Wait.UNSPECIFIED) el("span", "army-wait", this.summary, reason);
    else if (destination !== undefined) {
      const p = store.static!.provinces[destination];
      el("span", "destination", this.summary, S.moving + " · " + (p.name || p.key));
    } else if (!queue.length) el("span", "muted", this.summary, S.noTasks);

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
        edit.title = S.editHint;
        edit.onclick = () => this.actions.edit(orderId);
        item = li;
      }
      const edit = item.querySelector("button")!;
      edit.disabled = mission.kind === MissionKind.BREACHED;
      edit.setAttribute("aria-pressed", String(editing === i));
      edit.replaceChildren();
      const name = el("strong", "task-name", edit);
      el("span", "ordinal", name, String(i + 1));
      name.append(taskLabel(store, mission));
      if (!edit.disabled) el("span", "edit-label", name, editing === i ? S.editing : S.editAction);
      const status = mission.kind === MissionKind.BREACHED ? S.queuedBreach
        : mission !== actual.queue[actual.orderIds.indexOf(orderId)] ? S.pending
        : i > 0 ? S.waiting : wait !== Wait.UNSPECIFIED ? reason : delay > 0 ? S.delay(delay) : S.running;
      const coverage = !i && mission.kind === MissionKind.FRONT ? " · " + S.coverage(unmanned(store, army).size) : "";
      el("span", "task-status", edit, status + coverage);
    });
    this.append.hidden = !queue.length;
    this.append.setAttribute("aria-pressed", String(editing < 0));
  }
}

function taskLabel(store: Store, mission: Mission): string {
  const { kind, targets, borders } = mission;
  if (kind === MissionKind.BREACHED) return S.mission[kind];
  const detail = kind === MissionKind.FRONT ? S.borders(borders.length)
    : kind === MissionKind.OCCUPY ? S.progress(targets.filter((p) => store.provinces[p]?.controller === store.factionId).length, targets.length)
    : S.cells(targets.length);
  return S.mission[kind] + " · " + detail;
}
