// The divisions of the chosen corps in the side panel: pick them, drag them to
// the card of another corps, find them on the map. A view arrives several times
// a second, so the rows stay and only what is written in them changes: in those
// that are in sight, for a late match has corps of hundreds of divisions.

import { Halt, WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import { fleetNumber, isFleet } from "../fleets";
import { choose, countOf, doing, gatheredBy, kindOrder, type Section, sections, type Doing } from "../roster";
import { cutRemedy, haltText, lackText, lackWord } from "../lack";
import { placeName } from "../names";
import type { Division, Store } from "../store";
import { S } from "../strings";
import { el, Press } from "./dom";
import { drag } from "./drag";
import { jobStatus } from "./works";

export interface RosterActions {
  /** Select exactly these divisions. The list stays. */
  pick(ids: number[]): void;
  /** Put the selected divisions in a corps, 0 for none. */
  assign(corps: number): void;
  /** Bring a division to the middle of the map. */
  find(id: number): void;
}

/** Rows this far out of sight (in pixels) are laid out and kept up to date as well, so that none comes into sight empty. */
const AHEAD = 600;

/** Leaves a text alone that says the same already. */
function write(e: HTMLElement, text: string) {
  if (e.textContent !== text) e.textContent = text;
}

export class Roster {
  readonly root: HTMLElement;
  private readonly title: HTMLElement;
  private readonly count: HTMLElement;
  private readonly kinds: HTMLElement;
  /** The divisions still being raised for these corps, and what holds them up. */
  private readonly raising: HTMLElement;
  private readonly list: HTMLElement;
  private readonly press: Press;
  private readonly rows = new Map<number, HTMLElement>();
  /** The divisions whose rows are in sight, or nearly. */
  private near: ReadonlySet<number> = new Set();
  private items: HTMLElement[] = []; // of the list, from its top
  private height = 0; // of a row that was laid out
  private unseen = false; // look() found the list off the screen
  private readonly keys: string[] = []; // that scroll the list, since the last frame
  private store: Store | null = null; // of the last view drawn
  /** Those whose rows are marked. */
  private marked: ReadonlySet<number> = new Set();
  private shown = "";
  private corps = ""; // whose divisions are shown
  private heads = new Map<number, HTMLElement>(); // the names between them, if there are several
  private sections: Section[] = [];
  private divisions: Division[] = []; // of all sections, in the order of the rows
  /** Those listed by the last view, even while a press keeps the rows as they were. */
  private listed = new Set<number>();
  private selected: ReadonlySet<number> = new Set();
  private anchor = -1; // where Shift selects from
  private clicked = -1; // the row of the last click, the first of a double one; -1 beside the rows
  private dragged = false; // the click that ends a drag selects nothing
  private finding = false; // the last click was the second of a double one on the same division

  constructor(parent: HTMLElement, private readonly actions: RosterActions) {
    this.root = el("section", "roster", parent);
    this.root.hidden = true;
    this.root.setAttribute("aria-label", S.roster.title);
    const head = el("div", "roster-head", this.root);
    this.title = el("strong", "", head);
    this.count = el("span", "roster-count", head);
    this.kinds = el("div", "roster-kinds", this.root);
    this.raising = el("ul", "roster-raising", this.root);
    this.raising.setAttribute("aria-label", S.work.raising);
    this.list = el("ul", "roster-list", this.root);
    this.list.title = S.roster.hint;
    this.list.setAttribute("role", "listbox");
    this.list.setAttribute("aria-label", S.roster.title);
    this.list.setAttribute("aria-multiselectable", "true");
    this.press = new Press(this.root);
    this.list.addEventListener("scroll", () => this.look());
    new ResizeObserver(() => this.look()).observe(this.list);
    this.list.addEventListener("pointerdown", (e) => this.down(e));
    this.list.addEventListener("click", (e) => {
      const id = this.idAt(e);
      // The first click of a double one folds the orders of the corps away. The
      // list grows, and at its end another row may come under the second. But
      // once the first has been moved, or has left the list another way, the next
      // is a click of its own on the row that came up in its place.
      this.finding = e.detail > 1 && this.clicked >= 0 && this.has(this.clicked);
      if (this.finding) return;
      this.clicked = this.dragged ? -1 : id ?? -1;
      if (id === undefined || this.dragged) return;
      this.choose(id, e.ctrlKey || e.metaKey, e.shiftKey);
    });
    this.list.addEventListener("dblclick", () => {
      if (this.finding) actions.find(this.clicked);
    });
    this.list.addEventListener("keydown", (e) => {
      const id = this.idAt(e);
      if (id !== undefined && e.key === "Enter") this.choose(id, e.ctrlKey || e.metaKey, e.shiftKey);
      this.jump(e);
    });
  }

  /**
   * Finds the rows in sight, or nearly: only those are laid out, and say what is so now. A corps can
   * have thousands. An observer of each, or leaving it to the browser which to lay out, takes
   * milliseconds of every frame, also while nothing scrolls.
   */
  private look(again = true) {
    const { scrollTop, clientHeight } = this.list;
    this.unseen = !clientHeight;
    if (this.unseen) return;
    const from = this.at(scrollTop - AHEAD);
    const to = this.at(scrollTop + clientHeight + AHEAD);
    const near = new Set(this.items.slice(from, to + 1).flatMap((li) => (li.dataset.division ? Number(li.dataset.division) : [])));
    for (const id of this.near) if (!near.has(id)) this.rows.get(id)?.classList.remove("near");
    const came = [...near].filter((id) => !this.near.has(id));
    this.near = near;
    for (const id of came) {
      this.rows.get(id)!.classList.add("near");
      const d = this.store?.division(id);
      if (d?.own) this.drawRow(this.store!, d);
    }
    // The others are taken to be as high as these are, with the font of this browser.
    const [first] = near;
    const height = first === undefined ? 0 : this.rows.get(first)!.offsetHeight;
    if (!height || height === this.height) return;
    this.height = height;
    this.list.style.setProperty("--row", `${height}px`);
    if (again) this.look(false); // that moved the rows
  }

  /**
   * Home and End, and a page key held down, go there at once. The browser would glide there, up to thousands of
   * pixels from one frame to the next: it shows the list further on before look() hears of it, and only empty rows.
   */
  private jump(e: KeyboardEvent) {
    if (e.shiftKey || e.altKey || e.metaKey) return; // the browser does not scroll by these
    if (e.key !== "Home" && e.key !== "End" && !(e.repeat && /^Page(Up|Down)$/.test(e.key))) return;
    e.preventDefault();
    // Once for each frame: a key held down comes more often than a list of thousands can be laid out.
    if (this.keys.push(e.key) === 1) requestAnimationFrame(() => this.follow());
  }

  /** Goes where the keys since the last frame lead. */
  private follow() {
    const { scrollHeight, clientHeight } = this.list;
    const page = clientHeight * 0.875; // as far as the browser goes
    const end = scrollHeight - clientHeight;
    let to = this.list.scrollTop;
    for (const key of this.keys.splice(0)) {
      if (key === "Home") to = 0;
      else if (key === "End") to = end;
      else to = Math.max(0, Math.min(end, to + (key === "PageUp" ? -page : page)));
    }
    this.list.scrollTop = to;
    this.look();
  }

  /** The panel with the list is on the screen. If it was not when the rows were made, those in sight are still empty. */
  uncovered() {
    if (this.unseen) this.look();
  }

  /** The last item that begins at or above this height of the list, or else the first. */
  private at(y: number): number {
    let [low, high] = [0, this.items.length - 1];
    while (low < high) {
      const middle = Math.ceil((low + high) / 2);
      if (this.items[middle].offsetTop - this.list.offsetTop <= y) low = middle;
      else high = middle - 1;
    }
    return low;
  }

  private idAt(e: Event): number | undefined {
    const row = (e.target as HTMLElement).closest<HTMLElement>("li[data-division]");
    return row ? Number(row.dataset.division) : undefined;
  }

  private choose(id: number, add: boolean, range: boolean) {
    const order = this.divisions.map((d) => d.id);
    this.actions.pick(choose(order, this.selected, this.anchor, id, { add, range }));
    if (!range || !order.includes(this.anchor)) this.anchor = id;
  }

  /**
   * What was picked has been moved: the next click is a click of its own, whenever it comes. With
   * Shift too: the last one clicked may still be listed, in the corps it went to, and all from
   * there would take it along again.
   */
  moved() {
    this.clicked = -1;
    this.anchor = -1;
  }

  has(id: number): boolean {
    return this.listed.has(id);
  }

  private units(ids: readonly number[]): Division[] {
    return ids.flatMap((id) => this.store?.division(id) ?? []);
  }

  /** A press on a row that moves on becomes a drag of the selected divisions, or of that one if it is not among them. */
  private down(e: PointerEvent) {
    this.dragged = false;
    const id = this.idAt(e);
    if (id === undefined || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey) return;
    const d = this.store?.division(id);
    if (d && !this.store!.isMine(d)) return;
    drag(e, {
      begin: () => {
        this.dragged = true;
        const ids = this.selected.has(id) ? [...this.selected] : [id];
        if (!this.selected.has(id)) {
          this.actions.pick(ids);
          this.anchor = id;
        }
        return ids.length > 1 ? countOf(this.store!, this.units(ids)) : this.divisions.find((d) => d.id === id)?.name ?? "";
      },
      // Not where all of them are already.
      accepts: (corps) => {
        const there = this.sections.find((s) => s.corps === corps)?.divisions.map((d) => d.id);
        // Warships join no corps, and the others no fleet.
        const fitting = this.units([...this.selected]).filter((d) => this.store!.isShip(d) === isFleet(corps));
        return fitting.some((d) => !there?.includes(d.id));
      },
      drop: (corps) => this.actions.assign(corps),
    });
  }

  /** Shows the divisions of the chosen corps. False, and hidden, if there is nothing to list. */
  update(store: Store, chosen: readonly number[], selected: ReadonlySet<number>): boolean {
    const list = sections(store, chosen);
    this.listed = new Set(list.flatMap((s) => s.divisions.map((d) => d.id)));
    this.root.hidden = !list.length;
    this.press.redraw(() => this.draw(store, list, selected));
    return list.length > 0;
  }

  private draw(store: Store, list: Section[], selected: ReadonlySet<number>) {
    const st = store.static;
    if (!st) return;
    this.store = store;
    this.selected = selected;
    this.sections = list;
    this.divisions = list.flatMap((s) => s.divisions);
    const name = (corps: number) => (isFleet(corps) ? S.fleet(fleetNumber(corps)) : corps ? S.corpsOption(store.corpsNumber(corps), store.army(corps)?.name ?? "") : S.noArmy);
    const fleet = list.every((s) => isFleet(s.corps));
    write(this.title, list.length === 1 ? name(list[0].corps) : fleet ? S.fleetsSelected(list.length) : S.roster.several(list.length));
    const n = selected.size || this.divisions.length;
    write(this.count, selected.size ? (fleet ? S.shipsSelected(n) : S.selectedCount(n)) : fleet ? S.shipCount(n) : S.armyDivisions(n));
    this.drawKinds(store);
    this.drawRaising(store, list.map((s) => s.corps));

    // The rows again only when others are to be shown: they keep the place scrolled to and the pointer on them.
    const key = JSON.stringify(list.map((s) => [s.corps, ...s.divisions.map((d) => d.id)]));
    if (key !== this.shown) {
      this.shown = key;
      const items: HTMLElement[] = [];
      const heads = new Map<number, HTMLElement>();
      for (const { corps, divisions } of list) {
        if (list.length > 1) {
          const head = this.heads.get(corps) ?? el("li", "roster-corps");
          write(head, `${name(corps)} · ${isFleet(corps) ? S.shipCount(divisions.length) : S.armyDivisions(divisions.length)}`);
          heads.set(corps, head);
          items.push(head);
        }
        for (const d of divisions) items.push(this.rows.get(d.id) ?? this.row(store, d));
      }
      this.heads = heads;
      // Those of other corps are read from the top.
      const corps = list.map((s) => s.corps).join(",");
      const same = corps === this.corps;
      this.corps = corps;
      if (!same) this.anchor = -1;
      const { scrollTop } = this.list;
      this.lay(items);
      this.list.scrollTop = same ? scrollTop : 0;
      this.look();
    }
    for (const id of this.near) this.drawRow(store, store.division(id)!);
    this.mark(selected);
  }

  /**
   * Makes these the items of the list. Those that stay are left where they are: late in a match a
   * division is raised every other tick, and the browser would lay out every row for it.
   */
  private lay(items: HTMLElement[]) {
    this.items = items;
    const kept = new Set(items);
    for (const item of [...this.list.children] as HTMLElement[]) {
      if (kept.has(item)) continue;
      item.remove();
      const id = Number(item.dataset.division);
      if (this.rows.get(id) !== item) continue; // the name of a corps
      this.rows.delete(id);
    }
    this.near = new Set([...this.near].filter((id) => this.rows.has(id))); // look() finds none while the list is off the screen
    let at = this.list.firstElementChild;
    for (const item of items) {
      if (item === at) at = at.nextElementSibling;
      else this.list.insertBefore(item, at);
    }
  }

  /** Marks the rows of these, in sight or not. */
  private mark(selected: ReadonlySet<number>) {
    const before = this.marked;
    this.marked = new Set(selected); // the one given is changed in place
    for (const id of before) if (!selected.has(id)) this.rows.get(id)?.setAttribute("aria-selected", "false");
    for (const id of selected) if (!before.has(id)) this.rows.get(id)?.setAttribute("aria-selected", "true");
  }

  /** How many of each type there are. A click selects them all, with Ctrl on top of the others. */
  private drawKinds(store: Store) {
    const counts = new Map<number, number>();
    for (const d of this.divisions) counts.set(d.type, (counts.get(d.type) ?? 0) + 1);
    const types = [...counts.keys()].sort((a, b) => kindOrder(store, a) - kindOrder(store, b));
    const key = types.join(",");
    if (key !== this.kinds.dataset.types) {
      this.kinds.dataset.types = key;
      this.kinds.replaceChildren();
      for (const type of types) {
        const b = el("button", "", this.kinds);
        b.type = "button";
        b.title = S.roster.kindHint;
        b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
        b.onclick = (e) => {
          const ids = this.divisions.filter((d) => d.type === type).map((d) => d.id);
          this.actions.pick(e.ctrlKey || e.metaKey ? [...new Set([...this.selected, ...ids])] : ids);
        };
      }
    }
    types.forEach((type, i) => write(this.kinds.children[i] as HTMLElement, `${kindOf(store, type)} ${counts.get(type)}`));
  }

  /** What is being raised is listed on the economy map; why it takes long is asked here as well. */
  private drawRaising(store: Store, corps: number[]) {
    const raised = store.building.current().filter((w) => w.kind === WorkKind.RAISE && (store.static!.unitTypes[w.unitType]?.naval ? corps.some(isFleet) : corps.includes(w.army)));
    const jobs = store.building.jobs(raised);
    this.raising.hidden = !jobs.length;
    while (this.raising.children.length > jobs.length) this.raising.lastElementChild!.remove();
    jobs.forEach((job, i) => {
      const li = this.raising.children[i] ?? el("li", "", this.raising);
      while (li.children.length < 2) el("span", "", li as HTMLElement);
      const [name, state] = [...li.children] as HTMLElement[];
      const [{ unitType, province }] = job.works;
      write(name, `${S.work.raising} · ${kindOf(store, unitType)} · ${placeName(store.static, province)}`);
      const { text, urgent } = jobStatus(store, job);
      write(state, `${Math.floor((100 * job.done) / Math.max(1, job.total))}% · ${text}`);
      state.className = urgent ? "job-status shortage" : "job-status";
    });
  }

  private row(store: Store, d: Division): HTMLElement {
    const li = el("li");
    li.dataset.division = String(d.id);
    li.tabIndex = 0;
    li.setAttribute("role", "option");
    for (const cls of ["name", "doing", "place"]) el("span", cls, li);
    const bars = el("span", "minibars", li);
    el("span", "mini strength", bars);
    el("span", "mini org", bars);
    li.setAttribute("aria-selected", String(this.marked.has(d.id)));
    this.rows.set(d.id, li);
    this.drawRow(store, d);
    return li;
  }

  private drawRow(store: Store, d: Division) {
    const li = this.rows.get(d.id)!;
    const [name, state, place, bars] = [...li.children] as HTMLElement[];
    const type = store.static!.unitTypes[d.type];
    const { what, direct } = doing(store, d);
    write(name, d.name);
    write(state, [S.roster.doing[what], SHORT.has(what) && lackWord(store, d), what === "stranded" && S.remedy.short[cutRemedy(store, [d]).port || "way"], d.landing && S.roster.landing, direct && S.roster.direct].filter(Boolean).join(" · "));
    state.className = `doing ${what}`;
    const next = placeName(store.static, d.path[0]);
    const why = what === "unfit" ? S.unfit(next) : what === "adrift" ? S.adrift : store.isWeary(d) ? S.weary : what === "damaged" ? S.damaged
      : what === "apart" ? S.standsApart(placeName(store.static, gatheredBy(store, d)!.at))
      : d.halt !== Halt.UNSPECIFIED && d.path.length ? haltText(store, d) : lackText(store, d);
    if (state.title !== why) state.title = why;
    write(place, `${kindOf(store, d.type)} · ${placeName(store.static, d.province)}`);
    const [strength, org] = [...bars.children] as HTMLElement[];
    strength.style.width = `${type?.maxStrength ? (100 * d.strength) / type.maxStrength : 0}%`;
    org.style.width = `${type?.maxOrg ? (100 * d.org) / type.maxOrg : 0}%`;
    const full = S.roster.condition(d.strength, type?.maxStrength ?? 0, d.org, type?.maxOrg ?? 0);
    if (bars.title !== full) bars.title = full;
  }
}

/** What it is doing does not say yet that it goes short. */
const SHORT: ReadonlySet<Doing> = new Set(["fighting", "recovering", "moving", "blocked", "apart"]);

function kindOf(store: Store, type: number): string {
  const t = store.static?.unitTypes[type];
  return t ? S.roster.kind[t.key] ?? (t.name || t.key) : "?";
}
