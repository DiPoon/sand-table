// The army bar at the bottom of the map (docs/operations-plan.md section 5.14,
// docs/attack-lines-plan.md section 5.13): the player's armies side by side,
// the drawing tools, and the buttons that start and stop an army's offensive,
// send it back, cancel all its orders, and choose its mode and commander.
// Everything here works by clicking or tapping; the keys are shortcuts only.

import { ArmyNotice, Execution, ExecutionMode } from "../gen/sandtable/v1/sandtable_pb";
import type { Plans, Tool } from "../ops";
import { armyColor } from "../render";
import type { Army, Store } from "../store";
import { S } from "../strings";
import { el } from "./dom";

export interface ArmyActions {
  select(army: number): void;
  tool(tool: Tool | null): void;
  chain(on: boolean): void;
  execute(army: number, executing: Execution, mode: ExecutionMode): void;
  commander(army: number, commander: number): void;
  /** Cancel all the army's lines and orders. */
  cancel(army: number): void;
}

export interface ArmyBarState {
  selected: number; // army ID, 0 = none
  tool: Tool | null;
  chain: boolean;
  plans: Plans;
  waitingOn: Map<number, number[]>; // army ID → the armies it waits on
}

const TOOLS: Tool[] = ["front", "offensive", "pocket", "fallback", "erase"];
const MODES = [ExecutionMode.CAREFUL, ExecutionMode.BALANCED, ExecutionMode.AGGRESSIVE];

export class ArmyBar {
  readonly root: HTMLElement;
  private readonly cards: HTMLElement;
  private readonly actionsRow: HTMLElement;
  private readonly tools = new Map<Tool, HTMLButtonElement>();
  private readonly chainButton: HTMLButtonElement;
  private readonly attack: HTMLButtonElement;
  private readonly back: HTMLButtonElement;
  private readonly cancel: HTMLButtonElement;
  private readonly mode: HTMLSelectElement;
  private readonly commander: HTMLSelectElement;
  private shownArmies = "";
  private shownCommanders = -1;

  constructor(
    parent: HTMLElement,
    private readonly actions: ArmyActions,
  ) {
    this.root = el("nav", "armybar", parent);
    this.root.setAttribute("aria-label", S.armies);
    this.root.hidden = true;
    this.cards = el("div", "army-cards", this.root);
    this.cards.setAttribute("role", "listbox");
    this.cards.setAttribute("aria-label", S.armies);

    this.actionsRow = el("div", "army-actions", this.root);
    const tools = el("div", "tools", this.actionsRow);
    tools.setAttribute("role", "group");
    tools.setAttribute("aria-label", S.tools);
    for (const tool of TOOLS) {
      const b = el("button", "tool", tools);
      b.type = "button";
      b.dataset.tool = tool;
      el("span", "", b, S.tool[tool]);
      el("kbd", "", b, S.toolKeys[tool]);
      b.addEventListener("click", () => this.actions.tool(b.getAttribute("aria-pressed") === "true" ? null : tool));
      this.tools.set(tool, b);
    }
    this.chainButton = el("button", "tool chain", tools, S.chain);
    this.chainButton.type = "button";
    this.chainButton.title = S.chainHint;
    this.chainButton.addEventListener("click", () =>
      this.actions.chain(this.chainButton.getAttribute("aria-pressed") !== "true"),
    );

    const run = el("div", "run", this.actionsRow);
    this.attack = el("button", "attack", run);
    this.attack.type = "button";
    this.back = el("button", "back", run);
    this.back.type = "button";
    // No confirmation and no key: a mistaken click is undone by drawing the lines again (proposal 19).
    this.cancel = el("button", "cancel", run, S.cancelAll);
    this.cancel.type = "button";
    this.cancel.title = S.cancelAllHint;
    const modeLabel = el("label", "select", run);
    el("span", "", modeLabel, S.mode);
    this.mode = el("select", "mode", modeLabel);
    for (const m of MODES) {
      const o = el("option", "", this.mode, S.modes2[m]);
      o.value = String(m);
    }
    const commanderLabel = el("label", "select", run);
    el("span", "", commanderLabel, S.commander);
    this.commander = el("select", "commander", commanderLabel);

    // Mouse clicks on buttons do not take the focus, so Space keeps meaning "pause".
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
        const card = el("button", "army", this.cards);
        card.type = "button";
        card.dataset.army = String(a.id);
        card.setAttribute("role", "option");
        card.addEventListener("click", () => this.actions.select(a.id));
      }
    }
    if (st.commanders.length !== this.shownCommanders) {
      this.shownCommanders = st.commanders.length;
      this.commander.replaceChildren();
      el("option", "", this.commander, S.noCommander).value = "0";
      for (const c of st.commanders) el("option", "", this.commander, c.name || c.key).value = String(c.id);
    }

    for (const card of this.cards.children as HTMLCollectionOf<HTMLElement>) {
      const army = store.army(Number(card.dataset.army));
      if (army) this.fillCard(card, store, army, state);
    }

    const army = store.army(state.selected);
    this.actionsRow.hidden = !army;
    if (!army) return;
    const orders = state.plans.orders(army);
    for (const [tool, b] of this.tools) b.setAttribute("aria-pressed", String(state.tool === tool));
    this.chainButton.setAttribute("aria-pressed", String(state.chain));
    this.chainButton.hidden = state.tool !== "offensive";

    const attacking = orders.executing === Execution.OFFENSIVE;
    const fallingBack = orders.executing === Execution.FALLBACK;
    // The button says what the first stage is: an offensive line, or ground to take.
    const first = state.plans.lines(army).stages[0];
    this.attack.textContent = attacking ? S.stopAttack : first && first.kind !== "line" ? S.takePocket : S.attack;
    this.attack.classList.toggle("active", attacking);
    this.attack.onclick = () =>
      this.actions.execute(army.id, attacking ? Execution.HOLD : Execution.OFFENSIVE, orders.mode);
    this.back.textContent = fallingBack ? S.hold : S.fallBack;
    this.back.classList.toggle("active", fallingBack);
    this.back.onclick = () =>
      this.actions.execute(army.id, fallingBack ? Execution.HOLD : Execution.FALLBACK, orders.mode);
    this.cancel.onclick = () => this.actions.cancel(army.id);
    if (document.activeElement !== this.mode) this.mode.value = String(orders.mode);
    this.mode.onchange = () => this.actions.execute(army.id, orders.executing, Number(this.mode.value) as ExecutionMode);
    if (document.activeElement !== this.commander) this.commander.value = String(orders.commander);
    this.commander.onchange = () => this.actions.commander(army.id, Number(this.commander.value));
  }

  private fillCard(card: HTMLElement, store: Store, army: Army, state: ArmyBarState) {
    const st = store.static!;
    const orders = state.plans.orders(army);
    const selected = army.id === state.selected;
    card.classList.toggle("selected", selected);
    card.setAttribute("aria-selected", String(selected));
    card.classList.toggle("waiting", state.plans.waiting(army.id));
    card.style.setProperty("--army", armyColor(army.id));
    card.replaceChildren();
    const head = el("span", "army-name", card, army.name);
    head.prepend(el("span", "army-swatch"));
    const c = st.commander(orders.commander);
    el("span", "army-commander", card, c ? c.name || c.key : S.noCommander);
    const line = el("span", "army-line", card);
    el("span", "", line, S.armyDivisions(store.armyDivisions(army.id).length));
    const first = state.plans.lines(army).stages[0];
    const pocket = orders.executing === Execution.OFFENSIVE && first && first.kind !== "line";
    el("span", `army-exec exec-${orders.executing}`, line, pocket ? S.executingPocket : S.executing[orders.executing]);
    el("span", "army-mode", line, S.modes2[orders.mode]);
    // The server sends ready_tick, not the ticks left: those change every tick (section 9).
    const left = army.readyTick - store.tick;
    if (left > 0) el("span", "army-delay", card, S.delay(left));
    // It waits for a pocket, or the plan broke and it stopped (issue #29).
    if (army.notice !== ArmyNotice.UNSPECIFIED) {
      const waits = army.notice === ArmyNotice.WAITING_LINE_NOT_READY || army.notice === ArmyNotice.WAITING_NOT_TRAPPED;
      const names = (state.waitingOn.get(army.id) ?? []).map((id) => store.armies.find((a) => a.id === id)?.name ?? "");
      el("span", "army-wait", card, waits && names.length > 0 ? S.waitingOn(names.join(", ")) : S.notice[army.notice]);
    }
  }
}
