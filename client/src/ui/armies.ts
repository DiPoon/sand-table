// Army selection, drawing tools, and a read-only list in execution order.
// The maintained front is separate and never uses a reservation slot.

import { TaskKind, Wait } from "../gen/sandtable/v1/sandtable_pb";
import type { Pencil, Tool } from "../ops";
import { armyColor } from "../render";
import type { Army, Store, Task } from "../store";
import { S } from "../strings";
import { el } from "./dom";

export interface ArmyActions {
  select(army: number): void;
  tool(tool: Tool | null): void;
  pencil(kind: Pencil): void;
  brush(size: number): void;
  start(army: number): void;
  commander(army: number, commander: number): void;
  cancel(army: number): void;
}

interface ArmyBarState {
  selected: number; // army ID, 0 = none
  tool: Tool | null;
  pencil: Pencil;
  size: number;
  plans: Army[]; // store order, with outstanding commands applied
}

const TOOLS: Tool[] = ["pencil", "brush", "fill"];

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

export class ArmyBar {
  readonly root: HTMLElement;
  private readonly cards: HTMLElement;
  private readonly actionsRow: HTMLElement;
  private readonly orders: HTMLElement;
  private readonly tools = new Map<Tool, HTMLButtonElement>();
  private readonly attack: HTMLButtonElement;
  private readonly cancel: HTMLButtonElement;
  private readonly pencil: HTMLSelectElement;
  private readonly size: HTMLSelectElement;
  private readonly commander: HTMLSelectElement;
  private readonly temperament: HTMLElement;
  private shownArmies = "";
  private shownCommanders = -1;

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
    for (const tool of TOOLS) {
      const b = button(tools, "tool", S.tool[tool]);
      b.dataset.tool = tool;
      b.setAttribute("aria-keyshortcuts", S.toolKeys[tool]);
      b.title = S.hintTool[tool];
      el("kbd", "", b, S.toolKeys[tool]).setAttribute("aria-hidden", "true");
      b.addEventListener("click", () => actions.tool(b.getAttribute("aria-pressed") === "true" ? null : tool));
      this.tools.set(tool, b);
    }
    this.pencil = property(tools, "pencil", S.frontKind);
    for (const kind of [TaskKind.TRACKING, TaskKind.FIXED]) {
      el("option", "", this.pencil, S.task[kind]).value = String(kind);
    }
    this.pencil.onchange = () => actions.pencil(Number(this.pencil.value) as Pencil);
    this.size = property(tools, "size", S.brushSize);
    S.sizes.forEach((size, i) => el("option", "", this.size, size).value = String(i + 1));
    this.size.onchange = () => actions.brush(Number(this.size.value));

    const run = el("div", "run", this.actionsRow);
    this.commander = property(run, "commander", S.commander);
    this.temperament = el("span", "temperament", run);
    this.attack = button(run, "attack");
    this.attack.title = S.attackHint;
    this.cancel = button(run, "erase", S.erase);
    this.cancel.title = S.eraseHint;

    this.orders = el("section", "orders", this.root);
    this.orders.setAttribute("aria-label", S.orders);
    // Clicking a button leaves Space available for pausing.
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
  }

  update(store: Store, state: ArmyBarState) {
    const st = store.static;
    this.root.hidden = !st || store.armies.length === 0;
    if (!st || store.armies.length === 0) return;
    const key = store.armies.map((a) => a.id).join(",");
    if (key !== this.shownArmies) {
      this.shownArmies = key;
      this.cards.replaceChildren();
      for (const a of store.armies) {
        const card = button(this.cards, "army");
        card.dataset.army = String(a.id);
        card.style.setProperty("--army", armyColor(a.id));
        card.addEventListener("click", () => this.actions.select(a.id));
      }
    }
    if (st.commanders.length !== this.shownCommanders) {
      this.shownCommanders = st.commanders.length;
      this.commander.replaceChildren();
      el("option", "", this.commander, S.noCommander).value = "0";
      for (const c of st.commanders) el("option", "", this.commander, c.name || c.key).value = String(c.id);
    }

    state.plans.forEach((army, i) => {
      const card = this.cards.children[i] as HTMLElement;
      const selected = army.id === state.selected;
      card.classList.toggle("selected", selected);
      card.setAttribute("aria-pressed", String(selected));
      card.classList.toggle("waiting", army !== store.armies[i]);
      card.replaceChildren();
      el("span", "army-name", card, army.name);
      const c = st.commander(army.commander);
      el("span", "army-commander", card, c ? c.name || c.key : S.noCommander);
      const line = el("span", "army-line", card);
      el("span", "", line, S.armyDivisions(store.armyDivisions(army.id).length));
      const kind = army.queue[0]?.kind ?? army.front?.kind;
      const blocked = army.wait !== Wait.UNSPECIFIED;
      const status = blocked ? S.idle : kind ? S.task[kind] : S.holding;
      const note = el("span", blocked ? "army-wait" : "army-exec", line, status);
      if (blocked) note.title = S.wait[army.wait];
    });

    const army = state.plans.find((a) => a.id === state.selected);
    this.actionsRow.hidden = this.orders.hidden = !army;
    if (!army) return;
    for (const [tool, b] of this.tools) b.setAttribute("aria-pressed", String(state.tool === tool));
    this.pencil.hidden = state.tool !== "pencil";
    this.pencil.value = String(state.pencil);
    this.size.hidden = state.tool !== "brush";
    this.size.value = String(state.size);
    this.attack.disabled = army.running || !army.queue.some((t) => t.kind === TaskKind.OCCUPY);
    this.attack.textContent = army.running ? S.authorized : S.attack;
    this.attack.onclick = () => this.actions.start(army.id);
    this.cancel.onclick = () => this.actions.cancel(army.id);
    this.commander.value = String(army.commander);
    this.commander.onchange = () => this.actions.commander(army.id, Number(this.commander.value));
    const shift = st.commander(army.commander)?.modeShift ?? 0;
    this.temperament.textContent = S.temperament(shift);
    this.temperament.title = S.temperamentHint(shift);
    this.showOrders(store, army);
  }

  private showOrders(store: Store, army: Army) {
    const { queue, front, wait } = army;
    const actual = store.army(army.id)!;
    const reserved = Math.max(0, queue.length - 1);
    const max = store.static!.maxQueued;
    const full = queue.length > max;
    const delay = army.readyTick - store.tick;
    const blocked = wait !== Wait.UNSPECIFIED && wait !== Wait.START;

    this.orders.replaceChildren();
    this.orders.style.setProperty("--army", armyColor(army.id));
    const info = el("div", "order-summary", this.orders);
    const slots = el("strong", "slots", info, S.reserved(reserved, max));
    if (full) el("span", "full", slots, S.full);
    if (blocked) el("span", "auto-resume", info, S.autoResume);
    else if (army !== actual) el("span", "pending", info, S.pending);
    else if (delay > 0) el("span", "army-delay", info, S.delay(delay));
    else if (!queue.length) el("span", "muted", info, S.noTasks);

    const held = el("div", "held-front", this.orders);
    if (front) {
      const text = S.task[front.kind] + " · " + S.cells(front.current.length);
      el("strong", front.kind === TaskKind.FIXED ? "fixed" : "tracking", held, text);
      const lost = front.current.filter((p) => store.provinces[p]?.controller !== store.factionId).length;
      let status = S.maintaining;
      if (actual.front !== front) status = S.pending;
      else if (!queue.length && blocked) status = S.wait[wait];
      else if (queue[0]?.kind === TaskKind.RALLY && actual.queue[0] === queue[0]) status = S.suspended;
      else if (front.kind === TaskKind.FIXED && lost) status = S.recoveringFront(lost);
      el("span", status === S.maintaining ? "muted" : "army-wait", held, status);
    } else el("span", "muted", held, S.noFront);

    const list = el("ol", "queue", this.orders);
    queue.forEach((task, i) => {
      const item = el("li", "task", list);
      item.setAttribute("aria-label", i ? S.nextOrder : S.currentOrder);
      const name = el("strong", "task-name", item);
      el("span", "ordinal", name, String(i + 1));
      name.append(taskLabel(store, task));
      let status = S.running;
      if (i > 0) status = S.waiting;
      else if (task !== actual.queue[0]) status = S.pending;
      else if (wait !== Wait.UNSPECIFIED) status = S.wait[wait];
      else if (delay > 0) status = S.delay(delay);
      el("span", i === 0 && blocked ? "army-wait" : "task-status", item, status);
    });
  }
}

function taskLabel(store: Store, task: Task): string {
  const { kind, provinces } = task;
  const dest = store.static!.provinces[provinces[0]];
  let detail = S.cells(provinces.length);
  if (kind === TaskKind.RALLY) detail = dest.name || dest.key;
  if (kind === TaskKind.OCCUPY) {
    detail = S.progress(provinces.filter((p) => store.provinces[p]?.controller === store.factionId).length, provinces.length);
  }
  return S.task[kind] + " · " + detail;
}
