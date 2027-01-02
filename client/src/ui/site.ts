// What the player can build, raise, tear down and pile up in the province whose panel is
// open. Its lists and buttons stay in place while game ticks arrive.

import { WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import type { Store } from "../store";
import { S } from "../strings";
import type { BuildKind, WorksCommand } from "../works";
import { heldUp, insteadOf, isPortClosed } from "../waters";
import { placeName } from "../names";
import { shutHint } from "../lack";
import { el, setText, whole } from "./dom";
import { provinceName } from "./works";

export interface SiteActions {
  /** Build or raise something. */
  works(cmds: WorksCommand[]): void;
  /** Tear down a facility, or the railway to another province. The player is asked once more. */
  raze(kind: BuildKind, province: number, other: number): void;
  /** Pile up products in a province before most others, or no longer. */
  rally(province: number, on: boolean): void;
  /** Send no supplies to a port or from it by ship, or do so again. */
  closePort(province: number, on: boolean): void;
}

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

/** How many can be raised at once. */
const COUNTS = [1, 2, 3, 5].map((n): [string, string] => [String(n), String(n)]);

export class SiteControls {
  readonly root: HTMLElement;
  private readonly build: Record<"factory" | "hub", HTMLButtonElement>;
  private readonly form: HTMLElement;
  private readonly type: HTMLSelectElement;
  private readonly army: HTMLSelectElement;
  private readonly count: HTMLSelectElement;
  private readonly raise: HTMLButtonElement;
  private readonly shipyard: HTMLElement;
  private readonly ships: HTMLSelectElement;
  private readonly ship: HTMLButtonElement;
  private readonly byHand: HTMLElement;
  private readonly elsewhere: HTMLElement;
  private readonly rally: HTMLButtonElement;
  private readonly lanes: HTMLButtonElement;
  /** Why no ship gets to it. */
  private readonly shut: HTMLElement;
  private readonly razing: HTMLDetailsElement;
  private readonly razes: HTMLElement;
  /** The province and the selected corps the list of corps was last set for. */
  private setFor = "";
  /** The corps the player last chose to raise for, and when it was founded: a new one can have the ID of one that was dissolved. */
  private chosen = { id: 0, founded: 0 };

  constructor(parent: HTMLElement, private readonly actions: SiteActions) {
    this.root = el("div", "site-controls", parent);
    this.root.hidden = true;
    const button = (where: HTMLElement, cls: string) => {
      const b = el("button", cls, where);
      b.type = "button";
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
      return b;
    };
    const stores = el("div", "site-stores", this.root);
    this.rally = button(stores, "rally");
    this.rally.textContent = S.rally;
    this.lanes = button(stores, "port-lanes");
    this.lanes.title = S.waters.portHint;
    this.shut = el("div", "port-shut", this.root);
    const row = el("div", "site-build", this.root);
    this.build = { factory: button(row, "build-factory"), hub: button(row, "build-hub") };
    this.form = el("div", "raise", this.root);
    this.form.setAttribute("role", "group");
    this.form.setAttribute("aria-label", S.work.raiseTitle);
    this.form.title = S.work.raiseHint;
    el("h3", "", this.form, S.work.raiseTitle);
    const list = (label: string, parent = this.form) => {
      const field = el("label", "", parent);
      el("span", "", field, label);
      const select = el("select", "", field);
      select.setAttribute("aria-label", label);
      select.addEventListener("change", () => select.blur()); // the keys belong to the map again
      return select;
    };
    this.type = list(S.work.raiseType);
    this.army = list(S.work.raiseArmy);
    const last = el("div", "raise-last", this.form);
    this.count = list(S.work.raiseCount, last);
    options(this.count, COUNTS);
    this.raise = button(last, "raise-button");
    this.raise.textContent = S.work.raiseButton;
    this.shipyard = el("div", "shipyard", this.root);
    this.ships = el("select", "", this.shipyard);
    this.ships.setAttribute("aria-label", S.work.shipCount);
    this.ships.title = S.work.shipCount;
    options(this.ships, COUNTS);
    this.ship = button(this.shipyard, "raise-ship");
    this.ship.title = S.work.shipHint;
    this.byHand = el("p", "raise-elsewhere muted", this.root, S.work.shipByHand);
    this.elsewhere = el("p", "raise-elsewhere muted", this.root, S.work.raiseElsewhere);
    this.razing = el("details", "site-raze", this.root);
    const summary = el("summary", "", this.razing, S.work.raze);
    summary.title = S.work.razeHint;
    // The key that opens it belongs to the map: a click does not keep the focus here.
    summary.addEventListener("pointerdown", (e) => e.preventDefault());
    this.razes = el("div", "site-razes", this.razing);
    this.others = el("p", "site-others muted", parent);
    this.others.hidden = true;
  }

  private readonly others: HTMLElement;

  hide() {
    this.root.hidden = this.others.hidden = true;
    this.setFor = "";
    this.razing.open = false;
  }

  /** `corps` is the one that is selected, or 0. */
  update(store: Store, province: number, corps: number) {
    const st = store.static;
    const view = store.provinces[province];
    const ours = !!st?.passable(province) && !!view?.own;
    const holder = store.worksHolder();
    this.root.hidden = !ours || holder !== null;
    this.others.hidden = !ours || !holder;
    if (holder) setText(this.others, S.charge.works(holder.name));
    if (!st || this.root.hidden) return;
    const { building } = store;
    const rallied = store.supply.rally.includes(province);
    this.rally.setAttribute("aria-pressed", String(rallied));
    this.rally.title = view.hub <= 0 && view.factory > 0 ? `${S.rallyHint} · ${S.rallyFactory}` : S.rallyHint;
    this.rally.onclick = () => this.actions.rally(province, !rallied);
    const closed = isPortClosed(store, province);
    this.lanes.hidden = !store.isPort(province);
    this.lanes.setAttribute("aria-pressed", String(closed));
    setText(this.lanes, closed ? S.waters.openPort : S.waters.closePort);
    this.lanes.onclick = () => this.actions.closePort(province, !closed);
    const lacks = shutHint(store, province);
    const shut = lacks || (closed ? portClosed(store, province) : "");
    if (this.shut.textContent !== shut) {
      this.shut.replaceChildren();
      if (shut) el("p", lacks ? "status-line shortage" : "status-line", this.shut, shut);
    }
    this.updateRazes(store, province);
    const kinds = { factory: WorkKind.FACTORY, hub: WorkKind.HUB } as const;
    for (const key of ["factory", "hub"] as const) {
      const b = this.build[key];
      const { cmds, cost } = building.extend(kinds[key], [province]);
      const what = key === "factory" ? S.factory : S.supplyHub;
      const stops = building.razing(kinds[key], province);
      const more = S.work.extend(what, building.goal(kinds[key], province) + 1, whole(cost));
      const text = cmds.length ? (stops ? `${S.work.extendStops} · ${more}` : more) : S.work.highest(what);
      if (b.textContent !== text) b.textContent = text;
      b.title = stops ? S.work.extendHint : S.work.toolHint[key];
      b.disabled = !cmds.length;
      b.onclick = () => this.actions.works(building.extend(kinds[key], [province]).cmds);
    }
    this.form.hidden = view.hub <= 0;
    // Warships are built in a port alone, for no corps: there is only the number to choose.
    const naval = st.unitTypes.findIndex((u) => u.naval);
    this.shipyard.hidden = naval < 0 || !store.isPort(province);
    this.byHand.hidden = this.shipyard.hidden;
    if (!this.shipyard.hidden) {
      const label = () => {
        const count = Number(this.ships.value);
        const text = S.work.ship(count, whole(count * st.unitTypes[naval].raiseCost));
        if (this.ship.textContent !== text) this.ship.textContent = text;
      };
      label();
      this.ships.onchange = () => {
        label();
        this.ships.blur(); // the keys belong to the map again
      };
      this.ship.disabled = view.inBattle;
      this.ship.title = view.inBattle ? S.work.halted : S.work.shipHint;
      this.ship.onclick = () => {
        const count = Number(this.ships.value);
        this.ships.value = "1"; // as for divisions
        label();
        this.actions.works([{ case: "raise", value: { province, unitType: naval, armyId: 0, count } }]);
      };
    }
    this.elsewhere.hidden = !this.form.hidden;
    if (this.form.hidden) return;
    options(this.type, st.unitTypes
      .map((u, i): [string, string, number] => [String(i), S.work.unitOption(u.name || u.key, whole(u.raiseCost)), i])
      .filter(([, , i]) => !st.unitTypes[i].naval)
      .sort((a, b) => Number(st.unitTypes[b[2]].key === "infantry") - Number(st.unitTypes[a[2]].key === "infantry") || a[2] - b[2])
      .map(([id, text]) => [id, text]));
    const choose = (id: number) => {
      const of = store.corps().find((a) => a.id === id);
      this.chosen = { id: of?.id ?? 0, founded: of?.founded ?? 0 };
    };
    this.army.onchange = () => choose(Number(this.army.value));
    options(this.army, [["0", S.independentDivision], ...store.corps().map((a): [string, string] => [String(a.id), S.corpsOption(store.corpsNumber(a.id), a.name) + (store.holderOf(a) ? ` · ${store.holderOf(a)!.name}` : "")])]);
    // The selected corps, or the first one. After that it is up to the player.
    const setFor = `${province}:${corps}`;
    // What is raised by hand must not end up in another corps than the one the player chose: once that is dissolved, in none.
    const { id, founded } = this.chosen;
    const gone = id > 0 && store.corps().find((a) => a.id === id)?.founded !== founded;
    if (setFor !== this.setFor) {
      this.setFor = setFor;
      if (corps) choose(corps);
      this.army.value = String(corps || (gone ? 0 : (store.corps()[0]?.id ?? 0)));
    } else if (gone && Number(this.army.value) === id) this.army.value = "0";
    this.raise.disabled = view.inBattle;
    this.raise.title = view.inBattle ? S.work.halted : S.work.raiseHint;
    this.raise.onclick = () => {
      const count = Number(this.count.value);
      this.count.value = "1"; // the type and the corps are worth keeping for the next one, the number is not
      this.actions.works([{ case: "raise", value: { province, unitType: Number(this.type.value), armyId: Number(this.army.value), count } }]);
    };
  }

  /** A button for each thing that can be torn down here. They change only when those do. */
  private updateRazes(store: Store, province: number) {
    const things: { kind: BuildKind; other: number; what: string }[] = [
      { kind: WorkKind.FACTORY, other: 0, what: S.factory },
      { kind: WorkKind.HUB, other: 0, what: S.supplyHub },
      ...store.rails.filter((r) => r.a === province || r.b === province).map((r) => {
        const other = r.a === province ? r.b : r.a;
        return { kind: WorkKind.RAIL as const, other, what: S.railTo(provinceName(store, other)) };
      }),
    ];
    const open = things.flatMap((t) => {
      const raze = store.building.raze(t.kind, province, t.other);
      return raze ? [{ ...t, text: S.work.razeOne(t.what, raze.level) }] : [];
    });
    this.razing.hidden = !open.length;
    const key = JSON.stringify([province, ...open]);
    if (key === this.razes.dataset.key) return;
    this.razes.dataset.key = key;
    this.razes.replaceChildren();
    for (const { kind, other, text } of open) {
      const b = el("button", "raze", this.razes, text);
      b.type = "button";
      b.dataset.kind = WorkKind[kind].toLowerCase();
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
      b.onclick = () => this.actions.raze(kind, province, other);
    }
  }
}

/** That the player closed a port, and where supplies for its land go instead. */
function portClosed(store: Store, port: number): string {
  const instead = insteadOf(store, port);
  const { shut, fighting } = heldUp(store, instead);
  const open = instead.filter((p) => !shut.includes(p) && !fighting.includes(p));
  const [ports, held] = open.length ? [open, null] : fighting.length ? [fighting, "fighting" as const] : [shut, "shut" as const];
  return S.waters.portClosed(ports.map((p) => placeName(store.static, p)), held);
}
