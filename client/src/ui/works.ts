// The list at the side of the economy map: tools to build with, and who is
// supplied first, with the works that stand at each place. Every element
// stays in place while game ticks arrive, so that a click in progress lands.

import { ClaimantKind, Shortage, WorkKind } from "../gen/sandtable/v1/sandtable_pb";
import type { Claimant, Store, Work } from "../store";
import { S } from "../strings";
import type { BuildTool, Job, Row, WorksCommand } from "../works";
import { el, whole } from "./dom";

export interface WorksActions {
  tool(tool: BuildTool | null): void;
  send(cmds: WorksCommand[]): void;
  /** Stop a job for good. What was spent on a division is lost, so the player is asked. */
  cancel(job: Job): void;
  /** Show where a work is. */
  show(province: number): void;
}

const TOOLS: BuildTool[] = ["factory", "hub", "rail", "raise"];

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

const setText = (e: HTMLElement, text: string) => {
  if (e.textContent !== text) e.textContent = text;
};

export const provinceName = (store: Store, id: number) => {
  const p = store.static?.provinces[id];
  return p ? p.name || p.key : `#${id}`;
};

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
    default: {
      const type = store.static!.unitTypes[w.unitType];
      const army = w.army ? store.army(w.army)?.name : undefined;
      return S.work.raise(type?.name || type?.key || "?", at, army ?? S.noArmy);
    }
  }
}

/** How a job is getting on, or what holds it up. */
export function jobStatus(store: Store, job: Job): { text: string; urgent: boolean } {
  const first = job.works[0];
  if (first.id === 0) return { text: S.work.leftOff, urgent: false };
  if (job.works.some((w) => w.id < 0)) return { text: S.pending, urgent: false };
  if (first.paused) return { text: S.work.paused, urgent: false };
  const halted = (w: Work) => store.provinces[w.province]?.inBattle || (w.kind === WorkKind.RAIL && store.provinces[w.other]?.inBattle);
  if (job.works.every(halted)) return { text: S.work.halted, urgent: true };
  const reasons = job.works.map((w) => w.shortage).filter((s) => s !== Shortage.UNSPECIFIED);
  const rate = job.received > 0 ? S.work.rate(whole(job.received), Math.ceil((job.total - job.done) / job.received)) : "";
  if (reasons.length) return { text: [S.work.shortage[reasons[0]], rate].filter(Boolean).join(" · "), urgent: !rate };
  return { text: rate || S.work.starting, urgent: false };
}

export const ids = (job: Job) => job.works.map((w) => w.id);

export class WorksPanel {
  readonly root: HTMLElement;
  private readonly tools = new Map<BuildTool, HTMLButtonElement>();
  private readonly automatic: HTMLButtonElement;
  private readonly state: HTMLElement;
  private readonly rows: Keyed<Row>;
  private store: Store | null = null;
  private shown: Row[] = [];

  constructor(parent: HTMLElement, private readonly actions: WorksActions) {
    this.root = el("aside", "works", parent);
    this.root.hidden = true;
    this.root.setAttribute("aria-label", S.work.title);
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
    const head = el("div", "order-head", this.root);
    const fold = button(head, "fold", "", S.work.fold);
    const arrow = el("span", "arrow", fold, "▾");
    el("strong", "", fold, S.work.order).title = S.work.orderHint;
    fold.setAttribute("aria-expanded", "true");
    fold.onclick = () => {
      const open = fold.getAttribute("aria-expanded") !== "true";
      fold.setAttribute("aria-expanded", String(open));
      arrow.textContent = open ? "▾" : "▸";
      claims.hidden = !open;
    };
    this.state = el("span", "muted", head, S.work.automatic);
    this.automatic = button(head, "automatic", S.work.reset, S.work.resetHint);
    this.automatic.onclick = () => actions.send([{ case: "resetPriority", value: {} }]);
    const claims = el("ol", "claims", this.root);
    this.rows = new Keyed(claims, () => this.makeRow());
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault(); // keep Space for pausing
    });
  }

  private makeRow() {
    const li = el("li", "claim");
    const head = el("div", "claim-head", li);
    const number = el("span", "ordinal", head);
    const name = el("span", "claim-name", head);
    const received = el("span", "claim-received", head);
    const up = button(head, "up", "▲", S.work.up);
    const down = button(head, "down", "▼", S.work.down);
    const reset = button(head, "unpin", S.work.unpin, S.work.unpinHint);
    const jobs = new Keyed<Job>(el("ul", "jobs", li), () => this.makeJob());
    const update = (row: Row, index: number) => {
      const single = row.who.kind > ClaimantKind.FACTORIES;
      li.dataset.claimant = `${row.who.kind}:${row.who.id}`;
      li.classList.toggle("pinned", single);
      setText(number, String(index + 1));
      setText(name, this.claimName(row));
      setText(received, row.wanting ? S.perTick("+", whole(row.received)) : "");
      received.classList.toggle("nothing", row.received <= 0);
      up.disabled = index === 0;
      down.disabled = index === this.shown.length - 1;
      up.onclick = () => this.move(row, this.shown[index - 1]?.who);
      down.onclick = () => this.move(row, this.shown[index + 2]?.who);
      reset.hidden = !single;
      reset.onclick = () => this.actions.send(claimants(row).map((who) => ({ case: "resetPriority", value: { who } })));
      jobs.sync(row.jobs.map((item) => ({ key: item.key, item })));
    };
    return { element: li, update };
  }

  private makeJob() {
    const li = el("li", "job");
    const name = button(li, "job-name", "", S.work.show);
    const status = el("span", "job-status", li);
    const track = el("span", "meter-track", li);
    const fill = el("span", "meter-fill", track);
    const tools = el("span", "job-tools", li);
    const first = button(tools, "first", S.work.first, S.work.firstHint);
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
      fill.style.width = `${job.total > 0 ? Math.min(100, (100 * job.done) / job.total) : 0}%`;
      track.title = S.work.progress(whole(job.done), whole(job.total));
      first.hidden = this.shown.some((r) => r.who.kind === ClaimantKind.WORK && r.jobs.includes(job));
      for (const b of [first, pause, cancel]) b.disabled = pending;
      first.title = pending ? S.work.notYet : S.work.firstHint;
      first.onclick = () => this.actions.send(store.building.first(ids(job).map((id) => ({ kind: ClaimantKind.WORK, id }))));
      setText(pause, paused ? S.work.resume : S.work.pause);
      const pauseHint = paused ? S.work.resumeHint : S.work.pauseHint;
      pause.title = pending ? S.work.notYet : pauseHint;
      pause.setAttribute("aria-label", pauseHint);
      pause.onclick = () => this.actions.send([{ case: "pauseWorks", value: { workIds: ids(job), paused: !paused } }]);
      const cancelHint = kind === WorkKind.RAISE ? S.work.cancelRaise : S.work.cancelBuild;
      cancel.title = pending ? S.work.notYet : cancelHint;
      cancel.setAttribute("aria-label", cancelHint);
      cancel.onclick = () => this.actions.cancel(job);
    };
    return { element: li, update };
  }

  private claimName({ who, jobs }: Row): string {
    const { store } = this;
    switch (who.kind) {
      case ClaimantKind.ARMY:
        return S.work.recoveryOf(store?.army(who.id)?.name ?? "?");
      case ClaimantKind.DIVISION:
        return S.work.recoveryOf(store?.division(who.id)?.name ?? "?");
      case ClaimantKind.WORK:
        return S.work.pinned;
      default:
        return S.work.claimant[who.kind as keyof typeof S.work.claimant] + (jobs.length ? ` ${jobs.length}` : "");
    }
  }

  /** Puts a row in front of another, or last. A railway in one row is several claimants. */
  private move(row: Row, before: Claimant | undefined) {
    this.actions.send(claimants(row).map((who) => ({ case: "prioritize", value: { who, before } })));
  }

  update(store: Store, visible: boolean, tool: BuildTool | null) {
    this.store = store;
    this.root.hidden = !visible || !store.joined;
    if (this.root.hidden) return;
    const worth = store.building.worth();
    const payback = worth.factory.cost / worth.factory.output;
    const late = !store.building.inTime(payback);
    const gains: Record<BuildTool, string> = {
      factory: `${S.work.output(whole(worth.factory.output))} · ${S.work.payback(payback)}`,
      hub: S.work.storage(whole(worth.hub.storage), whole(worth.hub.throughput)),
      rail: S.work.capacity(whole(worth.rail.capacity)),
      raise: S.work.fresh,
    };
    for (const [key, b] of this.tools) {
      b.setAttribute("aria-pressed", String(tool === key));
      setText(b.querySelector(".cost")!, S.work.cost[key](whole(worth[key].cost)));
      const gain = b.querySelector<HTMLElement>(".worth")!;
      setText(gain, gains[key]);
      gain.classList.toggle("late", key === "factory" && late);
      if (key === "factory") b.title = late ? `${S.work.toolHint[key]} ${S.work.lateHint}` : S.work.toolHint[key];
    }
    const automatic = store.building.isAutomatic();
    this.automatic.hidden = automatic;
    this.state.hidden = !automatic;
    this.shown = store.building.rows();
    this.rows.sync(this.shown.map((item) => ({ key: `${item.who.kind}:${item.who.id}`, item })));
  }
}

/** The places of a row: one, or one for each edge of a railway the player moved. */
function claimants(row: Row): Claimant[] {
  if (row.who.kind !== ClaimantKind.WORK) return [row.who];
  return row.jobs.flatMap(ids).map((id) => ({ kind: ClaimantKind.WORK, id }));
}
