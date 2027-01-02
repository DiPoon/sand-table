// Side panel: the selected divisions, or the clicked province.

import { Halt, WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import { Lack } from "../gen/sandtable/v1/staff_pb";
import { fullText, haltText, lackText, portHint, shortIn, urgent } from "../lack";
import { stopsOf } from "../ops";
import { factionColor } from "../render";
import { type Division, isFullWay, type Store, tearsDown, type Traffic, type Work } from "../store";
import { placeName } from "../names";
import { fleetName } from "../charge";
import { FLEET, fleetNumber, fleetOf, isFleet, type Sorties, vacantFleets, watchFacts, wholeFleets } from "../fleets";
import { countOf, doing, gatheredBy, leftOut, portOf } from "../roster";
import { S } from "../strings";
import { repairedFrom } from "../works";
import { el, Press, swatch, whole } from "./dom";
import { drag } from "./drag";
import { HolderList, splitNote } from "./party";
import { Roster, type RosterActions } from "./roster";
import { SiteControls, type SiteActions } from "./site";
import { jobName, jobStatus } from "./works";

export interface PanelActions extends RosterActions, SiteActions {
  /** Select only this division. With `add` (Ctrl or Shift) add it to the others, or take it out. */
  selectDivision(id: number, add: boolean): void;
  /** Select all own divisions in a province. With `add` (Ctrl or Shift) together with the others. */
  selectHere(province: number, add: boolean): void;
  /** Take back the orders given to the selected divisions themselves (docs/attack-lines-plan.md section 5.8). */
  cancelOrders(): void;
  /** Have the fleets picked keep the sea lanes, or no more if all of them do. */
  watch(): void;
  /** The pointer is on the button for it, or has left it. */
  aimWatch(on: boolean): void;
  /** Put the selected divisions in a corps: its ID, 0 for none, "new" to found one. */
  assign(corps: number | "new"): void;
  /** Give divisions or warships that are in no corps to somebody else who leads the nation. */
  giveUnits(divisions: number[], seat: number): void;
}

/** How many provinces products come from, or go to, are named. */
const MOST_TRAFFIC = 5;

/** The choice shown while the selected divisions are in different corps. */
const MIXED = "mixed";

const num = (n: number) => n.toLocaleString("ko-KR");

/** Fills a list to choose from, if it holds others: one that stays the same can stay open. */
function offer(list: HTMLSelectElement, items: [value: string, text: string][], disabled: (value: string) => boolean) {
  const key = JSON.stringify(items);
  if (key === list.dataset.items) return;
  list.dataset.items = key;
  list.replaceChildren();
  for (const [value, text] of items) {
    const option = el("option", "", list, text);
    option.value = value;
    option.disabled = disabled(value);
  }
}

export class InfoPanel {
  /** The whole panel. */
  readonly box: HTMLElement;
  /** What a province is called and what stands there. It has as many rows from one view to the next. */
  private readonly head: HTMLElement;
  /** The divisions in a province. Below what can be done there: they come and go, and would move it. */
  private readonly here: HTMLElement;
  /** What is written anew with every view, with rows that come and go: below all that can be pressed. */
  private readonly root: HTMLElement;
  /** Stays in place while game ticks arrive, so that an open list and a click in progress survive them. */
  private readonly controls: HTMLElement;
  private readonly corps: HTMLSelectElement;
  private readonly press: Press;

  constructor(
    parent: HTMLElement,
    private readonly actions: PanelActions,
    private readonly sorties: Sorties,
  ) {
    this.box = el("aside", "panel", parent);
    this.box.hidden = true;
    this.head = el("div", "panel-head", this.box);
    this.site = new SiteControls(this.box, actions);
    this.here = el("div", "panel-here", this.box);
    this.root = el("div", "panel-body", this.box);
    // While a button is down nothing in the whole panel is drawn, so that it stays under the pointer.
    this.press = new Press(this.box);
    this.roster = new Roster(this.box, actions);
    this.controls = el("div", "division-controls", this.box);
    const label = el("label", "assign", this.controls, S.assign);
    this.corps = el("select", "", label);
    this.corps.title = S.assignHint;
    this.corps.onchange = () => {
      const { value } = this.corps;
      this.corps.blur(); // the keys belong to the map again
      if (value !== MIXED) actions.assign(value === "new" ? "new" : Number(value));
    };
    const fleets = el("label", "assign", this.controls, S.assignFleet);
    this.fleet = el("select", "", fleets);
    this.fleet.title = S.assignFleetHint;
    this.fleet.onchange = () => {
      const { value } = this.fleet;
      this.fleet.blur();
      if (value !== MIXED) actions.assign(Number(value));
    };
    const w = el("button", "watch-lanes", this.controls);
    w.type = "button";
    this.watchText = el("span", "", w);
    el("kbd", "", w, S.lanes.key);
    w.addEventListener("pointerdown", (e) => e.preventDefault());
    w.addEventListener("click", () => this.actions.watch());
    w.addEventListener("pointerenter", () => this.actions.aimWatch(true));
    w.addEventListener("pointerleave", () => this.actions.aimWatch(false));
    this.watch = w;
    this.facts = el("div", "watch-facts", this.controls);
    const b = el("button", "cancel-orders", this.controls);
    b.type = "button";
    b.title = S.cancelOrdersHint;
    el("span", "", b, S.cancelOrders);
    el("kbd", "", b, S.runKeys.cancel);
    b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
    b.addEventListener("click", () => this.actions.cancelOrders());
    this.cancel = b;
    this.holder = new HolderList(this.controls);
  }

  private readonly holder: HolderList;

  private readonly site: SiteControls;
  private readonly roster: Roster;
  /** Whether it lists the divisions of a corps, rather than show a province or the divisions picked on the map. */
  listing = false;
  private readonly fleet: HTMLSelectElement;
  private readonly watch: HTMLButtonElement;
  private readonly watchText: HTMLElement;
  private readonly facts: HTMLElement;
  private ofShips = false; // the list is of warships

  /** The picked divisions were moved to another corps. */
  moved() {
    this.roster.moved();
  }

  /** Whether it lists this division among those of a corps. */
  lists(division: number): boolean {
    return this.listing && this.roster.has(division);
  }
  private selected: ReadonlySet<number> = new Set();

  private readonly cancel: HTMLButtonElement;

  private assignment(store: Store, divs: Division[]) {
    const { plans } = store;
    const items: [string, string][] = [["0", S.independentDivision]];
    plans.lineup().forEach(({ id, place }) => {
      const army = store.army(id);
      const holder = army && store.holderOf(army);
      items.push([String(id), S.corpsOption(place, army?.name ?? S.foundingCorps) + (holder ? ` · ${holder.name}` : "")]);
    });
    const next = plans.next();
    if (next) items.push(["new", S.newCorps(next)]);
    const now = new Set(divs.map((d) => plans.corpsOf(d)));
    if (now.size > 1) items.unshift([MIXED, S.mixedCorps]);
    offer(this.corps, items, (value) => value === MIXED || Number(value) < 0);
    this.corps.value = now.size > 1 ? MIXED : String([...now][0] ?? "");
  }

  /** The fleets that the picked warships can go to. */
  private joinFleet(store: Store, ships: Division[]) {
    const items: [string, string][] = [[String(FLEET), S.noFleet]];
    for (const { number } of store.fleets) items.push([String(FLEET + number), S.fleetOption(number)]);
    const next = vacantFleets(store)[0];
    if (next) items.push([String(FLEET + next), S.newFleet(next)]);
    const now = new Set(ships.map((d) => fleetOf(store, d)));
    if (now.size > 1) items.unshift([MIXED, S.mixedFleets]);
    offer(this.fleet, items, (value) => value === MIXED);
    this.fleet.value = now.size > 1 ? MIXED : String([...now][0] ?? "");
  }

  /** `corps` is the one new divisions are offered to first, or 0. `listed` are those whose divisions to list, unless there is a province. */
  update(store: Store, selected: ReadonlySet<number>, province: number, corps: number, listed: readonly number[]) {
    this.listing = this.roster.update(store, province < 0 ? listed : [], selected);
    this.ofShips = this.listing && isFleet(listed[0]);
    this.box.classList.toggle("listing", this.listing);
    this.root.hidden = this.listing;
    this.press.redraw(() => this.draw(store, selected, province, corps));
  }

  private draw(store: Store, selected: ReadonlySet<number>, province: number, corps: number) {
    const st = store.static;
    this.root.replaceChildren();
    this.head.replaceChildren();
    this.here.replaceChildren();
    const divs = [...selected].map((id) => store.division(id)).filter((d): d is Division => !!d);
    if (!st || (divs.length === 0 && !this.listing && (province < 0 || province >= st.provinces.length))) {
      this.box.hidden = true;
      this.site.hide();
      return;
    }
    this.box.hidden = false;
    this.selected = selected;
    // Divisions picked from the list of a province leave the list open for the next one.
    if (province >= 0) this.province(store, province);
    else if (this.listing) this.selected = selected;
    else if (divs.length === 1) this.division(store, divs[0]);
    else this.divisionList(store, divs);
    if (province >= 0) this.site.update(store, province, corps);
    else this.site.hide();
    const own = divs.filter((d) => d.own);
    // Under a list they stay: coming up with the first division picked, they
    // would cover its row and take the second click of a double one.
    this.controls.hidden = !own.length && !this.listing;
    this.controls.inert = !own.length;
    const troops = own.filter((d) => !store.isShip(d)); // warships join no corps
    const ships = own.filter((d) => store.isShip(d));
    this.corps.parentElement!.hidden = this.ofShips || (own.length > 0 && !troops.length);
    this.fleet.parentElement!.hidden = !this.corps.parentElement!.hidden; // of a mixed selection the divisions
    if (!this.fleet.parentElement!.hidden) this.joinFleet(store, ships);
    const whole = troops.length ? [] : wholeFleets(store, ships.map((d) => d.id)).fleets;
    const fleets = store.fleets.filter((f) => whole.includes(f.number));
    this.watch.hidden = !fleets.length;
    if (fleets.length) {
      const on = fleets.every((f) => f.watch);
      this.watchText.textContent = on ? S.lanes.stop : S.lanes.start;
      this.watch.title = on ? S.lanes.stopHint : S.lanes.hint;
      this.watch.setAttribute("aria-pressed", String(on));
    }
    this.facts.replaceChildren();
    for (const fleet of fleets) {
      for (const text of watchFacts(store, fleet, this.sorties)) el("div", "", this.facts, fleets.length > 1 ? `${S.fleet(fleet.number)} · ${text}` : text);
    }
    if (troops.length || this.listing) this.assignment(store, troops);
    // What somebody else leads is there to be looked at.
    const theirs = own.length > 0 && own.every((d) => !store.isMine(d));
    this.controls.classList.toggle("led-by-several", theirs);
    this.corps.parentElement!.inert = this.fleet.parentElement!.inert = this.cancel.inert = theirs;
    this.holder.update(store, own.every((d) => !store.army(d.army)) ? own.map((d) => store.holderOf(d)) : [], (seat) => this.actions.giveUnits(own.map((d) => d.id), seat), splitNote(store, (d) => own.includes(d)));
    this.cancel.hidden = !this.listing && own.every((d) => d.retreating) && !fleets.some((f) => f.watch);
    this.cancel.title = troops.length || !ships.length ? S.cancelOrdersHint : S.cancelShipsHint;
    this.roster.uncovered();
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
    return placeName(store.static, id);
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
      const stops = d.waypoints.length ? stopsOf(store, d) : d.path.slice(-1);
      const dest = stops.length ? stops.map((p) => this.provName(store, p)).join(" → ") : store.attacks(d) ? S.inBattle : S.holding;
      this.row(t, S.destination, dest);
      const army = store.army(d.army);
      if (store.isShip(d)) this.row(t, S.assignFleet, S.fleet(fleetOf(store, d) === FLEET ? 0 : fleetName(fleetNumber(fleetOf(store, d)))));
      else this.row(t, S.army, army ? army.name : S.noArmy);
      const holder = store.holderOf(d);
      if (holder) this.row(t, S.charge.holder, holder.name);
      if (army && !holder) this.row(t, S.post, d.post >= 0 ? this.provName(store, d.post) : S.none);
    }
    const state: string[] = [];
    const { what } = doing(store, d);
    if (d.own && what === "sailing") state.push(S.crossing);
    else if (d.own && what === "adrift") state.push(S.adrift);
    else if (what === "waiting" || what === "others") state.push(S.awaits);
    else if (d.own && what === "unfit") state.push(S.unfit(this.provName(store, d.path[0])));
    else if (d.own && what === "damaged") state.push(S.damaged);
    else if (d.own && store.isShip(d) && what === "recovering") state.push(S.mending(this.provName(store, portOf(store, d))));
    else if (d.retreating) state.push(S.retreating);
    else {
      if (store.attacks(d)) {
        const here = this.provName(store, d.province);
        const next = d.path.at(0);
        const leaving = next !== undefined && store.provinces[next]?.controller === d.faction;
        if (next === undefined) state.push(S.attacking(here));
        else state.push((leaving ? S.withdrawing : S.attackingThrough)(here, this.provName(store, next)));
      }
      if (d.halt !== Halt.UNSPECIFIED) state.push(haltText(store, d));
    }
    if (leftOut(store, d)) state.push(S.standsApart(this.provName(store, gatheredBy(store, d)!.at)));
    if (d.raided) state.push(S.raiding);
    if (d.own && store.isWeary(d)) state.push(S.weary);
    if (state.length) el("p", "status-line", this.root, state.join(" · "));
    if (d.lack !== Lack.UNSPECIFIED) {
      // Red only where there is something to do about it.
      el("p", urgent(store, d) ? "status-line shortage" : "status-line", this.root, lackText(store, d));
    }
  }

  private divisionList(store: Store, divs: Division[]) {
    el("h2", "", this.root, divs.some((d) => store.isShip(d)) ? S.unitsSelected(divs.length) : S.selectedCount(divs.length));
    const ul = el("ul", "divlist", this.root);
    for (const d of divs) this.divisionItem(store, ul, d);
  }

  /** One press for all of the player's divisions in a province, to put them in a corps together. */
  private pickAll(store: Store, province: number, ids: number[]) {
    if (ids.length < 2) return;
    const b = el("button", "pick-here", this.here, S.pickHere(ids.length));
    b.type = "button";
    b.title = S.pickHereHint;
    b.setAttribute("aria-pressed", String(ids.every((id) => this.selected.has(id))));
    b.addEventListener("click", (e) => this.actions.selectHere(province, e.shiftKey || e.ctrlKey || e.metaKey));
    this.draggable(store, b, ids);
  }

  /** A press on this that moves on drags these divisions to the card of a corps, or all that are selected if they are among them. */
  private draggable(store: Store, e: HTMLElement, ids: number[]) {
    e.addEventListener("pointerdown", (press) => {
      if (press.button !== 0 || press.ctrlKey || press.metaKey || press.shiftKey) return;
      drag(press, {
        begin: () => {
          if (!ids.every((id) => this.selected.has(id))) this.actions.pick(ids);
          const all = [...this.selected];
          return all.length > 1 ? countOf(store, all.map((id) => store.division(id)!)) : store.division(ids[0])?.name ?? "";
        },
        accepts: (corps) => [...this.selected].map((id) => store.division(id)!)
          .some((d) => !store.isShip(d) && store.plans.corpsOf(d) !== corps),
        released: () => {
          // Let go on the row it came from, it is no click.
          const over = new AbortController();
          window.addEventListener("click", (click) => click.stopPropagation(), { capture: true, signal: over.signal });
          setTimeout(() => over.abort());
        },
        drop: (corps) => this.actions.assign(corps),
      });
    });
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
    if (this.selected.has(d.id)) li.classList.add("selected");
    if (d.own) {
      li.tabIndex = 0;
      li.title = d.name;
      li.addEventListener("click", (e) => this.actions.selectDivision(d.id, e.shiftKey || e.ctrlKey || e.metaKey));
      li.addEventListener("keydown", (e) => {
        if (e.key === "Enter") this.actions.selectDivision(d.id, false);
      });
      if (store.isMine(d)) this.draggable(store, li, [d.id]);
    }
  }

  private province(store: Store, id: number) {
    const st = store.static!;
    const p = st.provinces[id];
    const view = store.provinces[id];
    const terrain = st.terrains[p.terrain];
    const ctl = view ? st.faction(view.controller) : undefined;
    const h = el("h2", "", this.head);
    const sea = st.isSea(id);
    if (terrain?.passable !== false) swatch(factionColor(view?.controller ?? 0), h);
    h.append(this.provName(store, id));
    const t = el("dl", "", this.head);
    const tname = terrain ? terrain.name || terrain.key : "?";
    this.row(t, S.terrain, terrain?.passable === false && !sea ? `${tname} · ${S.impassable}` : tname);
    if (!sea) this.row(t, S.controller, ctl ? ctl.name || ctl.key : S.none); // the sea is nobody's
    if (view) this.facilities(store, t, id);
    const lost = store.lostAt(id);
    if (sea && store.supply.forbidden.includes(id)) this.row(t, S.waters.row, S.waters.closed);
    if (sea) this.row(t, S.lostHere, lost > 0 ? whole(Math.ceil(lost)) : S.none).title = S.lostHereHint;
    if (store.inFog(id)) {
      el("p", "status-line muted", this.root, S.outOfSight);
      return; // nothing more is known about a province in the fog
    }
    if (view?.inBattle) el("p", "status-line battle", this.root, S.inBattle);
    const here = store.divisionsIn(id);
    this.pickAll(store, id, here.filter((d) => store.isMine(d)).map((d) => d.id));
    const attackers = here.filter((d) => store.attacks(d));
    const list = (title: string, divs: Division[]) => {
      if (divs.length === 0) return;
      el("h3", "", this.here, `${title} ${divs.length}`);
      const ul = el("ul", "divlist", this.here);
      for (const d of divs) this.divisionItem(store, ul, d);
    };
    if (attackers.length === 0) return list(sea ? S.unitsHere : S.divisionsHere, here);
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
    if (view.hub > 0) {
      const port = store.static!.isHarbor(id);
      const guarded = !own || store.divisionsIn(id).some((d) => d.own && !d.retreating);
      const row = this.row(t, S.supplyHub, [S.level(view.hub), ...(port ? [S.port, ...(guarded ? [] : [S.unguarded])] : [])].join(" · "));
      if (port) row.title = S.portHint;
    }
    if (!own) return;
    this.row(t, S.stockpile, this.bar(Math.floor(own.stock), store.storage(view), "stock"));
    t = el("dl", "", this.root);
    const used = this.used(store, id);
    if (used) this.row(t, S.usedHere, used);
    const full = fullText(store, id);
    if (full) el("p", "status-line shortage full-here", this.root, full);
    const short = shortIn(store, id);
    for (const { why, divisions, urgent } of short) {
      el("p", urgent ? "status-line shortage" : "status-line", this.root, S.shortHere(divisions, why));
    }
    const hint = portHint(store, id);
    if (hint && short.every(({ why }) => !why.includes(hint))) el("p", "status-line", this.root, hint);
    const lost = store.lostTo(id);
    if (lost > 0) {
      const row = this.row(t, S.lostTo, whole(Math.ceil(lost)));
      row.className = "lost-to";
      row.title = S.lostToHint;
    }
    const { coming, going } = store.traffic(id);
    this.traffic(store, S.coming, "coming", coming, S.from);
    this.traffic(store, S.going, "going", going, S.to);
    const jobs = store.building.jobs([...store.building.current(), ...store.building.leftovers()].filter((w) => w.province === id || (w.other === id && w.other > 0)));
    if (jobs.length) {
      el("h3", "", this.root, S.work.works);
      const ul = el("ul", "joblist", this.root);
      for (const job of jobs) {
        const li = el("li", "", ul);
        const name = el("span", "", li, jobName(store, job));
        if (store.building.byList(job.works[0])) el("span", "by-list", name, S.work.byList);
        const { text, urgent } = jobStatus(store, job);
        const done = tearsDown(job.works[0].kind) ? "" : `${Math.floor((100 * job.done) / Math.max(1, job.total))}% · `;
        el("span", urgent ? "job-status shortage" : "job-status", li, done + text);
      }
    }
    for (const r of store.rails) {
      if ((r.a !== id && r.b !== id) || r.level === 0) continue;
      const state = store.railState(r);
      const load = S.railLoad(whole(Math.abs(r.flow ?? 0)), whole(store.railCapacity(r)));
      const note = state ? S.railState[state] : "";
      const dd = this.row(el("div", "way", t), S.railTo(this.provName(store, r.a === id ? r.b : r.a)), note ? `${load} · ${note}` : load);
      if (state) dd.className = `rail-${state}`;
    }
    // Ways without a railway, and over the sea, where something goes along them.
    for (const s of store.segments) {
      if (s.railway || (s.a !== id && s.b !== id)) continue;
      const full = isFullWay(s.flow, s.capacity);
      const load = S.railLoad(whole(Math.abs(s.flow)), whole(s.capacity));
      const dd = this.row(el("div", "way", t), (s.sea ? S.laneTo : S.roadTo)(this.provName(store, s.a === id ? s.b : s.a)), full ? `${load} · ${S.railState.full}` : load);
      if (full) dd.className = "rail-full";
    }
    if (view.inBattle && (view.hub > 0 || view.factory > 0)) {
      el("p", "status-line shortage", this.root, view.hub > 0 ? S.halted : S.factoryHalted);
    }
  }

  /** What went to divisions, building and new divisions in a province in the last tick, in words. */
  private used(store: Store, id: number): string {
    const repaired = repairedFrom(store, id);
    // A railway takes from the end that had more. Where what it took leaves that open, both ends tell it.
    const stock = (p: number) => store.provinces[p]?.own?.stock ?? 0;
    const here = (w: Work) => {
      if (w.kind !== WorkKind.RAIL) return w.province === id;
      const other = w.province === id ? w.other : w.other === id ? w.province : -1;
      return other >= 0 && stock(id) + w.received >= stock(other);
    };
    const [built, mustered] = [false, true].map((raise) => store.works
      .filter((w) => here(w) && (w.kind === WorkKind.RAISE) === raise)
      .reduce((n, w) => n + w.received, 0));
    const text = S.used(whole(repaired), whole(built), whole(mustered));
    return text && S.usedRate(text);
  }

  /** Where products come from, or go to. */
  private traffic(store: Store, title: string, cls: string, list: Traffic[], name: (province: string) => string) {
    if (!list.length) return;
    el("h3", "", this.root, title);
    const ul = el("ul", `traffic ${cls}`, this.root);
    for (const { other, moved, left, lost, gathers } of list.slice(0, MOST_TRAFFIC)) {
      const li = el("li", "", ul);
      el("span", "", li, name(this.provName(store, other)));
      if (gathers) {
        el("span", "job-status", li, S.trafficGathers);
        li.title = S.trafficGathersHint;
        continue;
      }
      const rest = whole(Math.ceil(left));
      el("span", "job-status", li, moved > 0 ? S.trafficMoved(whole(moved), rest) : S.trafficWaits(rest));
      if (lost > 0) el("span", "job-status shortage", li, S.trafficLost(whole(Math.ceil(lost))));
    }
    if (list.length > MOST_TRAFFIC) el("li", "muted", ul, S.trafficMore(list.length - MOST_TRAFFIC));
  }
}
