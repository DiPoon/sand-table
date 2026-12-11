// The game screen: map canvas plus the DOM around it, wired to one session.

import {
  CommandStatus,
  type CommandResult,
  type Execution,
  type ExecutionMode,
  MatchPhase,
  type Error as ServerError,
} from "../gen/sandtable/v1/sandtable_pb";
import { Camera, geometryFor, type MapGeometry, type Point } from "../geometry";
import { attachInput } from "../input";
import { clearSession, type CommandCmd, type ConnState, defaultURL, Session, type JoinInfo } from "../net";
import {
  between,
  commanderCommand,
  eraseLine,
  executionCommand,
  lineAt,
  type Lines,
  type Orders,
  Plans,
  Stroke,
  type Tool,
  withoutReached,
} from "../ops";
import { type Highlight, type Hit, type MapMode, Renderer } from "../render";
import { type Change, type StaticInfo, Store } from "../store";
import { S } from "../strings";
import { ArmyBar } from "./armies";
import { el } from "./dom";
import { Lobby } from "./lobby";
import { InfoPanel } from "./panel";
import { Toasts } from "./toast";
import { TopBar } from "./topbar";

/** A stroke that moves less than this many pixels is a click. */
const CLICK_PX = 4;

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
  };
  /** Lines and orders sent to armies and not yet in the view. */
  readonly plans = new Plans();
  /** The selected army (0 = none), the drawing tool, and whether new offensive lines are chained. */
  army = 0;
  tool: Tool | null = null;
  chain = false;
  private stroke: Stroke | null = null;
  private strokeLast: Point | null = null; // world point of the last pointer event of the stroke
  private strokeFrom: Point | null = null; // screen point where the stroke started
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
    this.panel = new InfoPanel(wrap, { selectDivision: (id) => this.selectOnly(id) });
    this.hint = el("div", "hint", wrap, S.hintSelect);
    // Below the map, not over it: the map fits the space above the bar.
    this.armyBar = new ArmyBar(this.root, {
      select: (army) => this.selectArmy(army),
      tool: (tool) => this.setTool(tool),
      chain: (on) => {
        this.chain = on;
        this.updateArmies();
      },
      execute: (army, executing, mode) => this.execute(army, executing, mode),
      commander: (army, commander) => this.seat(army, commander),
    });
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
        strokeStart: (p, shift) => this.strokeStart(p, shift),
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
        this.plans.clear();
      }
      this.plans.reached(this.store.tick);
      this.syncPending();
      if (this.army && !this.store.army(this.army)) this.selectArmy(0);
    }
    this.updatePanel();
    this.updateChrome();
    this.updateArmies();
    this.requestDraw();
  }

  // ---- Armies and lines (docs/operations-plan.md section 5.14) ----

  /** The army bar and the lines drawn on the map follow the store and what was sent. */
  private updateArmies() {
    const shown = !this.armyBar.root.hidden;
    this.armyBar.update(this.store, { selected: this.army, tool: this.tool, chain: this.chain, plans: this.plans });
    if (shown !== !this.armyBar.root.hidden) {
      // The bar takes room from the map when it appears (with the first snapshot): fit the map again.
      this.fitted = false;
      this.layout();
    }
    this.hl.army = this.army;
    // The map draws the lines new commands are built on: an offensive line at the front that the
    // faction already holds whole is left out, here as in linesOf, so that what is drawn is what
    // the eraser can click and what a new stroke builds on.
    const faction = this.store.factionId;
    this.hl.armies = this.store.armies.map((a) => {
      const pending = this.plans.pendingLines(a.id);
      if (pending.offensives) {
        const all = { front: [], offensives: pending.offensives, fallback: [] };
        pending.offensives = withoutReached(all, this.store, faction).offensives;
      }
      return {
        id: a.id,
        faction,
        lines: withoutReached({ front: a.front, offensives: a.offensives, fallback: a.fallback }, this.store, faction),
        pending,
      };
    });
    this.hint.textContent = this.tool ? S.hintTool[this.tool] : S.hintSelect;
    this.canvas.classList.toggle("drawing", this.tool !== null);
  }

  selectArmy(army: number) {
    this.army = army;
    if (!army) this.tool = null;
    this.updateArmies();
    this.requestDraw();
  }

  setTool(tool: Tool | null) {
    if (tool && !this.army) {
      this.toasts.show(S.needArmy);
      return;
    }
    this.tool = tool;
    this.updateArmies();
  }

  /**
   * The army's lines as they will be once what was sent is applied, without
   * offensive lines already taken whole: new commands are built on these.
   */
  linesOf(army: number): Lines | null {
    const a = this.store.army(army);
    return a ? withoutReached(this.plans.lines(a), this.store, this.store.factionId) : null;
  }

  /** The army's execution, mode and commander, with what was sent laid over them. */
  ordersOf(army: number): Orders | null {
    const a = this.store.army(army);
    return a ? this.plans.orders(a) : null;
  }

  private sendToArmy(army: number, cmd: CommandCmd, change: { lines?: Partial<Lines>; orders?: Partial<Orders> }) {
    const seq = this.session.command(cmd);
    if (!seq) {
      this.toasts.show(S.conn.closed, "error");
      return;
    }
    this.plans.sent(seq, army, change);
    this.updateArmies();
    this.requestDraw();
  }

  execute(army: number, executing: Execution, mode: ExecutionMode) {
    this.sendToArmy(army, executionCommand(army, executing, mode), { orders: { executing, mode } });
  }

  seat(army: number, commander: number) {
    this.sendToArmy(army, commanderCommand(army, commander), { orders: { commander } });
  }

  private world(p: Point): Point {
    return this.cam.toWorld(p);
  }

  private strokeStart(p: Point, shift: boolean) {
    const lines = this.linesOf(this.army);
    if (!this.geo || !this.tool || !lines) return;
    // An offensive line needs a front first; one just drawn and not yet applied counts.
    if (this.tool === "offensive" && lines.front.length === 0) {
      this.toasts.show(S.needFront);
      return;
    }
    const extend = shift || (this.tool === "offensive" && this.chain);
    this.stroke = new Stroke(this.tool, this.store, this.geo.sites, this.army, this.store.factionId, lines, extend);
    this.strokeLast = this.world(p);
    this.strokeFrom = p;
    this.stroke.add(this.geo.find(this.strokeLast), this.strokeLast);
    this.showStroke();
  }

  private strokeMove(p: Point) {
    if (!this.stroke || !this.geo || !this.strokeLast) return;
    const to = this.world(p);
    // Every cell between two pointer events, not only the cell under each.
    for (const q of between(this.strokeLast, to, this.geo.typical / 4)) this.stroke.add(this.geo.find(q), q);
    this.strokeLast = to;
    this.showStroke();
  }

  private strokeEnd(p: Point) {
    const stroke = this.stroke;
    if (!stroke) return;
    this.strokeMove(p);
    const from = this.strokeFrom;
    this.stroke = null;
    this.strokeLast = null;
    this.strokeFrom = null;
    this.hl.stroke = null;
    // A click (no drag) with the eraser removes the offensive or fallback line under it first;
    // only when there is none does it take the front cell under the pointer off the front.
    const click = !!from && Math.hypot(p.x - from.x, p.y - from.y) < CLICK_PX;
    let done = null;
    if (stroke.tool === "erase" && click && this.geo) {
      const lines = this.linesOf(stroke.army);
      if (lines) {
        const hit = lineAt(p, lines, (q) => this.cam.toScreen(this.geo!.sites[q]), 12);
        done = eraseLine(stroke.army, lines, hit);
      }
    }
    done ??= stroke.finish();
    if (done) this.sendToArmy(stroke.army, done.cmd, { lines: done.lines });
    else if (stroke.tooLong) this.toasts.show(S.lineTooLong, "error");
    this.requestDraw();
  }

  private showStroke() {
    const s = this.stroke;
    this.hl.stroke = s ? { tool: s.tool, army: s.army, provinces: s.provinces } : null;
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
      // A division of an army selects its army too.
      const army = this.store.division(id)!.army;
      if (army) this.selectArmy(army);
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
    this.requestDraw();
  }

  selectOnly(id: number) {
    if (!this.store.division(id)?.own) return;
    this.selected.clear();
    this.selected.add(id);
    this.hl.province = -1;
    this.updatePanel();
    this.requestDraw();
  }

  clearSelection() {
    this.selected.clear();
    this.hl.province = -1;
    this.updatePanel();
    this.requestDraw();
  }

  /** Right click: send every selected division to the province under the mouse. */
  private order(p: Point) {
    if (!this.geo || this.selected.size === 0) return;
    const dest = this.geo.find(this.cam.toWorld(p));
    if (dest < 0) return;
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
    if (this.plans.rejected(r.clientSeq)) {
      this.updateArmies();
      this.requestDraw();
      this.toasts.show(S.commandRejected(S.reject[r.reason] ?? S.reject[0]), "error");
      return;
    }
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
    const tools: Record<string, Tool> = { f: "front", g: "offensive", b: "fallback", x: "erase" };
    if (e.key === "Escape") {
      if (this.tool) this.setTool(null);
      else this.clearSelection();
    } else if (tools[e.key.toLowerCase()]) {
      const tool = tools[e.key.toLowerCase()];
      this.setTool(this.tool === tool ? null : tool);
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
      this.requestDraw();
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
