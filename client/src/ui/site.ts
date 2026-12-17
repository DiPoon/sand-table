// What the player can build and raise in the province whose panel is open. Its
// lists and buttons stay in place while game ticks arrive.

import { WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import type { Store } from "../store";
import { S } from "../strings";
import type { WorksCommand } from "../works";
import { el, whole } from "./dom";

/** Sets the options of a list, and leaves an open one alone while they are the same. */
function options(select: HTMLSelectElement, items: [string, string][]) {
  const key = JSON.stringify(items);
  if (key === select.dataset.items) return;
  const { value } = select;
  select.dataset.items = key;
  select.replaceChildren();
  for (const [id, text] of items) el("option", "", select, text).value = id;
  if (items.some(([id]) => id === value)) select.value = value;
}

export class SiteControls {
  readonly root: HTMLElement;
  private readonly build: Record<"factory" | "hub", HTMLButtonElement>;
  private readonly form: HTMLElement;
  private readonly type: HTMLSelectElement;
  private readonly army: HTMLSelectElement;
  private readonly count: HTMLSelectElement;
  private readonly raise: HTMLButtonElement;
  private readonly elsewhere: HTMLElement;
  /** The corps to choose first, the next time the list shows. */
  private wanted = 0;
  /** Whether the player has set the corps: until then it is the first one. */
  private chosen = false;

  constructor(parent: HTMLElement, private readonly send: (cmds: WorksCommand[]) => void) {
    this.root = el("div", "site-controls", parent);
    this.root.hidden = true;
    const row = el("div", "site-build", this.root);
    const button = (where: HTMLElement, cls: string) => {
      const b = el("button", cls, where);
      b.type = "button";
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
      return b;
    };
    this.build = { factory: button(row, "build-factory"), hub: button(row, "build-hub") };
    this.form = el("div", "raise", this.root);
    this.form.setAttribute("role", "group");
    this.form.setAttribute("aria-label", S.work.raiseTitle);
    this.form.title = S.work.raiseHint;
    el("h3", "", this.form, S.work.raiseTitle);
    const list = (label: string) => {
      const field = el("label", "", this.form);
      el("span", "", field, label);
      const select = el("select", "", field);
      select.setAttribute("aria-label", label);
      select.addEventListener("change", () => select.blur()); // the keys belong to the map again
      return select;
    };
    this.type = list(S.work.raiseType);
    this.army = list(S.work.raiseArmy);
    this.army.addEventListener("change", () => (this.chosen = true));
    this.count = list(S.work.raiseCount);
    options(this.count, [1, 2, 3, 5].map((n) => [String(n), String(n)]));
    this.raise = button(this.form, "raise-button");
    this.raise.textContent = S.work.raiseButton;
    this.elsewhere = el("p", "raise-elsewhere muted", this.root, S.work.raiseElsewhere);
  }

  /** Offers this corps first for the next division. */
  raiseInto(corps: number) {
    this.wanted = corps;
  }

  update(store: Store, province: number) {
    const st = store.static;
    const view = store.provinces[province];
    this.root.hidden = !st?.passable(province) || !view?.own;
    if (!st || this.root.hidden) return;
    const { building } = store;
    const kinds = { factory: WorkKind.FACTORY, hub: WorkKind.HUB } as const;
    for (const key of ["factory", "hub"] as const) {
      const b = this.build[key];
      const { cmds, cost } = building.extend(kinds[key], [province]);
      const what = key === "factory" ? S.factory : S.supplyHub;
      const text = cmds.length ? S.work.extend(what, building.goal(kinds[key], province) + 1, whole(cost)) : S.work.highest(what);
      if (b.textContent !== text) b.textContent = text;
      b.title = S.work.toolHint[key];
      b.disabled = !cmds.length;
      b.onclick = () => this.send(building.extend(kinds[key], [province]).cmds);
    }
    this.form.hidden = view.hub <= 0;
    this.elsewhere.hidden = !this.form.hidden;
    if (this.form.hidden) return;
    options(this.type, st.unitTypes
      .map((u, i): [string, string, number] => [String(i), S.work.unitOption(u.name || u.key, whole(u.raiseCost)), i])
      .sort((a, b) => Number(st.unitTypes[b[2]].key === "infantry") - Number(st.unitTypes[a[2]].key === "infantry") || a[2] - b[2])
      .map(([id, text]) => [id, text]));
    options(this.army, [["0", S.independentDivision], ...store.corps().map((a, i): [string, string] => [String(a.id), S.corpsOption(i + 1, a.name)])]);
    if (this.wanted) {
      this.army.value = String(this.wanted);
      this.chosen = true;
      this.wanted = 0;
    } else if (!this.chosen) {
      const [first] = store.corps();
      if (first) this.army.value = String(first.id);
    }
    this.raise.disabled = view.inBattle;
    this.raise.title = view.inBattle ? S.work.halted : S.work.raiseHint;
    this.raise.onclick = () => {
      const count = Number(this.count.value);
      this.count.value = "1"; // the type and the corps are worth keeping for the next one, the number is not
      this.send([{ case: "raise", value: { province, unitType: Number(this.type.value), armyId: Number(this.army.value), count } }]);
    };
  }
}
