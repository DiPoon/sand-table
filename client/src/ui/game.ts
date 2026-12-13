// The game screen: map canvas plus the DOM around it, wired to one session.

import { checkTask, isFront, MAX_FRONT, type Picture, projection } from "../area";
import {
  CommandStatus,
  type CommandResult,
  MatchPhase,
  RejectReason,
  type Error as ServerError,
  TaskKind,
} from "../gen/sandtable/v1/sandtable_pb";
import { Camera, geometryFor, type MapGeometry, type Point } from "../geometry";
import { attachInput } from "../input";
import { clearSession, type ConnState, defaultURL, Session, type JoinInfo } from "../net";
import { type ArmyCommand, type Pencil, Stroke, type Tool } from "../ops";
import { type Highlight, type Hit, type MapMode, Renderer } from "../render";
import { type Army, type Change, type StaticInfo, Store, type Task } from "../store";
import { S } from "../strings";
import { ArmyBar } from "./armies";
import { el } from "./dom";
import { Lobby } from "./lobby";
import { InfoPanel } from "./panel";
import { Toasts } from "./toast";
import { TopBar } from "./topbar";

export interface GameExits {
  /** The server refused us for good; go back to the join screen. */
  fatal(e: ServerError): void;
  /** The player left on purpose. */
  leave(): void;
}

/** An order sent but not yet visible in the view. */
interface Pending {
  division: number;
  dest: number;
  applyTick: number; // -1 until the server accepted it
}

export class Game {
  readonly store = new Store();
  readonly cam = new Camera();
  readonly session: Session;
  readonly root: HTMLElement;
  readonly selected = new Set<number>();
  readonly toasts: Toasts;
  private readonly canvas: HTMLCanvasElement;
  private readonly renderer: Renderer;
  private readonly panel: InfoPanel;
  private readonly topbar: TopBar;
  private readonly lobby: Lobby;
  private readonly armyBar: ArmyBar;
  private readonly hint: HTMLElement;
  private readonly banner: HTMLElement;
  private conn: ConnState = "connecting";
  private lost = false; // the connection dropped and we are trying to get it back
  private geo: MapGeometry | null = null;
  private mapOf: StaticInfo | null = null;
  private fitted = false;
  private hl: Highlight = {
    province: -1,
    hover: -1,
    selected: this.selected,
    pending: [],
    mode: "political",
    armies: [],
    army: 0,
    stroke: null,
    forecast: null,
    projected: false,
  };
  readonly plans = this.store.plans;
  army = 0;
  tool: Tool | null = null;
  private pencil: Pencil = TaskKind.TRACKING;
  private size = 1;
  private stroke: Stroke | null = null;
  private strokeLast: Point | null = null;
  private inputError?: HTMLElement;
  /** Projection through the end of the selected army's queue, before any new stroke. */
  private picture: Picture | null = null;
  private readonly legend: HTMLElement;
  private readonly actual: HTMLButtonElement;
  private readonly projected: HTMLButtonElement;
  private readonly forecast: HTMLElement;
  private readonly modeButtons = new Map<MapMode, HTMLButtonElement>();
  private pending = new Map<number, Pending>();
  private frame = 0;
  private blink: ReturnType<typeof setTimeout> | null = null;
  private cleanup: (() => void)[] = [];

  constructor(container: HTMLElement, join: JoinInfo, exits: GameExits) {
    this.root = el("div", "game", container);
    this.topbar = new TopBar(this.root, {
      setPause: (paused) => this.session.send({ case: "setPause", value: { paused } }),
      setSpeed: (speed) => this.setSpeed(speed),
      leave: () => {
        this.session.stop();
        clearSession(sessionStorage);
        exits.leave();
      },
    });
    const wrap = el("div", "mapwrap", this.root);
    this.canvas = el("canvas", "map", wrap);
    this.renderer = new Renderer(this.canvas);
    this.panel = new InfoPanel(wrap, {
      selectDivision: (id) => this.selectOnly(id),
      cancelOrders: () => this.cancelDivisionOrders(),
    });
    this.hint = el("div", "hint", wrap, S.hintSelect);
    // Below the map, not over it: the map fits the space above the bar.
    this.armyBar = new ArmyBar(this.root, {
      select: (army) => this.selectArmy(army),
      tool: (tool) => this.setTool(tool),
      pencil: (kind) => {
        this.pencil = kind;
        this.setTool("pencil");
      },
      brush: (size) => {
        this.size = size;
        this.setTool("brush");
      },
      start: (armyId) => this.sendToArmy({ case: "startOperations", value: { armyId } }),
      commander: (armyId, commander) => this.sendToArmy({ case: "setCommander", value: { armyId, commander } }),
      cancel: (armyId) => {
        this.setTool(null);
        this.sendToArmy({ case: "cancelOrders", value: { armyId } });
      },
    });
    this.legend = el("div", "legend", wrap);
    this.legend.hidden = true;
    this.legend.setAttribute("role", "group");
    this.legend.setAttribute("aria-label", S.legend);
    this.actual = el("button", "", this.legend, S.actual);
    this.projected = el("button", "", this.legend, S.projected);
    this.projected.title = S.projectionHint;
    for (const b of [this.actual, this.projected]) {
      b.type = "button";
      b.addEventListener("pointerdown", (e) => e.preventDefault());
      b.onclick = () => {
        this.hl.projected = b === this.projected;
        this.updateArmies();
      };
    }
    el("span", "current", this.legend, S.currentTarget);
    el("span", "next", this.legend, S.nextTarget);
    this.forecast = el("span", "forecast", this.legend);
    el("span", "projection-hint", this.legend, S.projectionHint);
    const modes = el("div", "mapmodes", wrap);
    modes.setAttribute("role", "group");
    modes.setAttribute("aria-label", S.mapMode);
    for (const mode of ["political", "terrain", "states"] as MapMode[]) {
      const b = el("button", "", modes, S.modes[mode]);
      b.type = "button";
      b.dataset.mode = mode;
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
      b.addEventListener("click", () => this.setMode(mode));
      this.modeButtons.set(mode, b);
    }
    this.setMode("political");
    this.toasts = new Toasts(wrap);
    this.lobby = new Lobby(wrap, () => this.session.send({ case: "startMatch", value: {} }));
    this.banner = el("div", "banner", wrap, S.reconnecting);
    this.banner.setAttribute("role", "status");
    this.banner.hidden = true;

    this.session = new Session(this.store, join, { url: defaultURL(), storage: sessionStorage }, {
      commandResult: (r) => this.onCommandResult(r),
      error: (e) => this.onServerError(e),
      state: (s) => this.onConn(s),
      fatal: (e) => exits.fatal(e),
    });
    this.cleanup.push(this.store.subscribe((c) => this.onChange(c)));

    const ro = new ResizeObserver(() => this.layout());
    ro.observe(wrap);
    this.cleanup.push(() => ro.disconnect());

    this.cleanup.push(
      attachInput(this.canvas, this.cam, {
        moved: () => this.requestDraw(),
        hover: (p) => this.setHover(p),
        click: (p, shift) => this.click(p, shift),
        rightClick: (p) => this.order(p),
        key: (e) => this.key(e),
        drawing: () => this.tool !== null && this.army !== 0,
        strokeStart: (p) => this.strokeStart(p),
        strokeCancel: () => this.resetStroke(),
        strokeMove: (p) => this.strokeMove(p),
        strokeEnd: (p) => this.strokeEnd(p),
      }),
    );

    // For screenshots and end-to-end checks.
    (window as unknown as { sandtable: unknown }).sandtable = this;
    this.updateChrome();
    this.session.start();
  }

  private onChange(c: Change) {
    if (c === "welcome" && this.store.static && this.store.static !== this.mapOf) {
      this.mapOf = this.store.static;
      this.geo = geometryFor(this.store.static);
      this.renderer.setMap(this.geo, this.store.static);
      // A map without states (the sample map) has no state map: it would be all one grey.
      const states = this.store.static.states.length > 0;
      this.modeButtons.get("states")!.hidden = !states;
      if (!states && this.hl.mode === "states") this.setMode("political");
      this.fitted = false;
      this.layout();
    }
    if (c === "snapshot" || c === "delta") {
      // Only own divisions that still exist stay selected.
      for (const id of this.selected) if (!this.store.division(id)?.own) this.selected.delete(id);
      for (const [seq, p] of this.pending) {
        if (p.applyTick >= 0 && this.store.tick >= p.applyTick) this.pending.delete(seq);
      }
      if (c === "snapshot") {
        this.pending.clear(); // a reconnect: earlier results will not come
        this.resetStroke();
      }
      this.syncPending();
      if (this.army && !this.store.army(this.army)) this.selectArmy(0);
    }
    this.updatePanel();
    this.updateChrome();
    this.updateArmies();
    this.requestDraw();
  }

  // ---- Army orders ----

  private updateArmies() {
    const shown = !this.armyBar.root.hidden;
    this.hl.army = this.army;
    const plans = this.store.armies.map((a) => this.plans.orders(a));
    this.hl.armies = plans;
    this.armyBar.update(this.store, { selected: this.army, tool: this.tool, pencil: this.pencil, size: this.size, plans });
    const army = plans.find((a) => a.id === this.army);
    const st = this.store.static;
    this.picture = army && st
      ? projection(st, this.store.provinces.map((p) => p.controller), this.store.factionId, army)
      : null;
    this.legend.hidden = !army;
    this.actual.setAttribute("aria-pressed", String(!this.hl.projected));
    this.projected.setAttribute("aria-pressed", String(this.hl.projected));
    this.canvas.classList.toggle("drawing", this.tool !== null);
    this.showPreview();
    if (shown !== !this.armyBar.root.hidden) {
      this.fitted = false;
      this.layout();
    }
  }

  selectArmy(army: number) {
    this.selected.clear();
    this.hl.province = -1;
    this.army = army;
    if (!army) this.hl.projected = false;
    this.updatePanel();
    this.setTool(null);
  }

  setTool(tool: Tool | null) {
    if (tool && !this.army) {
      this.toasts.show(S.needArmy);
      return;
    }
    this.tool = tool;
    this.stroke = null;
    this.strokeLast = null;
    this.updateArmies();
  }

  ordersOf(army: number): Army | null {
    const a = this.store.army(army);
    return a ? this.plans.orders(a) : null;
  }

  private sendToArmy(cmd: ArmyCommand) {
    this.inputError?.remove();
    const seq = this.session.command(cmd);
    if (!seq) {
      this.toasts.show(S.conn.closed, "error");
      return;
    }
    this.plans.sent(seq, cmd);
    this.updateArmies();
  }

  /**
   * Takes back the orders given to the selected divisions themselves: each is
   * ordered to stay where it is. One in an army goes back to its post.
   */
  cancelDivisionOrders() {
    let sent = false;
    for (const id of this.selected) {
      const d = this.store.division(id);
      if (!d?.own || d.retreating) continue;
      const seq = this.session.move(id, d.province);
      if (!seq) {
        this.toasts.show(S.conn.closed, "error");
        return;
      }
      this.pending.set(seq, { division: id, dest: d.province, applyTick: -1 });
      sent = true;
    }
    if (sent) {
      this.syncPending();
      this.requestDraw();
    }
  }

  /** The server validates again against its latest view, including earlier commands. */
  private fault(task: Task): string | null {
    const st = this.store.static;
    const army = this.ordersOf(this.army);
    if (!st || !army || !this.picture) return S.needArmy;
    const reason = checkTask(st, this.picture, army.queue.length, task);
    if (reason === null) return null;
    if (reason === RejectReason.NO_OBJECTIVE) return S.needFront;
    if (reason === RejectReason.PLAN_FULL && task.kind === TaskKind.OCCUPY &&
        this.picture.front?.kind === TaskKind.FIXED && this.picture.hasOccupation) return S.fixedLimit;
    if (isFront(task.kind) && task.provinces.length > MAX_FRONT) return S.lineTooLong;
    return S.reject[reason];
  }

  private queue(task: Task) {
    const fault = this.fault(task);
    if (fault) {
      // Corrections to the same drawing should not cover the map with old errors.
      this.inputError?.remove();
      this.inputError = this.toasts.show(fault, "error");
      return;
    }
    this.sendToArmy({ case: "queueOrder", value: { armyId: this.army, task } });
  }

  private begin(province: number): Stroke | null {
    if (!this.tool || !this.picture || !this.store.static) return null;
    const stroke = new Stroke(this.store.static, this.picture, this.tool, this.pencil, this.size);
    stroke.add(province);
    return stroke;
  }

  private strokeStart(p: Point) {
    if (!this.geo) return;
    this.strokeLast = this.cam.toWorld(p);
    this.hl.hover = this.geo.find(this.strokeLast);
    this.stroke = this.begin(this.hl.hover);
    this.showPreview();
  }

  private strokeMove(p: Point) {
    if (!this.stroke || !this.geo || !this.strokeLast || this.stroke.tool === "fill") return;
    const to = this.cam.toWorld(p);
    for (const cell of this.geo.crossed(this.strokeLast, to)) this.stroke.add(cell);
    this.strokeLast = to;
    this.hl.hover = this.geo.find(to);
    this.showPreview();
  }

  private strokeEnd(p: Point) {
    if (!this.stroke) return;
    this.strokeMove(p);
    const task = this.stroke.task();
    this.resetStroke();
    this.queue(task);
  }

  private resetStroke() {
    this.stroke = null;
    this.strokeLast = null;
    this.hl.hover = -1;
    this.showPreview();
  }

  /** Hover begins a tentative stroke. Once pressed, use only the locked selection. */
  private showPreview() {
    const drawing = this.stroke ?? (this.hl.hover >= 0 ? this.begin(this.hl.hover) : null);
    const task = drawing?.task();
    const fault = task ? this.fault(task) : null;
    this.hl.stroke = task ? { task, invalid: !!fault } : null;
    let forecast = this.picture;
    if (forecast && task && !fault) {
      forecast = projection(this.store.static!, forecast.control, forecast.faction, { front: forecast.front, queue: [task] });
    }
    this.hl.forecast = forecast;
    this.forecast.textContent = S.forecast(forecast?.front?.current.length ?? 0);
    this.hint.classList.toggle("invalid", !!fault);
    const hint = this.tool ? S.hintTool[this.tool] : this.army ? S.hintArmy : this.selected.size ? S.hintDivision : S.hintSelect;
    const text = fault ?? (task ? S.preview(S.task[task.kind], task.provinces.length) : hint);
    if (this.hint.textContent !== text) this.hint.textContent = text;
    this.requestDraw();
  }

  private onConn(s: ConnState) {
    this.conn = s;
    if (s === "closed") this.lost = true;
    if (s === "open") this.lost = false;
    this.updateChrome();
  }

  private updateChrome() {
    this.topbar.update(this.store, this.conn);
    this.lobby.update(this.store);
    this.banner.hidden = !this.lost;
  }

  setMode(mode: MapMode) {
    this.hl.mode = mode;
    for (const [m, b] of this.modeButtons) {
      b.classList.toggle("active", m === mode);
      b.setAttribute("aria-pressed", String(m === mode));
    }
    this.requestDraw();
  }

  /** The map geometry, for tests. */
  get geometry(): MapGeometry | null {
    return this.geo;
  }

  private setSpeed(speed: number) {
    if (!this.store.isHost) {
      this.toasts.show(S.speedHostOnly);
      return;
    }
    this.session.send({ case: "setSpeed", value: { speed } });
  }

  // ---- Selection and orders ----

  private click(p: Point, shift: boolean) {
    if (!this.geo) return;
    const hit = this.renderer.hit(p);
    if (hit && "division" in hit && this.store.division(hit.division)?.own) {
      const id = hit.division;
      if (this.army) this.selectArmy(0);
      if (!shift) {
        this.selected.clear();
        this.selected.add(id);
      } else if (this.selected.has(id)) this.selected.delete(id);
      else this.selected.add(id);
      this.hl.province = -1;
    } else if (hit && "overflow" in hit) {
      // A crowded province: its panel lists every division there.
      this.selected.clear();
      this.hl.province = hit.overflow;
    } else {
      if (!shift) this.selected.clear();
      this.hl.province = this.geo.find(this.cam.toWorld(p));
    }
    this.updatePanel();
    this.showPreview();
  }

  selectOnly(id: number) {
    if (!this.store.division(id)?.own) return;
    if (this.army) this.selectArmy(0);
    this.selected.clear();
    this.selected.add(id);
    this.hl.province = -1;
    this.updatePanel();
    this.showPreview();
  }

  clearSelection() {
    this.selectArmy(0);
  }

  /** An army rallies. Only explicitly selected counters receive manual division orders. */
  private order(p: Point) {
    if (!this.geo || this.stroke) return;
    const dest = this.geo.find(this.cam.toWorld(p));
    if (dest < 0) return;
    if (this.army) {
      this.queue({ kind: TaskKind.RALLY, provinces: [dest] });
      return;
    }
    for (const id of this.selected) {
      const seq = this.session.move(id, dest);
      if (!seq) {
        this.toasts.show(S.conn.closed, "error");
        return;
      }
      this.pending.set(seq, { division: id, dest, applyTick: -1 });
    }
    this.syncPending();
    this.requestDraw();
  }

  private onCommandResult(r: CommandResult) {
    const p = this.pending.get(r.clientSeq);
    if (r.status === CommandStatus.ACCEPTED) {
      if (p) p.applyTick = Number(r.applyTick);
      this.plans.accepted(r.clientSeq, Number(r.applyTick));
      return;
    }
    if (this.plans.rejected(r.clientSeq)) this.updateArmies();
    // Rejected on receipt, or (rarely) later when it was applied.
    this.pending.delete(r.clientSeq);
    this.syncPending();
    this.requestDraw();
    const name = p ? this.store.division(p.division)?.name : undefined;
    const reason = S.reject[r.reason] ?? S.reject[0];
    this.toasts.show(S.commandRejected(name ? `${name} — ${reason}` : reason), "error");
  }

  private onServerError(e: ServerError) {
    this.toasts.show(S.error[e.code] ?? e.message, "error");
  }

  private syncPending() {
    this.hl.pending = [...new Set([...this.pending.values()].map((p) => p.dest))];
  }

  // ---- Keys ----

  private key(e: KeyboardEvent) {
    const status = this.store.status;
    const tools: Record<string, Tool> = { f: "pencil", g: "brush", r: "fill" };
    if (e.key === "Escape") {
      if (this.tool) this.setTool(null);
      else this.clearSelection();
    } else if (tools[e.key.toLowerCase()]) {
      const tool = tools[e.key.toLowerCase()];
      this.setTool(this.tool === tool ? null : tool);
    } else if (e.key.toLowerCase() === "s") {
      this.cancelDivisionOrders();
    } else if (e.code === "Space" || e.key === " ") {
      e.preventDefault();
      if (status?.phase === MatchPhase.RUNNING) this.session.send({ case: "setPause", value: { paused: !status.paused } });
    } else if (e.key.length === 1 && e.key >= "1" && e.key <= "5") {
      this.setSpeed(Number(e.key));
    }
  }

  // ---- Drawing ----

  private updatePanel() {
    this.panel.update(this.store, this.selected, this.hl.province);
  }

  private layout() {
    this.renderer.resize();
    if (this.geo && !this.fitted && this.renderer.width > 1) {
      this.cam.fit(this.geo.bounds, this.renderer.width, this.renderer.height, 16, this.geo.typical);
      this.fitted = true;
    }
    this.draw();
  }

  private setHover(p: Point | null) {
    const id = p && this.geo ? this.geo.find(this.cam.toWorld(p)) : -1;
    const hit = p ? this.renderer.hit(p) : null;
    const own = hit && "division" in hit && this.store.division(hit.division)?.own;
    this.canvas.style.cursor =
      this.tool && this.army
        ? "crosshair"
        : own || (hit && "overflow" in hit)
          ? "pointer"
          : this.selected.size > 0 && id >= 0
            ? "crosshair"
            : "";
    if (id !== this.hl.hover) {
      this.hl.hover = id;
      this.showPreview();
    }
  }

  /** Screen position of a province's site, for tests. */
  screenOf(province: number): Point | null {
    if (!this.geo) return null;
    const r = this.canvas.getBoundingClientRect();
    const s = this.cam.toScreen(this.geo.sites[province]);
    return { x: s.x + r.left, y: s.y + r.top };
  }

  /** The province and the counter under a point in page coordinates, for tests. */
  probe(x: number, y: number): { province: number; hit: Hit | null } {
    const r = this.canvas.getBoundingClientRect();
    const p = { x: x - r.left, y: y - r.top };
    return { province: this.geo ? this.geo.find(this.cam.toWorld(p)) : -1, hit: this.renderer.hit(p) };
  }

  /** Screen position of a division's counter as last drawn, for tests. */
  counterOf(division: number): Point | null {
    const b = this.renderer.boxOf(division);
    if (!b) return null;
    const r = this.canvas.getBoundingClientRect();
    return { x: b.x + b.w / 2 + r.left, y: b.y + b.h / 2 + r.top };
  }

  /** Whether the last change is on screen: no frame is waiting to be drawn, for tests. */
  get drawn(): boolean {
    return this.frame === 0;
  }

  requestDraw() {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.draw();
    });
  }

  private draw() {
    const animating = this.renderer.draw(this.store, this.cam, this.hl, performance.now());
    // Battles blink; a slow timer is enough and costs nothing when there are none.
    if (animating && !this.blink) {
      this.blink = setTimeout(() => {
        this.blink = null;
        this.requestDraw();
      }, 150);
    }
  }

  destroy() {
    this.session.stop();
    for (const f of this.cleanup) f();
    if (this.frame) cancelAnimationFrame(this.frame);
    if (this.blink) clearTimeout(this.blink);
    this.root.remove();
    const w = window as unknown as { sandtable?: unknown };
    if (w.sandtable === this) delete w.sandtable;
  }
}
