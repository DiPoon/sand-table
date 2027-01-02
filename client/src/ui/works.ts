// The list at the side of the economy map: tools to build with, and what the
// products go to from the top down, with the works that stand at each line. Every
// element stays in place while game ticks arrive, so that a click or a drag in
// progress lands.

import { WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import { Lack, ProductionKind, ProductionProgress } from "../gen/sandtable/v1/staff_pb";
import { isFirstPort } from "../lack";
import { placeName } from "../names";
import { type ProductionList, type Store, switchable, tearsDown, type Work } from "../store";
import { S } from "../strings";
import { type BuildTool, type Job, moved, type Row, standard, switched, type WorksCommand } from "../works";
import { el, setText, whole } from "./dom";
import { HolderList } from "./party";

export interface WorksActions {
  tool(tool: BuildTool | null): void;
  send(cmds: WorksCommand[]): void;
  /** Change the list of what the products left over go to. */
  list(list: ProductionList): void;
  /** Stop a job for good. What was spent on a division is lost, so the player is asked. */
  cancel(job: Job): void;
  /** Show where a work is. */
  show(province: number): void;
  /** Pile up products in a province before most others, or no longer. */
  rally(province: number, on: boolean): void;
  /** Open all the seas again that were closed to supplies. */
  open(): void;
  /** Take the brush or the eraser for the seas, and set how wide it goes, from 1. */
  brush(erase: boolean): void;
  brushSize(size: number): void;
  /** Have somebody else who leads the nation build, raise and supply. */
  give(seat: number): void;
}

const TOOLS: BuildTool[] = ["factory", "hub", "rail", "raise", "waters"];

/** Keeps one element per key in a parent, in the order of the items. */
class Keyed<T> {
  private readonly known = new Map<string, { element: HTMLElement; update: (item: T, index: number) => void }>();

  constructor(
    private readonly parent: HTMLElement,
    private readonly make: () => { element: HTMLElement; update: (item: T, index: number) => void },
  ) {}

  sync(items: { key: string; item: T }[]) {
    const keys = new Set(items.map((i) => i.key));
    for (const [key, { element }] of this.known) {
      if (keys.has(key)) continue;
      element.remove();
      this.known.delete(key);
    }
    items.forEach(({ key, item }, index) => {
      let entry = this.known.get(key);
      if (!entry) this.known.set(key, (entry = this.make()));
      if (this.parent.children[index] !== entry.element) this.parent.insertBefore(entry.element, this.parent.children[index] ?? null);
      entry.update(item, index);
    });
  }
}

function button(parent: HTMLElement, cls: string, text: string, title: string) {
  const b = el("button", cls, parent, text);
  b.type = "button";
  b.title = title;
  b.setAttribute("aria-label", title);
  return b;
}


export const provinceName = (store: Store, id: number) => placeName(store.static, id);

/** What a work is and where, for the list and the panel of its province. */
export function jobName(store: Store, job: Job): string {
  const [w] = job.works;
  const at = provinceName(store, w.province);
  switch (w.kind) {
    case WorkKind.FACTORY:
      return S.work.facility(S.factory, at, store.provinces[w.province]?.factory ?? 0, w.level);
    case WorkKind.HUB:
      return S.work.facility(S.supplyHub, at, store.provinces[w.province]?.hub ?? 0, w.level);
    case WorkKind.RAIL:
      return S.work.rail(at, provinceName(store, w.other), job.works.length, w.level);
    case WorkKind.DEMOLISH_FACTORY:
      return S.work.demolish(`${at} ${S.factory}`);
    case WorkKind.DEMOLISH_HUB:
      return S.work.demolish(`${at} ${S.supplyHub}`);
    case WorkKind.DEMOLISH_RAIL:
      return S.work.demolish(S.railTo(provinceName(store, w.other)));
    default: {
      const type = store.static!.unitTypes[w.unitType];
      if (type?.naval) return S.work.shipJob(type.name || type.key, at);
      const army = w.army ? store.army(w.army)?.name : undefined;
      return S.work.raise(type?.name || type?.key || "?", at, army ?? S.noArmy);
    }
  }
}

/** Whether the list raises or builds here and holds it for as long as the player gathers products in the province. */
export function heldWhileGathering(store: Store, job: Job): boolean {
  const { id, kind, paused, province } = job.works[0];
  const { held, works } = store.production;
  return paused && held.has(id) && works.has(id) && (kind === WorkKind.RAISE || kind === WorkKind.FACTORY) && store.supply.rally.includes(province);
}

/** How a job is getting on, or what holds it up. */
export function jobStatus(store: Store, job: Job): { text: string; urgent: boolean } {
  const first = job.works[0];
  if (first.id === 0) {
    // The list would go on with a factory, but not where the player gathers products.
    const list = store.production.list.lines.some((l) => l.kind === ProductionKind.FACTORIES && l.on);
    const gathers = list && first.kind === WorkKind.FACTORY && store.supply.rally.includes(first.province);
    return { text: gathers ? S.work.leftWhileGathering : S.work.leftOff, urgent: false };
  }
  if (job.works.some((w) => w.id < 0)) return { text: S.pending, urgent: false };
  if (first.paused) {
    if (store.worksHolder()) return { text: S.work.paused, urgent: false }; // for reasons of their own
    if (!store.production.held.has(first.id)) return { text: S.work.paused, urgent: false };
    if (heldWhileGathering(store, job)) return { text: S.work.heldWhileGathering, urgent: false };
    // Where products are gathered first, that is what holds it, unless the line of the stock stands above its own and is not full yet.
    // A railway takes from the end that holds more.
    const stock = (id: number) => store.provinces[id]?.own?.stock ?? 0;
    const from = first.kind === WorkKind.RAIL && stock(first.other) > stock(first.province) ? first.other : first.province;
    const own = store.production.works.get(first.id);
    const { lines } = store.production.list;
    const at = (kind: ProductionKind) => lines.findIndex((l) => l.kind === kind && l.on);
    const full = store.production.standings.some((s) => s.kind === ProductionKind.STOCK && s.progress === ProductionProgress.MET);
    const forStock = !full && at(ProductionKind.STOCK) >= 0 && at(ProductionKind.STOCK) < at(own ?? ProductionKind.MANUAL);
    if (forStock) return { text: S.work.heldForStock, urgent: false };
    if (!store.supply.rally.includes(from)) return { text: S.work.held, urgent: false };
    return { text: own === undefined ? S.work.heldToGather : S.work.heldForGood, urgent: false };
  }
  if (job.works.every((w) => halted(store, w))) return { text: S.work.halted, urgent: true };
  if (tearsDown(first.kind)) {
    const { province: at, other } = first;
    const level = first.kind === WorkKind.DEMOLISH_FACTORY ? store.provinces[at]?.factory
      : first.kind === WorkKind.DEMOLISH_HUB ? store.provinces[at]?.hub : store.rail(at, other)?.level;
    const each = store.static!.economy.demolishTicks;
    return { text: S.work.demolishing(level ?? 0, each * (level ?? 0) - first.progress), urgent: false };
  }
  const reasons = job.works.map((w) => w.lack).filter((lack) => lack !== Lack.UNSPECIFIED);
  const rate = job.received > 0 ? S.work.rate(whole(job.received), Math.ceil((job.total - job.done) / job.received)) : "";
  const quay = isFirstPort(store, first) ? S.work.lackQuay[reasons[0]] : undefined;
  if (reasons.length) return { text: [quay ?? S.work.lack[reasons[0]], rate].filter(Boolean).join(" · "), urgent: !rate && reasons[0] !== Lack.COMING && reasons[0] !== Lack.WAITING };
  return { text: rate || S.work.starting, urgent: false };
}

/** In ascending order: the server takes no others. */
export const ids = (job: Job) => job.works.map((w) => w.id).sort((a, b) => a - b);

/**
 * How a line of the list is getting on. `short` stands beside its name when there is no more to say:
 * it is off, or has nothing to do. `text` is a line of its own.
 */
export function lineStatus(store: Store, row: Row): { taking: boolean; short?: string; text: string } {
  const kind = row.line;
  const standing = store.production.standings.find((s) => s.kind === kind);
  const list = store.building.list();
  const on = list.lines.find((l) => l.kind === kind)?.on ?? false;
  const idle = row.jobs.length === 0;
  const taking = kind === ProductionKind.STOCK
    ? on && filling(store) > 0 && standing?.progress === ProductionProgress.WORKING && !row.unreached
    : row.received > 0;
  const nothing = row.unreached ? S.line.unreached : heldUp(store, row) || (pilesUp(store, row) ? S.line.pilingUp : S.line.waiting);
  if (kind === ProductionKind.FIGHTING || kind === ProductionKind.RESTING) {
    if (taking) return { taking, text: S.line.taking };
    return row.wanting ? { taking, text: nothing } : { taking, short: S.line.met, text: "" };
  }
  if (kind === ProductionKind.MANUAL) {
    if (taking) return { taking, text: S.line.taking };
    return idle ? { taking, short: S.line.nothingOrdered, text: "" } : { taking, text: nothing };
  }
  if (!on) return { taking, short: S.line.off, text: idle ? "" : S.line.offButGoing };
  if (!standing) return { taking, text: "" };
  if (row.unreached && !taking) return { taking, text: S.line.unreached };
  const { progress, done, goal, givenUp, starved, withdrawn, ahead, apart } = standing;
  const parts: string[] = [];
  const met = progress === ProductionProgress.MET && !taking;
  // Works that stand there without getting anything wait for the lines above too.
  const waits = progress === ProductionProgress.WORKING && kind !== ProductionKind.STOCK;
  const why = progress === ProductionProgress.NO_HUB && kind === ProductionKind.FRONT ? S.line.noHubInReach
    : kind === ProductionKind.FACTORIES && progress === ProductionProgress.GATHERING ? S.line.gathersWhereToBuild
    : kind === ProductionKind.RAILS && progress === ProductionProgress.BARREN && !store.supply.unpaid.length ? S.line.noWider
      : progress === ProductionProgress.BARREN && (kind === ProductionKind.FRONT || kind === ProductionKind.RAISE) ? S.line.nothingToRaise
        : S.line.progress[progress];
  // Nothing of its own to raise, but not full yet.
  const others = kind === ProductionKind.FRONT && waits && idle && done >= goal;
  const left = goal > 0 ? S.line.coming : S.line.returning;
  if (!met) parts.push(taking ? S.line.taking : others ? left : waits ? nothing : why);
  if (kind === ProductionKind.STOCK && goal > 0) parts.push(S.line.stock(Math.floor((done / goal) * (list.stock / 10)), list.stock / 10));
  if (kind === ProductionKind.FRONT && goal > 0) parts.push(S.line.front(goal, done));
  if (kind === ProductionKind.CONNECT && goal > 0) parts.push(S.line.connect(goal, done));
  if (kind === ProductionKind.RAILS && goal > 0) parts.push(S.line.rails(goal, done));
  // With no corps to receive them there are none to count in: the number for each does not end it.
  const endless = !list.perCorps || !store.production.receivers.length;
  if (kind === ProductionKind.RAISE && list.perCorps && goal > 0) parts.push(S.line.raise(goal, done));
  if (kind === ProductionKind.RAISE && endless && taking) parts.push(S.line.endless);
  if (kind === ProductionKind.RAISE && !store.production.receivers.length) parts.push(S.line.loose);
  if (ahead) parts.push(S.line.ahead);
  if (starved > 0) parts.push(S.line.starved(starved));
  if (withdrawn > 0) parts.push(S.line.withdrawn(withdrawn));
  if (apart > 0) parts.push(S.line.apart(apart));
  if (givenUp > 0) parts.push(S.line.givenUp(givenUp));
  return { taking, short: met ? S.line.met : undefined, text: parts.join(" · ") };
}

/**
 * Whether the works of a line wait for a little more stock: the line of the stock stands above and has met its goal, yet they are
 * held, and no line between takes the products. Works go on only once some is piled up over the goal.
 */
function pilesUp(store: Store, row: Row): boolean {
  const { list, standings, held } = store.production;
  const at = (kind: ProductionKind) => list.lines.findIndex((l) => l.kind === kind);
  const [stock, line] = [at(ProductionKind.STOCK), at(row.line)];
  if (stock < 0 || stock > line || !list.lines[stock].on) return false;
  if (standings.find((s) => s.kind === ProductionKind.STOCK)?.progress !== ProductionProgress.MET) return false;
  const works = row.jobs.flatMap((j) => j.works);
  // What the lines above take, or save up for: divisions that are refilled count too.
  const takes = store.building.rows().some((r) => r.line !== undefined && at(r.line) < line && r.received > 0)
    || standings.some((s) => at(s.kind) < line && s.progress === ProductionProgress.SAVING);
  return works.length > 0 && works.every((w) => w.paused && held.has(w.id) && !store.supply.rally.includes(w.province)) && !takes;
}

/** What keeps products from every work of a line, or from its divisions, if it is not that the lines above take them. */
function heldUp(store: Store, row: Row): string {
  if (row.lack) return S.lackShort[row.lack];
  const all = row.jobs.flatMap((j) => j.works).filter((w) => w.id > 0 && !w.paused);
  const works = all.filter((w) => !tearsDown(w.kind));
  if (!works.length) return all.length ? S.line.razing : "";
  if (works.every((w) => halted(store, w))) return S.work.halted;
  const other = (w: Work) => w.lack !== Lack.UNSPECIFIED && w.lack !== Lack.EMPTY;
  return works.every((w) => halted(store, w) || other(w)) ? S.work.lack[works.find(other)!.lack] : "";
}

/** Whether a battle stops a work: where it stands, or at the other end of its railway. */
const halted = (store: Store, w: Work) =>
  !!(store.provinces[w.province]?.inBattle || ([WorkKind.RAIL, WorkKind.DEMOLISH_RAIL].includes(w.kind) && store.provinces[w.other]?.inBattle));

/** What the stocks grew by in the last tick. */
const filling = ({ books: b }: Store) => b.made - b.repaired - b.built - b.mustered;

export class WorksPanel {
  readonly root: HTMLElement;
  private readonly tools = new Map<BuildTool, HTMLButtonElement>();
  private readonly automatic: HTMLButtonElement;
  private readonly lines: Keyed<Row>;
  private readonly claims: HTMLElement;
  /** Where products pile up first. */
  private readonly rallies: HTMLElement;
  private readonly rallied: Keyed<number>;
  /** The brush for the seas, for those without a keyboard too. Shown while it is in hand. */
  private readonly brushes: HTMLElement;
  private readonly paint: HTMLButtonElement;
  private readonly erase: HTMLButtonElement;
  private readonly size: HTMLSelectElement;
  /** How many seas are closed to supplies. */
  private readonly closed: HTMLElement;
  private readonly holder: HolderList;
  /** That somebody else builds and supplies: their list is not known here. */
  private readonly others: HTMLElement;
  private store: Store | null = null;
  private shown: Row[] = [];
  /** Lines whose works are listed. Those of the list itself are folded at first: there can be many. */
  private readonly open = new Set<ProductionKind>([ProductionKind.MANUAL]);
  /** The line being dragged, and the one it would stand before (undefined: last). */
  private drag: { kind: ProductionKind; before: ProductionKind | undefined } | null = null;

  constructor(parent: HTMLElement, private readonly actions: WorksActions) {
    this.root = el("aside", "works", parent);
    this.root.hidden = true;
    this.root.setAttribute("aria-label", S.work.title);
    this.holder = new HolderList(this.root);
    this.others = el("p", "works-others muted", this.root);
    const tools = el("div", "build-tools", this.root);
    tools.setAttribute("role", "group");
    tools.setAttribute("aria-label", S.work.tools);
    for (const tool of TOOLS) {
      const b = button(tools, "build-tool", "", S.work.toolHint[tool]);
      b.dataset.build = tool;
      el("span", "", b, S.work.tool[tool]);
      el("small", "cost", b);
      el("small", "worth", b);
      b.onclick = () => actions.tool(b.getAttribute("aria-pressed") === "true" ? null : tool);
      this.tools.set(tool, b);
    }
    this.brushes = el("div", "sea-brush", this.root);
    this.brushes.setAttribute("role", "group");
    this.brushes.setAttribute("aria-label", S.work.tool.waters);
    this.paint = button(this.brushes, "sea-paint", S.brush, S.waters.brushHint);
    this.paint.onclick = () => actions.brush(false);
    this.erase = button(this.brushes, "sea-erase", S.erase, S.waters.eraseHint);
    this.erase.onclick = () => actions.brush(true);
    this.size = el("select", "sea-size", this.brushes);
    this.size.setAttribute("aria-label", S.waters.size);
    this.size.title = S.brushSizeHint;
    S.waters.sizes.forEach((size, i) => el("option", "", this.size, size).value = String(i + 1));
    this.size.onchange = () => actions.brushSize(Number(this.size.value));
    const head = el("div", "order-head", this.root);
    const fold = button(head, "fold", "", S.work.fold);
    const arrow = el("span", "arrow", fold, "▾");
    el("strong", "", fold, S.line.title).title = S.line.hint;
    fold.setAttribute("aria-expanded", "true");
    const body = el("div", "", this.root);
    fold.onclick = () => {
      const open = fold.getAttribute("aria-expanded") !== "true";
      fold.setAttribute("aria-expanded", String(open));
      arrow.textContent = open ? "▾" : "▸";
      body.hidden = !open;
    };
    this.automatic = button(head, "automatic", S.line.reset, S.line.resetHint);
    this.automatic.onclick = () => {
      actions.list(standard(this.store!.building.list()));
    };
    this.rallies = el("div", "rallies", body);
    el("span", "label", this.rallies, S.rallies).title = S.rallyHint;
    this.rallied = new Keyed(el("span", "rallied", this.rallies), () => this.makeRally());
    this.closed = el("div", "closed-seas", body);
    el("span", "label", this.closed, S.waters.label);
    const box = el("span", "closed-at", this.closed);
    el("span", "count", box);
    const open = button(box, "closed-off", "✕", S.waters.open);
    open.setAttribute("aria-label", S.waters.open);
    open.onclick = () => actions.open();
    this.claims = el("ol", "claims", body);
    this.lines = new Keyed(this.claims, () => this.makeLine());
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault(); // keep Space for pausing
    });
  }

  /** A province where products pile up first: a click shows it, and the cross takes it back. */
  private makeRally() {
    const box = el("span", "rally-at");
    const name = button(box, "job-name", "", S.work.show);
    const off = button(box, "rally-off", "✕", "");
    const update = (province: number) => {
      const text = provinceName(this.store!, province);
      setText(name, text);
      name.onclick = () => this.actions.show(province);
      off.title = S.rallyOff(text);
      off.setAttribute("aria-label", off.title);
      off.onclick = () => this.actions.rally(province, false);
    };
    return { element: box, update };
  }

  /** A line of the list: where it stands, whether it is on, how far it goes, and how it is getting on. */
  private makeLine() {
    const li = el("li", "claim line");
    const head = el("div", "claim-head", li);
    const grip = el("span", "grip", head, "⠿");
    grip.title = S.line.grip;
    const number = el("span", "ordinal", head);
    const toggle = el("input", "switch", head);
    toggle.type = "checkbox";
    const name = el("span", "claim-name", head);
    const received = el("span", "claim-received", head);
    const up = button(head, "up", "▲", S.work.up);
    const down = button(head, "down", "▼", S.work.down);
    const foot = el("div", "line-foot", li);
    const status = el("span", "line-status", foot);
    const fold = button(foot, "line-works", "", S.line.works);
    const settings = el("div", "line-settings", li);
    const list = el("ul", "jobs", li);
    const jobs = new Keyed<Job>(list, () => this.makeJob());
    let controls: ((list: ProductionList) => void) | null = null;
    let kind = ProductionKind.UNSPECIFIED;
    toggle.onchange = () => {
      this.actions.list(switched(this.store!.building.list(), kind, toggle.checked));
      toggle.blur(); // the keys belong to the map again
    };
    grip.onpointerdown = (e) => this.startDrag(e, grip, li, kind);
    fold.onclick = () => {
      if (!this.open.delete(kind)) this.open.add(kind);
      this.refresh();
    };
    const update = (row: Row, index: number) => {
      const store = this.store!;
      const wanted = store.building.list();
      kind = row.line;
      li.dataset.line = ProductionKind[kind].toLowerCase();
      controls ??= this.makeSettings(settings, kind);
      controls(wanted);
      const { on } = wanted.lines[index];
      const free = switchable(kind);
      const { taking, short, text } = lineStatus(store, row);
      li.classList.toggle("off", !on);
      li.classList.toggle("unreached", !!row.unreached && !taking);
      setText(number, String(index + 1));
      setText(name, S.line.name[kind]);
      name.title = S.line.nameHint[kind];
      toggle.style.visibility = free ? "" : "hidden";
      toggle.disabled = !free;
      toggle.setAttribute("aria-label", S.line.toggle(S.line.name[kind]));
      toggle.title = on ? S.line.turnOff : S.line.turnOn;
      if (toggle.checked !== on) toggle.checked = on;
      const amount = kind === ProductionKind.STOCK ? filling(store) : row.received;
      setText(received, taking ? S.perTick("+", whole(amount)) : (short ?? ""));
      received.classList.toggle("nothing", !taking);
      setText(status, text);
      settings.hidden = !on;
      up.disabled = index === 0;
      down.disabled = index === wanted.lines.length - 1;
      up.onclick = () => this.actions.list(moved(wanted, kind, wanted.lines[index - 1].kind));
      down.onclick = () => this.actions.list(moved(wanted, kind, wanted.lines[index + 2]?.kind));
      // A few works of the player's own need no fold, and say themselves how they are getting on.
      const few = kind === ProductionKind.MANUAL && row.jobs.length <= 3;
      const open = few || this.open.has(kind);
      fold.hidden = few || !row.jobs.length;
      status.hidden = !text || (few && row.jobs.length > 0);
      foot.hidden = status.hidden && fold.hidden;
      setText(fold, `${open ? "▾" : "▸"} ${S.line.jobs(row.jobs.length)}`);
      fold.setAttribute("aria-expanded", String(open));
      jobs.sync(open ? row.jobs.map((item) => ({ key: item.key, item })) : []);
    };
    return { element: li, update };
  }

  /** The choices of a line. They stay in place while ticks arrive, and an open list stays open. */
  private makeSettings(parent: HTMLElement, kind: ProductionKind): (list: ProductionList) => void {
    const choose = (label: string, items: [string, string][], pick: (value: number) => Partial<ProductionList>) => {
      const field = el("label", "", parent);
      el("span", "", field, label);
      const select = el("select", "", field);
      select.setAttribute("aria-label", label);
      for (const [value, text] of items) el("option", "", select, text).value = value;
      select.onchange = () => {
        this.actions.list({ ...this.store!.building.list(), ...pick(Number(select.value)) });
        select.blur();
      };
      return (value: number) => {
        if (document.activeElement !== select && select.value !== String(value)) select.value = String(value);
      };
    };
    if (kind === ProductionKind.STOCK) {
      const shares = [10, 20, 30, 40, 50, 60, 70, 80, 90].map((n): [string, string] => [String(n * 10), S.line.share(n)]);
      const stock = choose(S.line.stockGoal, shares, (stock) => ({ stock }));
      return (list) => stock(list.stock);
    }
    if (kind === ProductionKind.RAISE) {
      const types = this.store!.static!.unitTypes.flatMap((u, i): [string, string][] => (u.naval ? [] : [[String(i), S.work.unitOption(u.name || u.key, whole(u.raiseCost))]]));
      const type = choose(S.line.raiseType, types, (raiseType) => ({ raiseType }));
      const counts = [0, 3, 5, 8, 10, 12, 15, 20, 30].map((n): [string, string] => [String(n), n ? S.line.upTo(n) : S.line.noEnd]);
      const perCorps = choose(S.line.perCorps, counts, (perCorps) => ({ perCorps }));
      return (list) => {
        type(list.raiseType);
        perCorps(list.perCorps);
      };
    }
    return () => {};
  }

  /** A line is dragged by its grip. Where it would go shows on the way; the ticks in between change nothing of it. */
  private startDrag(e: PointerEvent, grip: HTMLElement, li: HTMLElement, kind: ProductionKind) {
    if (e.button !== 0) return;
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    const from = e.clientY;
    this.drag = null;
    li.classList.add("dragged");
    const over = new AbortController();
    const { signal } = over;
    const lines = () => [...this.claims.children] as HTMLElement[];
    const mark = (before: HTMLElement | null | undefined) => {
      for (const other of lines()) {
        other.classList.toggle("drop-before", other === before);
        other.classList.toggle("drop-after", before === null && other === this.claims.lastElementChild);
      }
    };
    const end = () => {
      over.abort();
      li.classList.remove("dragged");
      li.style.transform = "";
      mark(undefined);
      this.drag = null;
    };
    grip.addEventListener("pointermove", (e) => {
      li.style.transform = `translateY(${e.clientY - from}px)`;
      // The line goes before the first one whose middle is below the pointer.
      const others = lines().filter((other) => other !== li);
      const before = others.find((other) => {
        const box = other.getBoundingClientRect();
        return e.clientY < box.top + box.height / 2;
      }) ?? null;
      const kindOf = (other: HTMLElement) => this.shown[lines().indexOf(other)].line;
      this.drag = { kind, before: before ? kindOf(before) : undefined };
      const next = li.nextElementSibling;
      mark(before === next || (before === null && next === null) ? undefined : before);
    }, { signal });
    grip.addEventListener("pointerup", () => {
      const { drag } = this;
      end();
      if (!drag) return;
      const list = this.store!.building.list();
      const next = moved(list, drag.kind, drag.before);
      if (next.lines.some((l, i) => l.kind !== list.lines[i].kind)) this.actions.list(next);
    }, { signal });
    grip.addEventListener("pointercancel", end, { signal });
    window.addEventListener("keydown", (e) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      end();
    }, { signal, capture: true });
  }

  private makeJob() {
    const li = el("li", "job");
    const name = button(li, "job-name", "", S.work.show);
    const status = el("span", "job-status", li);
    const track = el("span", "meter-track", li);
    const fill = el("span", "meter-fill", track);
    const tools = el("span", "job-tools", li);
    const pause = button(tools, "pause-work", "", "");
    const cancel = button(tools, "cancel-work", S.work.cancel, "");
    const update = (job: Job) => {
      const store = this.store!;
      const pending = job.works.some((w) => w.id < 0);
      const { paused, kind, province } = job.works[0];
      const text = jobName(store, job);
      setText(name, text);
      name.setAttribute("aria-label", text);
      name.onclick = () => this.actions.show(province);
      const { text: how, urgent } = jobStatus(store, job);
      setText(status, how);
      status.classList.toggle("shortage", urgent);
      li.classList.toggle("auto", store.building.byList(job.works[0]));
      fill.style.width = `${job.total > 0 ? Math.min(100, (100 * job.done) / job.total) : 0}%`;
      const razes = tearsDown(kind);
      track.title = razes ? "" : S.work.progress(whole(job.done), whole(job.total));
      for (const b of [pause, cancel]) b.disabled = pending;
      setText(pause, paused ? S.work.resume : S.work.pause);
      const pauseHint = paused ? (heldWhileGathering(store, job) ? S.work.resumeGathered : S.work.resumeHint) : razes ? S.work.pauseRaze : S.work.pauseHint;
      pause.title = pending ? S.work.notYet : pauseHint;
      pause.setAttribute("aria-label", pauseHint);
      pause.onclick = () => this.actions.send([{ case: "pauseWorks", value: { workIds: ids(job), paused: !paused } }]);
      const cancelHint = kind === WorkKind.RAISE ? S.work.cancelRaise : razes ? S.work.cancelRaze : S.work.cancelBuild;
      cancel.title = pending ? S.work.notYet : cancelHint;
      cancel.setAttribute("aria-label", cancelHint);
      cancel.onclick = () => this.actions.cancel(job);
    };
    return { element: li, update };
  }

  update(store: Store, visible: boolean, tool: BuildTool | null, brush: { erasing: boolean; erasable: boolean; size: number }) {
    this.store = store;
    this.root.hidden = !visible || !store.joined;
    if (this.root.hidden) return;
    const holder = store.worksHolder();
    this.holder.update(store, [holder], (seat) => this.actions.give(seat));
    this.root.classList.toggle("of-another", holder !== null); // of all else here nothing is known, or there to be pressed
    this.others.hidden = !holder;
    if (holder) return setText(this.others, S.charge.works(holder.name));
    this.brushes.hidden = tool !== "waters";
    this.paint.setAttribute("aria-pressed", String(!brush.erasing));
    this.erase.setAttribute("aria-pressed", String(brush.erasing));
    this.erase.disabled = !brush.erasable && !brush.erasing;
    if (this.size.value !== String(brush.size)) this.size.value = String(brush.size);
    const worth = store.building.worth();
    const late = !store.building.inTime(Math.ceil(worth.factory.cost / worth.factory.pace), worth.factory.cost);
    const gains: Record<BuildTool, string> = {
      factory: S.work.output(whole(worth.factory.output)),
      hub: S.work.storage(whole(worth.hub.storage)),
      rail: S.work.capacity(whole(worth.rail.capacity)),
      raise: S.work.fresh,
      waters: "",
    };
    for (const [key, b] of this.tools) {
      b.setAttribute("aria-pressed", String(tool === key));
      if (key === "waters") {
        b.hidden = !store.static!.provinces.some((p) => store.static!.isSea(p.id));
        setText(b.querySelector(".cost")!, S.waters.note);
        continue;
      }
      setText(b.querySelector(".cost")!, S.work.cost[key](whole(worth[key].cost)));
      const gain = b.querySelector<HTMLElement>(".worth")!;
      setText(gain, gains[key]);
      gain.classList.toggle("late", key === "factory" && late);
      if (key === "factory") b.title = late ? `${S.work.toolHint[key]} ${S.work.lateHint}` : S.work.toolHint[key];
    }
    this.refresh();
  }

  private refresh() {
    const { store } = this;
    if (!store) return;
    const { rally } = store.supply;
    this.rallies.hidden = !rally.length;
    this.rallied.sync(rally.map((item) => ({ key: String(item), item })));
    const closed = store.supply.forbidden.length;
    this.closed.hidden = !closed;
    setText(this.closed.querySelector(".count")!, S.waters.cells(closed));
    this.automatic.hidden = store.building.isStandard();
    this.shown = store.building.rows();
    this.lines.sync(this.shown.map((item) => ({ key: String(item.line), item })));
  }
}
