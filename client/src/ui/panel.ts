// Side panel: the selected divisions, or the clicked province.

import { Halt, Shortage } from "../gen/sandtable/v1/sandtable_pb";
import { factionColor } from "../render";
import type { Division, Store } from "../store";
import { S } from "../strings";
import { el, swatch, whole } from "./dom";

export interface PanelActions {
  /** Select only this division. */
  selectDivision(id: number): void;
  /** Take back the orders given to the selected divisions themselves (docs/attack-lines-plan.md section 5.8). */
  cancelOrders(): void;
}

const num = (n: number) => n.toLocaleString("ko-KR");

export class InfoPanel {
  readonly root: HTMLElement;

  constructor(
    parent: HTMLElement,
    private readonly actions: PanelActions,
  ) {
    this.root = el("aside", "panel", parent);
    this.root.hidden = true;
  }

  update(store: Store, selected: ReadonlySet<number>, province: number) {
    const st = store.static;
    this.root.replaceChildren();
    const divs = [...selected].map((id) => store.division(id)).filter((d): d is Division => !!d);
    if (!st || (divs.length === 0 && (province < 0 || province >= st.provinces.length))) {
      this.root.hidden = true;
      return;
    }
    this.root.hidden = false;
    if (divs.length === 1) this.division(store, divs[0]);
    else if (divs.length > 1) this.divisionList(store, divs);
    else this.province(store, province);
    if (divs.some((d) => d.own && !d.retreating)) {
      const b = el("button", "cancel-orders", this.root);
      b.type = "button";
      b.title = S.cancelOrdersHint;
      el("span", "", b, S.cancelOrders);
      el("kbd", "", b, "S");
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
      b.addEventListener("click", () => this.actions.cancelOrders());
    }
  }

  private row(table: HTMLElement, label: string, value: string | HTMLElement) {
    el("dt", "", table, label);
    const dd = el("dd", "", table);
    if (typeof value === "string") dd.textContent = value;
    else dd.appendChild(value);
    return dd;
  }

  private bar(value: number, max: number, cls: string): HTMLElement {
    const wrap = el("span", "meter");
    el("span", "meter-text", wrap, `${num(value)} / ${num(max)}`);
    const track = el("span", `meter-track ${cls}`, wrap);
    const fill = el("span", "meter-fill", track);
    fill.style.width = `${max > 0 ? Math.max(0, Math.min(100, (value / max) * 100)) : 0}%`;
    return wrap;
  }

  private provName(store: Store, id: number): string {
    const p = store.static?.provinces[id];
    return p ? p.name || p.key : `#${id}`;
  }

  private division(store: Store, d: Division) {
    const st = store.static!;
    const type = st.unitTypes[d.type];
    const h = el("h2", "", this.root);
    swatch(factionColor(d.faction), h);
    h.append(d.name);
    const t = el("dl", "", this.root);
    this.row(t, S.unitType, type ? type.name || type.key : "?");
    if (type) this.row(t, S.unitStats, S.statsLine(type.attack, type.defense, type.speed));
    this.row(t, S.location, this.provName(store, d.province));
    this.row(t, S.strength, this.bar(d.strength, type?.maxStrength ?? 0, "strength"));
    this.row(t, S.org, this.bar(d.org, type?.maxOrg ?? 0, "org"));
    if (d.own) {
      this.row(t, S.supply, `${Math.round(d.supply / 10)}%`).title = S.deliveryHint;
      const dest = d.path.length > 0 ? this.provName(store, d.path[d.path.length - 1]) : store.attacks(d) ? S.inBattle : S.holding;
      this.row(t, S.destination, dest);
      const army = store.army(d.army);
      this.row(t, S.army, army ? army.name : S.noArmy);
      if (army) {
        this.row(t, S.post, d.post >= 0 ? this.provName(store, d.post) : S.none);
        this.row(t, S.planning, `${d.planning}%`);
      }
    }
    const state: string[] = [];
    if (d.retreating) state.push(S.retreating);
    else {
      if (store.attacks(d)) {
        const here = this.provName(store, d.province);
        const next = d.path.at(0);
        const leaving = next !== undefined && store.provinces[next]?.controller === d.faction;
        if (next === undefined) state.push(S.attacking(here));
        else state.push((leaving ? S.withdrawing : S.attackingThrough)(here, this.provName(store, next)));
      }
      if (d.halt !== Halt.UNSPECIFIED) state.push(S.halt[d.halt](this.provName(store, d.path[0])));
    }
    if (state.length) el("p", "status-line", this.root, state.join(" · "));
    if (d.own && d.shortage !== Shortage.UNSPECIFIED) el("p", "status-line shortage", this.root, S.shortage[d.shortage]);
  }

  private divisionList(store: Store, divs: Division[]) {
    el("h2", "", this.root, S.selectedCount(divs.length));
    const ul = el("ul", "divlist", this.root);
    for (const d of divs) this.divisionItem(store, ul, d);
  }

  private divisionItem(store: Store, ul: HTMLElement, d: Division) {
    const li = el("li", d.own ? "own" : "", ul);
    swatch(factionColor(d.faction), li);
    const type = store.static!.unitTypes[d.type];
    el("span", "name", li, d.name);
    const bars = el("span", "minibars", li);
    const s = el("span", "mini strength", bars);
    s.style.width = `${type?.maxStrength ? (100 * d.strength) / type.maxStrength : 0}%`;
    const o = el("span", "mini org", bars);
    o.style.width = `${type?.maxOrg ? (100 * d.org) / type.maxOrg : 0}%`;
    if (d.retreating) li.classList.add("retreating");
    if (d.own) {
      li.tabIndex = 0;
      li.title = d.name;
      li.addEventListener("click", () => this.actions.selectDivision(d.id));
      li.addEventListener("keydown", (e) => {
        if (e.key === "Enter") this.actions.selectDivision(d.id);
      });
    }
  }

  private province(store: Store, id: number) {
    const st = store.static!;
    const p = st.provinces[id];
    const view = store.provinces[id];
    const terrain = st.terrains[p.terrain];
    const ctl = view ? st.faction(view.controller) : undefined;
    const h = el("h2", "", this.root);
    if (terrain?.passable !== false) swatch(factionColor(view?.controller ?? 0), h);
    // Unnamed water (the open sea) is called by its terrain rather than an internal key.
    h.append(p.name || (terrain?.passable === false ? terrain.name || terrain.key : p.key));
    const t = el("dl", "", this.root);
    const tname = terrain ? terrain.name || terrain.key : "?";
    this.row(t, S.terrain, terrain?.passable === false ? `${tname} · ${S.impassable}` : tname);
    this.row(t, S.controller, ctl ? ctl.name || ctl.key : S.none);
    if (p.vp > 0) this.row(t, S.victoryPoints, String(p.vp));
    if (view) this.facilities(store, t, id);
    const capital = st.capitalOf(id);
    if (capital) el("p", "status-line", this.root, S.capitalOf(capital.name || capital.key));
    if (store.inFog(id)) {
      el("p", "status-line muted", this.root, S.outOfSight);
      return; // nothing more is known about a province in the fog
    }
    if (view?.inBattle) el("p", "status-line battle", this.root, S.inBattle);
    const here = store.divisionsIn(id);
    const attackers = here.filter((d) => store.attacks(d));
    const list = (title: string, divs: Division[]) => {
      if (divs.length === 0) return;
      el("h3", "", this.root, `${title} ${divs.length}`);
      const ul = el("ul", "divlist", this.root);
      for (const d of divs) this.divisionItem(store, ul, d);
    };
    if (attackers.length === 0) return list(S.divisionsHere, here);
    list(S.defenders, here.filter((d) => !d.retreating && !store.attacks(d)));
    list(S.attackers, attackers);
    list(S.retreating, here.filter((d) => d.retreating));
  }

  /** Levels are public; the rest only shows for the player's own provinces. */
  private facilities(store: Store, t: HTMLElement, id: number) {
    const { economy } = store.static!;
    const view = store.provinces[id];
    const own = view.own;
    if (view.factory > 0) {
      this.row(t, S.factory, S.output(view.factory, whole(economy.factoryOutput[view.factory - 1] ?? 0)));
    }
    if (view.hub > 0) this.row(t, S.supplyHub, S.level(view.hub));
    if (!own) return;
    if (view.hub > 0) {
      this.row(t, S.stockpile, this.bar(Math.floor(own.stock), economy.hubStorage[view.hub - 1] ?? 0, "stock"));
      const most = economy.hubThroughput[view.hub - 1] ?? 0;
      this.row(t, S.throughput, this.bar(Math.ceil(own.load), most, "load")).title = S.throughputHint;
    }
    const hub = own.zone >= 0 ? S.zoneValue(this.provName(store, own.zone), own.gathering / 10) : S.noZone;
    if (view.factory > 0 || own.zone !== id) this.row(t, S.zone, hub);
    this.row(t, S.deliveryHere, `${own.delivery / 10}%`).title = S.deliveryHint;
    for (const r of store.rails) {
      if (r.a !== id && r.b !== id) continue;
      const state = store.railState(r);
      const load = S.railLoad(whole(Math.abs(r.flow ?? 0)), whole(store.railCapacity(r)));
      const note = state ? S.railState[state] : "";
      const dd = this.row(t, S.railTo(this.provName(store, r.a === id ? r.b : r.a)), note ? `${load} · ${note}` : load);
      if (state) dd.className = `rail-${state}`;
    }
    if (view.inBattle && (view.hub > 0 || view.factory > 0)) {
      el("p", "status-line shortage", this.root, view.hub > 0 ? S.halted : S.factoryHalted);
    }
  }
}
