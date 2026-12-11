// The game screen: map canvas plus the DOM around it, wired to one session.

import * as area from "../area";
import {
  type ArmyStages,
  checkLine,
  checkStages,
  lineArea,
  pocket,
  projection,
  refusedLine,
  stageAreas,
  waitingOn,
} from "../area";
import {
  ArmyNotice,
  CommandStatus,
  type CommandResult,
  Execution,
  type ExecutionMode,
  MatchPhase,
  RejectReason,
  type Error as ServerError,
} from "../gen/sandtable/v1/sandtable_pb";
import { Camera, geometryFor, type MapGeometry, type Point } from "../geometry";
import { attachInput } from "../input";
import { clearSession, type CommandCmd, type ConnState, defaultURL, Session, type JoinInfo } from "../net";
import {
  between,
  cancelCommand,
  commanderCommand,
  eraseResult,
  executionCommand,
  lineAt,
  type Lines,
  offensiveCommand,
  type Orders,
  Plans,
  Stroke,
  type Tool,
  withStage,
} from "../ops";
import { type Highlight, type Hit, type MapMode, Renderer, type StageArea } from "../render";
import { type Change, type Stage, type StaticInfo, Store } from "../store";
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
    pocket: null,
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
  private strokeMoved = 0; // the farthest the pointer got from strokeFrom, in pixels
  private pocketDown = false; // the pocket tool's click is on its way
  /** The ground of each army's stages as last worked out, and what it was worked out from. */
  private areas = { key: "", byArmy: new Map<number, StageArea[]>() };
  private waits = { key: "", byArmy: new Map<number, number[]>() };
  /** Each army's notice at the last view, to tell the player once when a new one comes. */
  private notices = new Map<number, ArmyNotice>();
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
      chain: (on) => {
        this.chain = on;
        this.updateArmies();
      },
      execute: (army, executing, mode) => this.execute(army, executing, mode),
      commander: (army, commander) => this.seat(army, commander),
      cancel: (army) => this.cancelArmy(army),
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

    // For screenshots and end-to-end checks: the game, and the rules of the ground a stage takes.
    (window as unknown as { sandtable: unknown; sandtableArea: unknown }).sandtable = this;
    (window as unknown as { sandtableArea: unknown }).sandtableArea = area;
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
      this.tellNotices(c === "snapshot");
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
    const waits = this.waitingOn();
    this.armyBar.update(this.store, { selected: this.army, tool: this.tool, chain: this.chain, plans: this.plans, waitingOn: waits });
    if (shown !== !this.armyBar.root.hidden) {
      // The bar takes room from the map when it appears (with the first snapshot): fit the map again.
      this.fitted = false;
      this.layout();
    }
    this.hl.army = this.army;
    const faction = this.store.factionId;
    const areas = this.stageAreas();
    this.hl.armies = this.store.armies.map((a) => ({
      id: a.id,
      faction,
      lines: { front: a.front, stages: a.stages, fallback: a.fallback },
      pending: this.plans.pendingLines(a.id),
      areas: areas.get(a.id) ?? [],
    }));
    if (this.tool !== "pocket") this.hl.pocket = null;
    this.hint.textContent = this.tool ? S.hintTool[this.tool] : S.hintSelect;
    this.canvas.classList.toggle("drawing", this.tool !== null);
  }

  // ---- The ground the stages take (docs/attack-lines-plan.md section 5.13) ----

  /** Who holds each province now. */
  private control(): number[] {
    return this.store.provinces.map((p) => p.controller);
  }

  /** The player's armies as the server has them: other armies' sent orders count only once applied. */
  private viewArmies(): ArmyStages[] {
    return this.store.armies.map((a) => ({ id: a.id, executing: a.executing, stages: a.stages, area: a.area }));
  }

  /**
   * The ground of each army's stages, the pending ones laid over the view's: the
   * running first stage's area from the server, the others worked out as if the
   * stages before them were done. Worked out again only when control, an army's
   * stages or what was sent changes.
   */
  private stageAreas(): Map<number, StageArea[]> {
    const st = this.store.static;
    if (!st) return new Map();
    const control = this.control();
    const views = this.viewArmies();
    const lines = this.store.armies.map((a) => this.plans.lines(a).stages);
    const key = JSON.stringify([control, views, lines]);
    if (key === this.areas.key) return this.areas.byArmy;
    const faction = this.store.factionId;
    const byArmy = new Map<number, StageArea[]>();
    views.forEach((army, i) => byArmy.set(army.id, stageAreas(st, control, faction, views, army, lines[i])));
    this.areas = { key, byArmy };
    return byArmy;
  }

  /** The armies each waiting army waits on, worked out again only when control or the armies change. */
  private waitingOn(): Map<number, number[]> {
    const st = this.store.static;
    const waiting = this.store.armies.filter(
      (a) => a.notice === ArmyNotice.WAITING_LINE_NOT_READY || a.notice === ArmyNotice.WAITING_NOT_TRAPPED,
    );
    if (!st || waiting.length === 0) return new Map();
    const control = this.control();
    const views = this.viewArmies();
    const key = JSON.stringify([control, views, waiting.map((a) => a.id)]);
    if (key === this.waits.key) return this.waits.byArmy;
    const faction = this.store.factionId;
    const byArmy = new Map(waiting.map((a) => [a.id, waitingOn(st, control, faction, views, a.id)]));
    this.waits = { key, byArmy };
    return byArmy;
  }

  /**
   * Tells the player once when an army starts waiting for a pocket, or stops
   * because its plan broke (issue #29). A new snapshot only remembers.
   */
  private tellNotices(quiet: boolean) {
    for (const a of this.store.armies) {
      const before = this.notices.get(a.id) ?? ArmyNotice.UNSPECIFIED;
      if (!quiet && a.notice !== ArmyNotice.UNSPECIFIED && a.notice !== before) {
        const stopped = a.notice !== ArmyNotice.WAITING_NOT_TRAPPED && a.notice !== ArmyNotice.WAITING_LINE_NOT_READY;
        this.toasts.show(S.noticeToast[a.notice](a.name), stopped ? "error" : "info", stopped ? 9000 : 6000);
      }
      this.notices.set(a.id, a.notice);
    }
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
   * The army's lines as they will be once what was sent is applied: new commands
   * are built on these. A finished stage that comes back on a late command is
   * not taken out: its ground is empty when its turn comes, and it is skipped
   * (docs/attack-lines-plan.md section 5.13).
   */
  linesOf(army: number): Lines | null {
    const a = this.store.army(army);
    return a ? this.plans.lines(a) : null;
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

  /** Cancel all: the lines go faint at once, and the divisions stop once the order arrives. */
  cancelArmy(army: number) {
    this.sendToArmy(army, cancelCommand(army), {
      lines: { front: [], stages: [], fallback: [] },
      orders: { executing: Execution.HOLD },
    });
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

  /** Checks stages before sending them, as the server will (section 5.3): the message for the first fault, or null. */
  private stageFault(army: number, stages: readonly Stage[]): string | null {
    const st = this.store.static;
    const a = this.store.army(army);
    if (!st || !a) return null;
    const fault = checkStages(st, this.control(), this.store.factionId, this.viewArmies(), army, a.stages, stages);
    if (!fault) return null;
    if (fault.fault.kind === "notTrapped") return S.notTrapped;
    if (fault.fault.kind === "outOfReach") return S.outOfReach;
    return fault.fault.why === "closing" ? S.openLineCoast : S.openLine;
  }

  /**
   * The alert for stages the server refused with NOT_TRAPPED: the server refuses a pocket out of
   * reach (no province of it touches ours) with the same reason, so the client looks again.
   */
  private notTrappedMessage(army: number, stages: readonly Stage[] | undefined): string {
    if (!stages) return S.notTrapped;
    return this.stageFault(army, stages) === S.outOfReach ? S.outOfReach : S.notTrapped;
  }

  /** The alert for stages the server refused with OPEN_LINE (section 5.3). */
  private openLineMessage(army: number, stages: readonly Stage[] | undefined): string {
    const st = this.store.static;
    const a = this.store.army(army);
    if (!st || !a || !stages) return S.openLine;
    const why = refusedLine(st, this.control(), this.store.factionId, this.viewArmies(), army, a.stages, stages);
    return why === "closing" ? S.openLineCoast : S.openLine;
  }

  /** The pocket tool over a province: what it would take if clicked (section 5.13). */
  private pocketAt(province: number): { kind: "ours" | "trapped" | "mainland" | "outOfReach"; area: number[]; stages: Stage[] } | null {
    const st = this.store.static;
    const a = this.store.army(this.army);
    if (!st || !a || province < 0 || !st.passable(province)) return null;
    const stages = this.plans.lines(a).stages;
    const picture = projection(st, this.control(), this.store.factionId, this.viewArmies(), a.id, stages, stages.length);
    const found = pocket(st, picture, this.store.factionId, province);
    return { kind: found.kind, area: found.kind === "trapped" ? found.area : [], stages };
  }

  private pocketClick(p: Point) {
    if (!this.geo || !this.army) return;
    const province = this.geo.find(this.world(p));
    const at = this.pocketAt(province);
    if (!at || at.kind === "ours") return; // only on ground that is not ours once the lines set are done
    if (at.kind === "mainland" || at.kind === "outOfReach") {
      this.toasts.show(at.kind === "mainland" ? S.notTrapped : S.outOfReach, "error");
      return;
    }
    const stages = withStage(at.stages, { kind: "pocket", provinces: [province] }, true);
    if (!stages) {
      this.toasts.show(S.stagesFull, "error");
      return;
    }
    const fault = this.stageFault(this.army, stages);
    if (fault) {
      this.toasts.show(fault, "error");
      return;
    }
    this.sendToArmy(this.army, offensiveCommand(this.army, stages), { lines: { stages } });
  }

  private world(p: Point): Point {
    return this.cam.toWorld(p);
  }

  private strokeStart(p: Point, shift: boolean) {
    const lines = this.linesOf(this.army);
    if (!this.geo || !this.tool || !lines) return;
    // Offensive lines and pockets need a front first; one just drawn and not yet applied counts.
    if ((this.tool === "offensive" || this.tool === "pocket") && lines.front.length === 0) {
      this.toasts.show(S.needFront);
      return;
    }
    if (this.tool === "pocket") {
      this.pocketDown = true;
      return;
    }
    const extend = shift || (this.tool === "offensive" && this.chain);
    this.stroke = new Stroke(this.tool, this.store, this.geo.sites, this.army, this.store.factionId, lines, extend);
    this.strokeLast = this.world(p);
    this.strokeFrom = p;
    this.strokeMoved = 0;
    this.stroke.add(this.geo.find(this.strokeLast), this.strokeLast);
    this.showStroke();
  }

  private strokeMove(p: Point) {
    if (!this.stroke || !this.geo || !this.strokeLast) return;
    const to = this.world(p);
    if (this.strokeFrom) this.strokeMoved = Math.max(this.strokeMoved, Math.hypot(p.x - this.strokeFrom.x, p.y - this.strokeFrom.y));
    // Every cell between two pointer events, not only the cell under each.
    for (const q of between(this.strokeLast, to, this.geo.typical / 4)) this.stroke.add(this.geo.find(q), q);
    this.strokeLast = to;
    this.showStroke();
  }

  private strokeEnd(p: Point) {
    if (this.pocketDown) {
      this.pocketDown = false;
      this.pocketClick(p);
      return;
    }
    const stroke = this.stroke;
    if (!stroke) return;
    this.strokeMove(p);
    const moved = this.strokeMoved;
    this.stroke = null;
    this.strokeLast = null;
    this.strokeFrom = null;
    this.hl.stroke = null;
    let done: ReturnType<Stroke["finish"]> = null;
    const lines = this.linesOf(stroke.army);
    if (stroke.tool === "erase" && lines && this.geo) {
      const hit = lineAt(p, lines, (q) => this.cam.toScreen(this.geo!.sites[q]), 12);
      done = eraseResult(stroke, lines, hit, moved);
    } else {
      done = stroke.finish();
    }
    // An offensive line whose ends do not join is not sent: the alert says why (section 5.3). It
    // comes first, before "too long" (section 5.13), so a line cut at 256 provinces is checked too.
    const drawn = done?.lines.stages ?? (stroke.tool === "offensive" && stroke.provinces.length > 0 ? stroke.stages() : null);
    const fault = drawn ? this.stageFault(stroke.army, drawn) : null;
    if (fault) this.toasts.show(fault, "error");
    else if (done) this.sendToArmy(stroke.army, done.cmd, { lines: done.lines });
    else if (stroke.tooLong) this.toasts.show(S.lineTooLong, "error");
    else if (stroke.stagesFull) this.toasts.show(S.stagesFull, "error");
    this.requestDraw();
  }

  private showStroke() {
    const s = this.stroke;
    this.hl.stroke = s ? { tool: s.tool, army: s.army, provinces: s.provinces, area: this.strokeArea(s) } : null;
    this.requestDraw();
  }

  /**
   * The ground an offensive line being drawn would take, in the picture of the
   * stages before it; null while its ends do not join (section 5.13).
   */
  private strokeArea(s: Stroke): number[] | null {
    const st = this.store.static;
    if (s.tool !== "offensive" || !st || s.provinces.length === 0) return null;
    const stages = s.stages();
    const a = this.store.army(s.army);
    if (!stages || !a) return null;
    const k = stages.length - 1;
    const faction = this.store.factionId;
    const picture = projection(st, this.control(), faction, this.viewArmies(), s.army, stages, k);
    if (checkLine(st, picture, faction, s.provinces)) return null;
    return lineArea(st, picture, faction, s.provinces);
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

  /**
   * For tests: the ground a new offensive line through these provinces would
   * take for this army (after its stages, as the preview shows it), or null if
   * its ends do not join.
   */
  previewLine(army: number, provinces: number[], extend = true): number[] | null {
    const a = this.store.army(army);
    const st = this.store.static;
    if (!a || !st || provinces.length === 0) return null;
    const stages = withStage(this.plans.lines(a).stages, { kind: "line", provinces }, extend);
    if (!stages) return null;
    const faction = this.store.factionId;
    const picture = projection(st, this.control(), faction, this.viewArmies(), army, stages, stages.length - 1);
    if (checkLine(st, picture, faction, provinces)) return null;
    return lineArea(st, picture, faction, provinces);
  }

  /** For tests: what the pocket tool would make of this province for the selected army. */
  pocketPreview(province: number): { kind: "ours" | "trapped" | "mainland" | "outOfReach"; area: number[] } | null {
    const at = this.pocketAt(province);
    return at ? { kind: at.kind, area: at.area } : null;
  }

  /** For tests: the ground of each stage of an army as drawn. */
  areasOf(army: number): StageArea[] {
    return this.stageAreas().get(army) ?? [];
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
    const refused = this.plans.rejected(r.clientSeq);
    if (refused) {
      this.updateArmies();
      this.requestDraw();
      if (r.reason === RejectReason.OPEN_LINE) this.toasts.show(this.openLineMessage(refused.army, refused.lines?.stages), "error");
      else if (r.reason === RejectReason.NOT_TRAPPED) this.toasts.show(this.notTrappedMessage(refused.army, refused.lines?.stages), "error");
      else this.toasts.show(S.commandRejected(S.reject[r.reason] ?? S.reject[0]), "error");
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
    const tools: Record<string, Tool> = { f: "front", g: "offensive", r: "pocket", b: "fallback", x: "erase" };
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
      this.hl.pocket = null;
      if (this.tool === "pocket" && this.army) {
        // The pocket tool works only on ground that is not ours once the lines set are done.
        const at = this.pocketAt(id);
        if (at && at.kind !== "ours") {
          const note = at.kind === "outOfReach" ? S.outOfReachShort : S.notTrappedShort;
          this.hl.pocket = { army: this.army, province: id, area: at.kind === "trapped" ? at.area : null, note };
        }
      }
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
