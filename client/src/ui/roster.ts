// The divisions of the chosen corps in the side panel: pick them, drag them to
// the card of another corps, find them on the map. A view arrives several times
// a second, so the rows stay and only what is written in them changes: in those
// that are in sight, for a late match has corps of hundreds of divisions.

import { Halt, WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import { choose, doing, kindOrder, type Section, sections, type Doing } from "../roster";
import { lackText, lackWord } from "../lack";
import type { Division, Store } from "../store";
import { S } from "../strings";
import { el, Press } from "./dom";
import { jobStatus } from "./works";

export interface RosterActions {
  /** Select exactly these divisions. The list stays. */
  pick(ids: number[]): void;
  /** Put the selected divisions in a corps, 0 for none. */
  assign(corps: number): void;
  /** Bring a division to the middle of the map. */
  find(id: number): void;
}

const DRAG_THRESHOLD = 6; // px before a press on a row becomes a drag
/** Rows this far out of sight are kept up to date as well, so that none comes into sight with what it said before. */
const AHEAD = "300px";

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
  private readonly near = new Set<number>();
  private readonly sight: IntersectionObserver;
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
    this.sight = new IntersectionObserver((seen) => this.scrolled(seen), { root: this.list, rootMargin: AHEAD });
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
    });
  }

  /** Rows that come into sight say what is so now. */
  private scrolled(seen: IntersectionObserverEntry[]) {
    for (const { target, isIntersecting } of seen) {
      const id = Number((target as HTMLElement).dataset.division);
      if (!isIntersecting) this.near.delete(id);
      else if (this.rows.get(id) === target) {
        this.near.add(id);
        const d = this.store?.division(id);
        if (d?.own) this.drawRow(this.store!, d);
      }
    }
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

  /** The card under the pointer, as ArmyBar draws them, of a corps that not all of the selected divisions are in already. */
  private target(e: PointerEvent): HTMLElement | null {
    const card = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>(".army[data-army]:not(.field-army)");
    const there = this.sections.find((s) => s.corps === Number(card?.dataset.army))?.divisions.map((d) => d.id);
    return card && !(there && [...this.selected].every((id) => there.includes(id))) ? card : null;
  }

  /** A press on a row that moves on becomes a drag of the selected divisions, or of that one if it is not among them. */
  private down(e: PointerEvent) {
    this.dragged = false;
    const id = this.idAt(e);
    if (id === undefined || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey) return;
    const { clientX: x, clientY: y, pointerId } = e;
    let ghost: HTMLElement | null = null;
    let over: HTMLElement | null = null;
    const done = new AbortController();
    const aim = (card: HTMLElement | null) => {
      over?.classList.remove("drop");
      over = card;
      over?.classList.add("drop");
    };
    const end = () => {
      done.abort();
      aim(null);
      ghost?.remove();
    };
    const { signal } = done;
    window.addEventListener("pointermove", (e) => {
      if (e.pointerId !== pointerId) return;
      if (!(e.buttons & 1)) return end(); // released outside the window
      if (!ghost) {
        if (Math.hypot(e.clientX - x, e.clientY - y) < DRAG_THRESHOLD) return;
        this.dragged = true;
        const ids = this.selected.has(id) ? [...this.selected] : [id];
        if (!this.selected.has(id)) {
          this.actions.pick(ids);
          this.anchor = id;
        }
        const name = this.divisions.find((d) => d.id === id)?.name ?? "";
        ghost = el("div", "roster-drag", document.body, ids.length > 1 ? S.armyDivisions(ids.length) : name);
      }
      ghost.style.left = `${e.clientX + 10}px`;
      ghost.style.top = `${e.clientY + 10}px`;
      aim(this.target(e));
    }, { signal });
    window.addEventListener("pointerup", (e) => {
      if (e.pointerId !== pointerId) return;
      const corps = ghost && this.target(e)?.dataset.army;
      end();
      if (corps) this.actions.assign(Number(corps));
    }, { signal });
    window.addEventListener("pointercancel", end, { signal });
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
    const name = (corps: number) => (corps ? S.corpsOption(store.corpsNumber(corps), store.army(corps)?.name ?? "") : S.noArmy);
    write(this.title, list.length === 1 ? name(list[0].corps) : S.roster.several(list.length));
    write(this.count, selected.size ? S.selectedCount(selected.size) : S.armyDivisions(this.divisions.length));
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
          write(head, `${name(corps)} · ${S.armyDivisions(divisions.length)}`);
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
    }
    for (const id of this.near) this.drawRow(store, store.division(id)!);
    this.mark(selected);
  }

  /**
   * Makes these the items of the list. Those that stay are left where they are: late in a match a
   * division is raised every other tick, and the browser would lay out every row for it.
   */
  private lay(items: HTMLElement[]) {
    const kept = new Set(items);
    for (const item of [...this.list.children] as HTMLElement[]) {
      if (kept.has(item)) continue;
      item.remove();
      const id = Number(item.dataset.division);
      if (this.rows.get(id) !== item) continue; // the name of a corps
      this.sight.unobserve(item);
      this.rows.delete(id);
      this.near.delete(id);
    }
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
    const raised = store.building.current().filter((w) => w.kind === WorkKind.RAISE && corps.includes(w.army));
    const jobs = store.building.jobs(raised);
    this.raising.hidden = !jobs.length;
    while (this.raising.children.length > jobs.length) this.raising.lastElementChild!.remove();
    jobs.forEach((job, i) => {
      const li = this.raising.children[i] ?? el("li", "", this.raising);
      while (li.children.length < 2) el("span", "", li as HTMLElement);
      const [name, state] = [...li.children] as HTMLElement[];
      const [{ unitType, province }] = job.works;
      const at = store.static!.provinces[province];
      write(name, `${S.work.raising} · ${kindOf(store, unitType)} · ${at ? at.name || at.key : "?"}`);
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
    this.sight.observe(li);
    return li;
  }

  private drawRow(store: Store, d: Division) {
    const li = this.rows.get(d.id)!;
    const [name, state, place, bars] = [...li.children] as HTMLElement[];
    const p = store.static!.provinces[d.province];
    const type = store.static!.unitTypes[d.type];
    const { what, direct } = doing(store, d);
    write(name, d.name);
    write(state, [S.roster.doing[what], SHORT.has(what) && lackWord(store, d), direct && S.roster.direct].filter(Boolean).join(" · "));
    state.className = `doing ${what}`;
    const next = store.static!.provinces[d.path[0]];
    const why = d.halt !== Halt.UNSPECIFIED && next ? S.halt[d.halt](next.name || next.key) : lackText(store, d);
    if (state.title !== why) state.title = why;
    write(place, `${kindOf(store, d.type)} · ${p ? p.name || p.key : "?"}`);
    const [strength, org] = [...bars.children] as HTMLElement[];
    strength.style.width = `${type?.maxStrength ? (100 * d.strength) / type.maxStrength : 0}%`;
    org.style.width = `${type?.maxOrg ? (100 * d.org) / type.maxOrg : 0}%`;
    const full = S.roster.condition(d.strength, type?.maxStrength ?? 0, d.org, type?.maxOrg ?? 0);
    if (bars.title !== full) bars.title = full;
  }
}

/** What it is doing does not say yet that it goes short. */
const SHORT: ReadonlySet<Doing> = new Set(["fighting", "recovering", "moving", "blocked"]);

function kindOf(store: Store, type: number): string {
  const t = store.static?.unitTypes[type];
  return t ? S.roster.kind[t.key] ?? (t.name || t.key) : "?";
}
