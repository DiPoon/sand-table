// The game screen: map canvas plus the DOM around it, wired to one session.

import { checkTask, nationNames, persistent } from "../area";
import {
  CommandStatus,
  type CommandResult,
  MatchPhase,
  RejectReason,
  type Error as ServerError,
  WorkKind,
} from "../gen/sandtable/v1/sandtable_pb";
import { MissionKind, Parting_What, TaskKind, Wait } from "../gen/sandtable/v1/staff_pb";
import { comeAlone, type Crossing, dangers, elsewhere, gathersIn, onwardFrom, restAshore, together, waitBare, type Way, waysOver } from "../crossing";
import { Camera, geometryFor, type MapGeometry, type Point, type Rect } from "../geometry";
import { type Followed, Guide, teaches } from "../guide";
import { carriesOn, hostNews, hostOf, peopleNews, type PeopleNews, peopleText, standstill, type Standstill } from "../people";
import { attachInput, type InputHandlers, letterOf } from "../input";
import { landsWithoutPort } from "../lack";
import { fallsText } from "../outcome";
import { dropOldPlans, Played } from "../played";
import { type Handed, type HandOver, handOverFrom, isNothing } from "../charge";
import { clearSession, type ClientMsg, type ConnState, defaultURL, loadSession, type JoinInfo, type Measured, note, Session } from "../net";
import { staffLoader } from "../staff";
import { metered, timed } from "../perf";
import { type ArmyCommand, assignable, covers, frontSize, independent, type Move, orderCommand, sharers, startable, stoppable, stopsOf, Stroke, type Tool } from "../ops";
import { armyColor, type Highlight, type Hit, type MapMode, Renderer } from "../render";
import { directlyLed, followers, isAtSea } from "../standing";
import {
  type Army, type Change, type Division, type Mission, type Person, type ProductionList, type StaticInfo, type Status, Store, type Task,
} from "../store";
import { clock, missionName, S } from "../strings";
import { ArmyBar } from "./armies";
import { CellsPanel, cellsAt, nationsList } from "./cells";
import { sat, satWith } from "../returning";
import { Confirm } from "./confirm";
import { el, setText } from "./dom";
import { GuideCard } from "./guide";
import { fetchMatch, type Opening } from "./join";
import { Lobby } from "./lobby";
import { Call, Search } from "./search";
import { EnemyShipsList } from "./enemy-ships";
import { NoticeLog } from "./log";
import { kept, Nations, percent } from "./nations";
import { InfoPanel } from "./panel";
import { CrewWindow } from "./crew";
import { leftBehind, PartyRows } from "./party";
import { ReplayScreen } from "./replay";
import { ResultCard } from "./result";
import { type ToastKind, Toasts } from "./toast";
import { SPEEDS, TopBar } from "./topbar";
import { EnemyShips, huntable } from "../enemy-ships";
import { calledOff, FLEET, FleetWatch, fleetNumber, isFleet, laneWithin, Prey, Sorties, watched, wholeFleets, wouldWatch } from "../fleets";
import { groupOf, listedIn, sections } from "../roster";
import { Repeats, type SeaEvent, type SeaNotice, seaNotices, SeaWatch } from "../sea-news";
import { ids, jobName, provinceName, WorksPanel } from "./works";
import { type ArmyEvent, type ArmyNotice, armyNotices, ArmyWatch, type Brink, BrinkWatch, bundle, greatLosses, type Happening, type Kill, killsOf, KillStory, refusal, Watch } from "../notices";
import { behindPort, boundThrough, closedBesides, closedWith, heldUp, insteadOf, offPort, openedWith, portsBeside, severedBy, WATER_LAYERS, water } from "../waters";
import type { BuildKind, BuildTool, Job, WorksCommand } from "../works";
import { whole } from "./dom";

export interface GameExits {
  /** The server refused us for good; go back to the join screen. `sought`: an opponent was being looked for in that seat. */
  fatal(e: ServerError, sought: boolean): void;
  /** The player left on purpose. The promise is kept when the connection is closed: the server has freed the faction by then. */
  leave(closed: Promise<void>, sought: boolean): void;
}

/** A stroke being drawn with a building tool. It is apart from the stroke of an army, which the views may take away. */
interface SiteStroke {
  cells: number[]; // the provinces it crossed, in order
  last: Point; // where the pointer was, on the map
  shift: boolean;
  from: Point | null; // where the button went down, until the pointer has moved far enough to draw: a hand that slips is clicking
}

/** How long a notice of a great loss stays. */
const GREAT_MS = 15_000;

/** What happens within this time is told in one notice. */
const NOTICE_MS = 400;
/**
 * A notice of something that goes on: who tells it, and its number there. Each of them counts for itself, so that a number
 * alone would mix them up: what goes on at sea, what happens to the same warships again and again, and enemies destroyed.
 */
type StoryKey = `${"sea" | "again" | "kills"} ${number}`;

/** How long a page that goes waits for the last marches (Session.leave). Late in a big match they take some 50 ms. */
const LEAVE_MS = 150;

/** So long, in ms, a preview asks for ways over the sea. A corps at many places has as many, and the match goes on meanwhile. */
const WAYS_MS = 3;

const ROOM = 80; // px across a province where a division is looked for, so that its counter stands apart from those next door

const SLIP = 6; // px a press with a building tool may move and still be a click

/**
 * A drawing that keeps the page longer than this, painting included, is followed by as long a rest
 * while the match runs. The army does not wait for the page (the staff and the connection are in a
 * thread of their own), but the page has more to do than draw: every tick brings a view to put in
 * the store and the panels, and the player clicks. Without the rest a slow map leaves no room for
 * either, and a click shows only after the next drawing. Shorter drawings follow one another at
 * once, as when the map is dragged: a click waits for one of them at the most.
 */
const REST_FROM_MS = 50;

/**
 * At the fast speeds a tick comes every 50 ms, sooner than anyone reads, and late in a match the
 * texts of the panels are half of what the page does for it. Ticks write them this often at the
 * most; what the player picks or orders is written at once.
 */
const PANELS_MS = 200;

/**
 * While the wheel turns, and this long after, a map that takes long to paint is stretched rather
 * than painted anew at every notch. Then it is drawn sharp.
 */
const ZOOM_MS = 150;

/** A rectangle no wider and no higher than this, in pixels, is a click that slipped, unless it takes in a counter of the player's that was not pressed. */
const SMALL_BOX = 16;

export class Game {
  readonly store = new Store();
  readonly cam = new Camera();
  readonly session: Session;
  readonly root: HTMLElement;
  readonly selected = new Set<number>();
  readonly toasts: Toasts;
  private readonly log: NoticeLog;
  /** For the host only: opens a new match. */
  private readonly renew: HTMLButtonElement;
  private readonly newcomer: HTMLElement;
  /** The status that the line above was asked for. */
  private newcomerOf: Store["status"] = null;
  private readonly enemyShips = new EnemyShips();
  private readonly enemyList: EnemyShipsList;
  private readonly crew: CrewWindow;
  private readonly canvas: HTMLCanvasElement;
  private readonly renderer: Renderer;
  private readonly panel: InfoPanel;
  private readonly topbar: TopBar;
  private readonly lobby: Lobby;
  private readonly guide = new Guide(localStorage);
  private readonly guideCard: GuideCard;
  private readonly result: ResultCard;
  /** The match that is over, watched again: a screen of its own over this one, whose map has no input meanwhile. */
  replay: ReplayScreen | null = null;
  /** Only opponents are left, and the map is without fog: who stands in the provinces clicked, and the bar below the map. */
  private cells: CellsPanel | null = null;
  private readonly watchBar: HTMLElement;
  private readonly watchText: HTMLElement;
  private readonly watchEnd: HTMLButtonElement;
  private nationsKey: HTMLElement | null = null;
  /** The provinces under the button when it went down. */
  private pressedCells: readonly number[] = [];
  /** The last snapshot was of the whole map. */
  private whole = false;
  private readonly attach: () => () => void;
  private detach: () => void;
  private readonly played = new Played(localStorage);
  private readonly nations: Nations;
  private readonly confirm: Confirm;
  private readonly watch = new Watch();
  /** What happened since the last notice. */
  private news: Happening[] = [];
  private readonly brinkWatch = new BrinkWatch();
  private brink: Brink | null = null;
  private readonly armyWatch = new ArmyWatch();
  private armyNews: ArmyEvent[] = [];
  private readonly seaWatch = new SeaWatch();
  private readonly prey = new Prey();
  private seaNews: SeaEvent[] = [];
  private kills: Kill[] = [];
  private readonly killStory = new KillStory();
  private readonly fleetWatch = new FleetWatch();
  private readonly sorties = new Sorties();
  /** The pointer is on the button that has a fleet keep the lanes. */
  private aiming = false;
  /** The notices of what goes on at sea: where each leads now, the one that is up, and its line in the list. */
  private readonly repeats = new Repeats();
  private readonly stories = new Map<StoryKey, { province: number; ships: number[]; fleet?: number; toast?: HTMLElement; line?: HTMLElement }>();
  /** What was told before there was a view to tell the time by. */
  private untimed: (() => void)[] = [];
  private telling: ReturnType<typeof setTimeout> | null = null;
  private readonly armyBar: ArmyBar;
  private readonly hint: HTMLElement;
  /** What is in hand, beside the pointer, while an occupation is painted. */
  private readonly held: HTMLElement;
  private readonly banner: HTMLElement;
  /** That the server paused the match, as nobody was heard from. */
  /** Why the match stands still, when it was not this player who paused it. */
  private readonly stopped: HTMLElement;
  /** Why the match stands still, when it is for another player. It takes no press: one who thinks while it stands gives orders all over the map. */
  private readonly why: HTMLElement;
  /** Stays up while the match goes on without a staff, or with one that holds the page up: a reload helps both. */
  private readonly staffless: HTMLElement;
  private conn: ConnState = "connecting";
  /** The player asks for the first time to be let in: it says so at once, before the server is heard. */
  private newcomes: boolean;
  /** Who is waited for to let the player in. */
  private readonly awaitedOf: HTMLElement;
  private lost = false; // the connection dropped and we are trying to get it back
  private geo: MapGeometry | null = null;
  private mapOf: StaticInfo | null = null;
  private fitted: { x: number; y: number; scale: number } | null = null;
  private hl: Highlight = {
    province: -1,
    hover: -1,
    selected: this.selected,
    pending: [],
    rings: new Set(),
    site: null,
    offered: [],
    havens: [],
    watched: [],
    loose: false,
    mode: "political",
    armies: [],
    army: 0,
    picked: new Set(),
    stroke: null,
  };
  /** Corps picked together with Ctrl, when there are several. */
  readonly picked = new Set<number>();
  /** The corps or field army whose divisions are listed at the side, 0 for those in no corps. Several if several are picked. */
  private listed: readonly number[] = [];
  /** Own divisions with moves queued in the last view. */
  private queued = new Set<number>();
  /** The speed sent but not in the status yet, so that quick presses add up. 0 = none. */
  private askedSpeed = 0;
  /** Divisions whose orders the server refused just now, by the reason shown. */
  private refused = new Map<string, Division[]>();
  /** Orders to cross the sea with warships that are not answered yet. */
  private readonly convoys = new Set<number>();
  /** What the cards show as picked along with warships. */
  private marked = "";
  readonly plans = this.store.plans;
  army = 0;
  tool: Tool | null = null;
  private editing?: bigint; // stable ID of the order being edited, undefined to append
  private painting = false; // successive occupation strokes extend a single mission
  private erase = false; // the eraser was chosen
  private holding = false; // Shift is down: the eraser for as long
  private sector = 0;
  private landSize = 1;
  private waterSize = 1; // a few provinces of it are a strait
  private stroke: Stroke | null = null;
  private strokeLast: Point | null = null;
  private inputError?: HTMLElement;
  private readonly legend: HTMLElement;
  private readonly works: WorksPanel;
  /** The building tool in hand, on the economy map. */
  buildTool: BuildTool | null = null;
  private site: SiteStroke | null = null;
  private asking = 0; // the timer of a preview that is not complete
  /** The corps that was selected when the player turned to raising divisions: they join it. */
  private raiseInto = 0;
  /** When each organization that the screen knows was founded, by its number: one with another is a new one. */
  private founded = new Map<number, number>();
  /** Where the railway being laid out by clicks starts. */
  private railFrom = -1;
  private readonly modeButtons = new Map<MapMode, HTMLButtonElement>();
  /** Moves of divisions not in the plan yet, by the number of the order. */
  private pending = new Map<number, Move[]>();
  /** Divisions whose orders are being taken back, by the number of the order, and those taken back since the last plan. */
  private recalls = new Map<number, number>();
  private recalled: number[] = [];
  /** The same for those at sea whose corps, or field army, has its orders cancelled. */
  private cancels = new Map<number, number[]>();
  private cancelled: number[] = [];
  /** The warships of each fleet in the last plan. */
  private crews = new Map<number, number[]>();
  /** The divisions of each corps then. */
  private ranks = new Map<number, number[]>();
  /** Warships were given another fleet, and no plan has shown it yet: the orders that are not answered, and whether one was accepted since the last plan. */
  private readonly regroups = new Set<number>();
  private regrouped = false;
  /** Who waits for the answer to an order, by its number (`whenTaken`). */
  private readonly whenAnswered = new Map<number, ((accepted: boolean) => void)[]>();
  /** When the panels were last written, and the wait until they are again (`PANELS_MS`). */
  private panelsAt = -Infinity;
  private panelsDue: ReturnType<typeof setTimeout> | null = null;
  private frame = 0;
  /**
   * A drawing waits for this to start: after a slow one while the match runs, the page is left free
   * as long again, so that the views that came meanwhile and the player's clicks get through before
   * the next (`REST_FROM_MS`).
   */
  private calm = 0;
  /** The wait for `calm`, before the frame is asked for. */
  private resting: ReturnType<typeof setTimeout> | null = null;
  /**
   * The browser paints a frame after it is drawn, and without a GPU that can take longer than the
   * drawing. A message posted after the drawing comes when the page is free again: until then
   * `drawnAt` is when the drawing started, and a drawing asked for meanwhile is `again`.
   */
  private readonly painted = new MessageChannel();
  private drawnAt = 0;
  private again = false;
  private finished = 0;
  private blink: ReturnType<typeof setTimeout> | null = null;
  /** What was under the pointer when the button went down: while the match runs it can walk on before the button is up. */
  private pressed: Hit | null | undefined;
  /** The land that was there: the keys can move the map before the button is up. */
  private ground: Point = { x: 0, y: 0 };
  /** That spot of the canvas: a notification stays there while the map moves. */
  private spot: Point = { x: 0, y: 0 };
  /** The rectangle that picks divisions: where it began, on the map, and the pointer, on the screen. */
  private box: { from: Point; to: Point } | null = null;
  private readonly marquee: HTMLElement;
  /** The camera of the last drawing. */
  private seen = { x: 0, y: 0, scale: 0 };
  /** Where the pointer was last over the map, or null. */
  private pointer: Point | null = null;
  /** The zoom of the last move of the camera by hand, until when it counts as turning, and the sharp drawing after it. */
  private zoomed = 0;
  private zooming = 0;
  private settle: ReturnType<typeof setTimeout> | null = null;
  private cleanup: (() => void)[] = [];

  constructor(container: HTMLElement, private readonly join: JoinInfo, exits: GameExits, private opening?: Opening) {
    this.root = el("div", "game", container);
    this.sought = !!join.sought;
    this.looking = !!join.versus || this.sought;
    this.call = new Call(!!join.versus);
    this.cleanup.push(() => this.call.destroy());
    const leave = () => {
      const sought = this.store.status?.searchLeft !== undefined;
      const closed = this.session.stop();
      clearSession(sessionStorage);
      exits.leave(closed, sought);
    };
    this.topbar = new TopBar(this.root, {
      setPause: (paused) => this.control({ case: "setPause", value: { paused } }),
      setSpeed: (speed) => this.setSpeed(speed),
      surrender: () => this.askSurrender(),
      nations: () => this.showNations(!!this.nations.root.hidden),
      crew: () => {
        this.crew.open(!!this.crew.root.hidden);
        this.crew.update(this.store);
      },
      leave: () => leave(),
    });
    const wrap = el("div", "mapwrap", this.root);
    this.canvas = el("canvas", "map", wrap);
    this.renderer = new Renderer(this.canvas, () => this.requestDraw());
    this.panel = new InfoPanel(wrap, {
      selectDivision: (id, add) => (add ? this.toggle([id], true) : this.selectOnly(id)),
      selectHere: (province, add) => this.selectHere(province, add),
      cancelOrders: () => this.cancelDivisionOrders(),
      watch: () => this.watchLanes(),
      assign: (corps) => this.assign(corps),
      works: (cmds) => this.sendWorks(cmds),
      raze: (kind, province, other) => this.askRaze(kind, province, other),
      rally: (province, on) => this.sendRally(province, on),
      closePort: (province, on) => this.closePort(province, on),
      pick: (ids) => this.pick(ids),
      find: (id) => this.find(id),
      giveUnits: (divisions, seat) => this.handOver({ corps: [], divisions, works: false }, seat),
      aimWatch: (on) => {
        this.aiming = on;
        this.showPreview();
      },
    }, this.sorties);
    this.hint = el("div", "hint", wrap, S.hintSelect);
    // Below the map, not over it: the map fits the space above the bar.
    this.armyBar = new ArmyBar(this.root, {
      select: (army, add) => (add ? this.pickCorps(army) : this.selectArmy(army)),
      loose: () => {
        if (this.buildTool) this.setBuildTool(null);
        this.selectArmy(0, [0]);
      },
      fleet: (fleet, add) => this.pickFleet(fleet, add),
      group: () => this.group(),
      dissolve: () => this.askDissolve(),
      cancel: () => this.cancelArmyOrders(),
      run: (start) => this.run(start),
      tool: (tool) => this.setTool(tool),
      edit: (orderId) => this.editOrder(orderId),
      brush: (erase) => this.hold({ erase }),
      brushSize: (size) => this.hold({ size }),
      sector: (corps) => {
        this.sector = corps;
        this.setTool("sector");
      },
      send: (cmd) => this.sendToArmy(cmd),
      pick: (ids) => this.pick(ids),
      give: (corps, seat) => this.handOver({ corps, divisions: [], works: false }, seat),
    }, this.sorties);
    this.watchBar = el("div", "watch-bar", this.root);
    this.watchBar.hidden = true;
    this.watchText = el("span", "", this.watchBar);
    this.watchEnd = el("button", "primary end-here", this.watchBar, S.watch.end);
    this.watchEnd.type = "button";
    this.watchEnd.title = S.watch.endHint;
    this.watchEnd.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
    this.watchEnd.addEventListener("click", () => this.askEnd());
    this.marquee = el("div", "marquee", wrap);
    this.marquee.hidden = true;
    this.held = el("div", "held-tool", wrap);
    this.held.hidden = true;
    this.held.setAttribute("aria-hidden", "true");
    this.legend = el("div", "legend", wrap);
    this.legend.hidden = true;
    this.legend.setAttribute("aria-label", S.legend);
    const bar = el("div", "mapbar", wrap);
    const modes = el("div", "mapmodes", bar);
    modes.setAttribute("role", "group");
    modes.setAttribute("aria-label", S.mapMode);
    for (const mode of ["political", "terrain", "economy"] as MapMode[]) {
      const b = el("button", "", modes, S.modes[mode]);
      b.type = "button";
      b.dataset.mode = mode;
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
      b.addEventListener("click", () => this.setMode(mode));
      this.modeButtons.set(mode, b);
    }
    this.works = new WorksPanel(wrap, {
      tool: (tool) => this.setBuildTool(tool),
      send: (cmds) => this.sendWorks(cmds),
      list: (list) => this.sendList(list),
      cancel: (job) => this.cancelJob(job),
      show: (province) => this.showProvince(province),
      rally: (province, on) => this.sendRally(province, on),
      open: () => this.closeWaters(this.store.supply.forbidden, false),
      brush: (erase) => this.hold({ erase }),
      brushSize: (size) => this.hold({ size }),
      give: (seat) => this.handOver({ corps: [], divisions: [], works: true }, seat),
    });
    this.setMode("political");
    // They open in the same place.
    this.log = new NoticeLog(bar, wrap, () => {
      this.enemyList.open(false);
      this.crew.open(false);
      this.toasts.unfold();
    });
    this.enemyList = new EnemyShipsList(bar, wrap, (province) => this.showEnemies(province), (ids) => this.chaseListed(ids), () => {
      this.log.open(false);
      this.crew.open(false);
    });
    this.crew = new CrewWindow(wrap, {
      handOver: (what, seat) => this.handOver(what, seat),
      appoint: (seat) => this.control({ case: "appointPersonnel", value: { seat } }),
      remove: (seat) => this.askRemove(seat),
      show: (corps) => this.showArmies([corps]),
    }, () => {
      this.log.open(false);
      this.enemyList.open(false);
    });
    this.renew = el("button", "renew", bar, S.renew);
    this.renew.type = "button";
    this.renew.title = S.renewHint;
    this.renew.hidden = true;
    this.renew.addEventListener("pointerdown", (e) => e.preventDefault());
    this.renew.addEventListener("click", () => this.askRenew());
    this.newcomer = el("p", "newcomer", bar, S.renewNewcomer);
    this.newcomer.setAttribute("role", "status");
    this.newcomer.hidden = true;
    this.toasts = new Toasts(wrap, () => this.armed, () => this.log.open(true));
    this.guideCard = new GuideCard(wrap, () => this.followAlong(false));
    this.nations = new Nations(wrap, () => this.showNations(false));
    const rematch = () => this.control({ case: "rematch", value: {} });
    this.lobby = new Lobby(wrap, {
      start: () => this.control({ case: "startMatch", value: {} }),
      next: rematch,
      watch: () => this.watchAgain(),
      fill: (fill) => this.control({ case: "setOpponents", value: { fill } }),
      limit: (ticks) => this.control({ case: "setTimeLimit", value: { ticks: BigInt(ticks) } }),
      guide: (on) => this.followAlong(on),
      answer: (request, accept) => this.answer(request, accept),
      handOver: (what, seat) => this.handOver(what, seat),
      map: (scenario) => this.control({ case: "setScenario", value: { scenario } }),
      move: (faction) => this.control({ case: "takeFaction", value: { faction } }),
    });
    this.search = new Search(wrap, () => {
      if (this.control({ case: "startMatch", value: {} })) this.hurried = true;
    }, leave);
    this.cleanup.push(() => this.search.destroy());
    this.result = new ResultCard(wrap, rematch, () => this.watchAgain(), () => this.updateChrome());
    this.confirm = new Confirm(wrap);
    this.cleanup.push(() => this.confirm.close());
    this.banner = el("div", "banner", wrap, S.reconnecting);
    this.banner.setAttribute("role", "status");
    this.banner.hidden = true;
    this.awaited = el("div", "banner asking", wrap);
    this.awaited.setAttribute("role", "status");
    this.awaited.hidden = true;
    this.awaitedOf = el("span", undefined, this.awaited);
    this.newcomes = !!join.beside && !loadSession(sessionStorage);
    el("button", "", this.awaited, S.asking.stop).addEventListener("click", leave);
    this.stopped = el("div", "banner stopped", wrap);
    this.stopped.setAttribute("role", "status");
    el("span", undefined, this.stopped, S.unattended);
    el("button", "primary", this.stopped, S.resume).addEventListener("click", () => this.control({ case: "setPause", value: { paused: false } }));
    this.stopped.hidden = true;
    this.why = el("div", "standstill", wrap);
    this.why.setAttribute("role", "status");
    this.why.hidden = true;
    this.party = new PartyRows(wrap, { answer: (request, accept) => this.answer(request, accept), handOver: (what, seat) => this.handOver(what, seat) });
    this.staffless = el("div", "banner staffless", wrap);
    this.staffless.setAttribute("role", "status");
    const staffTrouble = el("span", undefined, this.staffless);
    el("button", "primary", this.staffless, S.reload).addEventListener("click", () => location.reload());
    this.staffless.hidden = true;

    dropOldPlans(localStorage);
    this.session = new Session(
      this.store,
      join,
      { url: defaultURL(), storage: sessionStorage },
      {
        commandResult: (r) => this.onCommandResult(r),
        error: (e) => this.onServerError(e),
        message: (m) => {
          if (m.msg.case === "handedOver") this.tellHandOver(handOverFrom(m.msg.value));
        },
        staff: (what, count = 0) => {
          if (what === "forgotten") return this.announce(S.planForgotten, "error", 15_000, undefined, S.planForgottenShort);
          if (what === "undone") return this.announce(S.planUndone, "error", 15_000);
          if (what === "unheard") return this.announce(S.commandsUnheard(count), "error", 15_000);
          if (what === "short") return this.announce(S.planShort(count), "error", 15_000);
          if (what === "oversized") return this.announce(S.planOversized, "error", 15_000);
          staffTrouble.textContent = what === "inpage" ? S.staffInPage : S.staffDown;
          this.staffless.hidden = false;
          if (what === "inpage") return; // it takes orders all the same
          this.toasts.show(what === "broken" ? S.staffBroken : S.staffUnstarted, "error", 15_000);
          this.showPreview(); // the hint under a tool says what can still be done
        },
        behind: () => this.announce(S.fellBehind, "error", 15_000),
        state: (s) => this.onConn(s),
        fatal: (e) => exits.fatal(e, this.looking && this.sought),
      },
    );
    this.cleanup.push(this.store.subscribe((c) => this.onChange(c)));
    this.painted.port1.onmessage = () => this.freed();
    this.cleanup.push(() => this.painted.port1.close());

    const ro = new ResizeObserver(() => this.layout());
    ro.observe(wrap);
    this.cleanup.push(() => ro.disconnect());

    const handlers: InputHandlers = {
      moved: () => {
        if (this.cam.scale !== this.zoomed) this.zooming = performance.now() + ZOOM_MS;
        this.zoomed = this.cam.scale;
        this.requestDraw();
      },
      glide: (dx, dy) => {
        if (!this.geo) return;
        this.cam.glide(dx, dy, this.geo.bounds, this.renderer.width, this.renderer.height);
        this.requestDraw();
      },
      // The tools that take a click leave the drag to the map.
      picking: () => this.tool === null && !this.store.whole,
      pickStart: () => this.setBox({ from: this.ground, to: this.cam.toScreen(this.ground) }),
      pickMove: (p) => this.box && this.setBox({ ...this.box, to: p }),
      pickEnd: (p, add) => this.pickBox(p, add),
      pickCancel: () => this.setBox(null),
      hover: (p) => this.setHover(p),
      over: (x, y) => this.toasts.follow(x, y),
      press: (p) => {
        this.catchUp();
        this.pressed = this.renderer.hit(p);
        if (this.store.whole && this.geo) this.pressedCells = cellsAt(p, this.renderer, this.cam, this.geo, this.store);
        this.ground = this.cam.toWorld(p);
        this.spot = p;
      },
      click: (p, add) => this.click(p, add),
      rightClick: (p, shift) => {
        this.catchUp();
        this.order(p, shift);
      },
      key: (e) => {
        this.catchUp();
        this.key(e);
      },
      shift: (holding) => this.hold({ holding }),
      drawing: () => this.buildTool !== null || (this.tool === "occupy" && this.army !== 0),
      strokeStart: (p, shift) => (this.building ? this.siteStart(p, shift) : this.strokeStart(p)),
      strokeCancel: () => this.resetStroke(),
      strokeMove: (p) => (this.building ? this.siteMove(p) : this.strokeMove(p)),
      strokeEnd: (p) => (this.building ? this.siteEnd(p) : this.strokeEnd(p)),
    };
    this.attach = () => attachInput(this.canvas, this.cam, handlers);
    this.detach = this.attach();
    this.cleanup.push(() => this.detach());

    this.store.designator.start(staffLoader(), () => this.showPreview());

    // For screenshots and end-to-end checks.
    (window as unknown as { sandtable: unknown }).sandtable = this;
    this.updateChrome();
    const hidden = () => {
      this.session.leave();
      if (!this.store.heldBack()) return;
      // A closed tab takes its workers with it at once, before they have sent the marches. They work on while this waits.
      const until = performance.now() + LEAVE_MS;
      while (performance.now() < until);
    };
    addEventListener("pagehide", hidden);
    this.cleanup.push(() => removeEventListener("pagehide", hidden));
    this.session.start();
  }

  private onChange(c: Change) {
    if (c === "welcome" || c === "charge") this.callToAnswer();
    if (c === "welcome" || c === "snapshot" || c === "charge") this.tellOffices();
    if (c === "snapshot" || c === "charge") satWith(localStorage, this.store.matchKey, this.store.charge?.others.map((p) => p.name) ?? []);
    if (c === "snapshot" || this.store.status?.speed === this.askedSpeed) this.askedSpeed = 0;
    if (c === "status" || c === "delta") this.seat.lobby = this.store.status?.phase === MatchPhase.LOBBY;
    if (c === "welcome" && this.store.static && this.store.static !== this.mapOf) {
      this.mapOf = this.store.static;
      this.geo = geometryFor(this.store.static);
      this.renderer.setMap(this.geo, this.store.static);
      this.fitted = null;
      this.layout();
    }
    if (c === "snapshot" || c === "delta") {
      // Only own divisions that still exist stay selected.
      for (const id of this.selected) if (!this.store.division(id)?.own) this.selected.delete(id);
      if (c === "snapshot") {
        // What was not answered before the connection broke never will be.
        this.recalls.clear();
        this.recalled = [];
        this.cancels.clear();
        this.cancelled = [];
        this.regroups.clear();
        this.regrouped = false;
        this.whenAnswered.clear();
        this.pending.clear(); // a reconnect: earlier results will not come
        this.confirm.close(); // what it asked about may have changed, and a yes would go on from there
        this.surrender = this.store.surrendering ? -1 : 0;
        this.guide.rejoined();
        this.toldReading = this.store.status?.players.some((p) => this.store.isMe(p) && p.reading) ?? false;
        this.resetStroke();
        const lapsed = this.plans.takeLapsed();
        const seat = { scenario: this.store.status?.scenario ?? "", faction: this.store.factionId, lobby: this.store.status?.phase === MatchPhase.LOBBY };
        const before = this.seat;
        this.lobby.arrived(seat.scenario, this.matchKey === this.store.matchKey, !!this.store.charge);
        this.seat = seat;
        if (this.matchKey && (this.matchKey !== this.store.matchKey || before.faction !== seat.faction)) {
          this.startOver();
          // Back on the map this page had, when the ones between never came: it opened anew all the same.
          const again = before.lobby && seat.lobby && this.matchKey !== this.store.matchKey;
          if (before.scenario !== seat.scenario || again) this.lobby.tellMap();
          else if (this.matchKey !== this.store.matchKey) this.toasts.show(S.end.newMatch);
        } else {
          if (this.store.whole) this.beginWatching();
          else if (lapsed.divisions) this.announce(S.lapsedDivisions(lapsed.divisions), "error", 10_000);
          if (lapsed.corps && !this.store.whole) this.announce(S.lapsedCorps(lapsed.corps), "error", 10_000);
        }
        this.matchKey = this.store.matchKey;
        sat(localStorage, this.matchKey, this.store.static!.factions[this.store.factionId - 1].key);
        if (this.whole && !this.store.whole) this.look([]);
        if (this.store.whole && this.hl.mode === "economy") this.setMode("political");
        this.whole = this.store.whole;
        this.watch.reset();
        this.killStory.joined(this.store.tick);
        this.seaWatch.reset();
        this.prey.reset();
        this.fleetWatch.reset();
        this.sorties.reset();
        this.enemyShips.reset();
        for (const note of this.untimed.splice(0)) note();
        if (this.surrender && this.store.status?.paused) this.toasts.show(S.surrenderLater, "info", 8000);
      }
      this.sorties.observe(this.store);
      this.prey.observe(this.store, performance.now());
      timed("notices", () => {
        this.seaNews.push(...this.seaWatch.observe(this.store.mine));
        this.kills.push(...killsOf(this.store));
        this.brink = (!this.store.whole && this.brinkWatch.observe(this.store)) || this.brink;
        this.tell(this.watch.observe(this.store));
        this.enemyList.update(this.store, this.enemyShips.observe(this.store));
      });
    }
    if (c === "snapshot") this.toldPartings = 0;
    if (c === "snapshot" || c === "delta" || c === "plan") this.tellPartings();
    if (c === "plan") {
      this.regrouped = false;
      this.tellRecalled();
      this.tellCancelled();
    }
    if (c === "snapshot" || c === "delta" || c === "plan") {
      timed("notices", () => {
        this.followFleets();
        this.followCorps();
        this.tellWatches();
        this.syncPending();
        this.followUp();
        this.alertChanges();
      });
    }
    // Another match is open, or this one was brought back from before its end.
    if (this.replay && (this.store.matchKey !== this.replay.matchKey || this.store.status?.phase !== MatchPhase.ENDED)) this.replay.close();
    this.openAs(c);
    this.tellFound(c);
    this.tellFallen();
    this.tellPeople(c);
    this.tellAim();
    this.confirm.update();
    timed("chrome", () => this.updateChrome());
    const wait = this.panelsAt + PANELS_MS - performance.now();
    if (c === "delta" && wait > 0) {
      timed("armies", () => this.updateArmies(false)); // the map draws from it
      this.panelsDue ??= setTimeout(() => this.showPanels(), wait);
    } else this.showPanels();
    this.requestDraw();
  }

  /** Writes the panel, the cards of the corps and the list of production anew. */
  private showPanels() {
    if (this.panelsDue) clearTimeout(this.panelsDue);
    this.panelsDue = null;
    this.panelsAt = performance.now();
    timed("panel", () => this.updatePanel());
    timed("armies", () => this.updateArmies());
    timed("works", () => this.updateWorks());
  }

  /** What the player does next goes by what is picked, and a list drops those that have left it as it is written. */
  private catchUp() {
    if (this.panelsDue) this.showPanels();
  }

  /** Whether the server was asked for the match as it was picked on this connection. */
  private openingAsked = false;

  private readonly search: Search;
  private readonly call: Call;
  /** The requests to lead the nation too that there were last, by their numbers. */
  private calledFor: number[] = [];
  /** An opponent is being looked for, and what became of it is still to be told. */
  private looking: boolean;
  /** The server had this player in the room as one who looks. */
  private sought: boolean;
  /** The player did not want to wait for one. */
  private hurried = false;

  /** Tells who the opponent is, once the match is on. */
  private tellFound(c: Change) {
    const { status, factionId, joined } = this.store;
    if (!status || !joined) return;
    if (status.searchLeft !== undefined) {
      this.looking = this.sought = true;
      // Nobody is to wait for one who reads, and the next page is not to begin with it in the middle of the match.
      this.guide.putOff();
    }
    if (!this.looking) return;
    if (status.phase === MatchPhase.LOBBY) {
      // It was given up while the connection was lost, or the server was started again: it is a lobby like any other.
      if (c === "snapshot" && status.searchLeft === undefined) {
        this.looking = false;
        this.toasts.show(S.versus.dropped, "info", 10_000);
      }
      return;
    }
    this.looking = false;
    this.guide.putOff();
    const rival = status.players.find((p) => p.factionId !== factionId);
    const text = rival ? S.versus.found(this.who(rival)) : this.hurried ? "" : S.versus.computer;
    if (text) {
      const line = this.log.add(text, "info", clock(this.store.tick));
      this.whenSeen(() => this.toasts.show(text, "info", 10_000, undefined, () => this.log.missed(line)));
    }
    this.call.ring(rival ? S.versus.foundTitle : S.versus.computerTitle);
  }

  /** Somebody asks to lead the nation too, and waits for an answer: the row says so, but not to who is in another tab. */
  private callToAnswer() {
    const before = this.calledFor;
    this.calledFor = this.store.requests.map((r) => r.request);
    const fresh = this.store.requests.find((r) => !before.includes(r.request));
    if (fresh) this.call.ring(S.charge.asksTitle(fresh.name));
    else if (before.length) {
      const last = this.store.requests.at(-1);
      if (last) this.call.retitle(S.charge.asksTitle(last.name)); // whom it named may have given up
      else this.call.hush();
    }
  }

  /** Now, or when the player is back from another tab: what is up for some seconds would be gone by then. */
  private whenSeen(show: () => void) {
    if (!document.hidden) return show();
    const seen = () => {
      if (document.hidden) return;
      document.removeEventListener("visibilitychange", seen);
      show();
    };
    document.addEventListener("visibilitychange", seen);
    this.cleanup.push(() => document.removeEventListener("visibilitychange", seen));
  }

  /**
   * Has the match be as it was picked before joining, and starts it if that was wanted: then no lobby is seen. If
   * somebody else is there by now, they meet in the lobby, and it is the host who picks.
   */
  private openAs(c: Change) {
    const { opening, store: { status, joined } } = this;
    if (c === "welcome") this.openingAsked = false;
    if (!opening || !status || !joined) return;
    if (status.phase !== MatchPhase.LOBBY || status.players.length > 1 || !this.store.isHost) {
      this.opening = undefined;
      const host = hostOf(status);
      if (!this.openingAsked && host && !this.store.isHost) this.toasts.show(S.title.first(host.name), "info", 8000);
      return;
    }
    if (this.openingAsked || !this.session.ready) return;
    this.openingAsked = true;
    const { fill, timeLimit, start } = opening;
    if (fill !== status.fillWithOpponents) this.control({ case: "setOpponents", value: { fill } });
    if (timeLimit !== status.timeLimit) this.control({ case: "setTimeLimit", value: { ticks: BigInt(timeLimit) } });
    if (start) this.control({ case: "startMatch", value: {} });
    else this.opening = undefined; // from here on it is for the lobby
  }

  /** The match of the last snapshot, and where the player was in it. */
  private matchKey = "";
  private seat = { scenario: "", faction: 0, lobby: false };
  /** The defeats already told. */
  private fallen: Status["defeats"] | null = null;
  /** The surrender sent and not refused, or -1 for one from before the page joined again: once is enough. */
  private surrender = 0;

  /** The match whose aim has been told. */
  private aimOf: string | null = null;

  private tellAim() {
    const { status, timeLimit, matchKey, joined } = this.store;
    if (!joined || this.store.whole || !timeLimit || status?.phase !== MatchPhase.RUNNING || this.aimOf === matchKey) return;
    this.aimOf = matchKey;
    this.toasts.show(S.aim, "info", 10_000);
  }

  /** With three sides or more the others play on when one falls. */
  private tellFallen() {
    const { status, static: st, factionId } = this.store;
    if (!status) return;
    const told = this.fallen;
    this.fallen = status.defeats;
    if (!told || told === status.defeats || status.phase !== MatchPhase.RUNNING) return;
    const fell = status.defeats.filter((d) => d.factionId !== factionId && !told.some((t) => t.factionId === d.factionId));
    const name = (id: number) => st?.faction(id)?.name || st?.faction(id)?.key || "?";
    if (fell.length) this.announce(fallsText(fell, factionId, name), "info", 10_000);
  }

  /** The state of the room that the news of the others was last read from. */
  private room: Status | null = null;
  /** Who opened the match whose lobby this is, if they ended one that ran: those who played it read it there. */
  private opened = "";
  /** Whether the connection has held since. */
  private steady = false;
  /** What is up of that news, by what it is about: what comes next about the same takes its place. */
  private readonly peopleToasts = new Map<string, HTMLElement>();

  /** A person with their nation. */
  private who({ name, factionId }: Person): string {
    const nation = this.store.static?.faction(factionId);
    return S.people.who(name, nation?.name || nation?.key || "");
  }

  /** What the other people did to the match. One who joins again hears nothing of what was done meanwhile: the screen shows how it stands. */
  private tellPeople(c: Change) {
    const { status } = this.store;
    const before = this.room;
    this.room = status;
    const steady = this.steady;
    if (c === "welcome") this.steady = true;
    if (!before || !status || before === status) return;
    if (c === "welcome") {
      // On the connection that showed the last match running: only the host can have done that.
      const host = hostOf(status);
      const opened = steady && before.phase === MatchPhase.RUNNING && status.phase === MatchPhase.LOBBY;
      this.opened = opened && host && !this.store.isHost ? S.people.opened(this.who(host)) : "";
      // The role may have passed meanwhile. One who comes back to another nation is the same host as before.
      if (before.players.some((p) => this.store.isMe(p))) this.announcePeople(hostNews(before, status));
      return;
    }
    if (status.paused) this.toasts.dismiss(this.peopleToasts.get("resumed"));
    this.announcePeople(peopleNews(before, status, this.store));
  }

  private announcePeople(all: PeopleNews[]) {
    for (const news of all) {
      const who = this.who(news.who);
      const text = news.kind === "host" && this.store.isMe(news.who) ? S.people.hostIsMe : this.lossOf(news) ?? peopleText(news, who);
      const about = news.kind === "speed" || news.kind === "resumed" || news.kind === "host" ? news.kind : `seat ${news.who.factionId}.${news.who.seat}`;
      this.toasts.dismiss(this.peopleToasts.get(about));
      this.peopleToasts.set(about, this.toasts.show(text));
    }
  }

  /** To those who lead a nation with one who was lost, while the match goes on without them: what stands now. Who can take it has a row that says so. */
  private lossOf(news: PeopleNews): string | null {
    const { charge, status, factionId } = this.store;
    if (news.kind !== "lost" || news.who.factionId !== factionId || !charge || !status || !carriesOn(status, factionId)) return null;
    if (charge.actingPersonnel === charge.me || isNothing(charge.allOf(news.who.seat))) return null;
    return leftBehind(this.store, news.who.seat, news.silent);
  }

  /** Who had which office in the nation when it was last looked at. */
  private offices: { match: string; officer: number; acting: number; names: Map<number, string> } | null = null;

  /** That somebody was named to deal things out or is not any more, and that the player stands in for the commander. */
  private tellOffices() {
    const { charge, status, matchKey, factionId } = this.store;
    const before = this.offices;
    if (!charge) {
      this.offices = null;
      return;
    }
    const { officer, actingCommander: acting, me } = charge;
    this.offices = { match: matchKey, officer, acting, names: new Map(charge.seats.map((p) => [p.seat, p.name])) };
    if (!before || before.match !== matchKey || status?.phase !== MatchPhase.RUNNING) return;
    const name = (seat: number) => charge.partner(seat)?.name ?? before.names.get(seat) ?? "?";
    if (officer !== before.officer && acting !== me) {
      this.announce(officer === me ? S.crew.named(name(acting)) : officer ? S.crew.nowNamed(name(officer))
        : before.officer === me ? S.crew.dismissed(name(acting)) : S.crew.nowNobody(name(before.officer)), "info", 10_000);
    }
    if (acting !== before.acting && acting === me && charge.commander !== me && carriesOn(status, factionId)) this.announce(S.crew.acts(name(charge.commander)), "info", 10_000);
  }

  /** Who of the others lets the player in again, as far as it is known. */
  private whoAnswers(): string | undefined {
    const { charge } = this.store;
    if (!charge) return undefined;
    return (charge.actingPersonnel === charge.me ? charge.others.find((p) => p.present) ?? charge.others[0] : charge.partner(charge.actingPersonnel))?.name;
  }

  private standstillText(why: Exclude<Standstill, { kind: "unattended" }>): string {
    switch (why.kind) {
      case "was lost": return S.people.wasLost;
      case "reading": return S.people.reading(why.who.map((p) => this.who(p)));
      case "read": return S.people.allRead;
      case "paused": return S.people.paused(this.who(why.who));
      case "others lost": return S.people.returnedAlone(this.who(why.who), why.missing.map((p) => this.who(p)));
      case "lost": return S.people[({ gone: "lost", replaced: "replaced", silent: "silent", back: "returned" } as const)[why.now]](this.who(why.who));
    }
  }

  /** The host opened a new match, or the player moved to another nation in the lobby: nothing the player had in hand belongs to it. */
  private startOver() {
    this.setBox(null);
    this.setBuildTool(null);
    this.clearSelection();
    this.confirm.close();
    this.queued.clear();
    this.watch.startOver();
    this.armyWatch.reset();
    this.guide.startOver();
    this.news = [];
    this.armyNews = [];
    this.seaNews = [];
    this.kills = [];
    this.killStory.startOver();
    this.brink = null;
    this.repeats.reset();
    this.stories.clear();
    this.log.clear();
    this.toasts.startOver();
  }

  /** Watches the match that is over again. The way back is the result, as it was left. */
  private watchAgain() {
    const { static: st, matchKey, status } = this.store;
    if (this.replay || !st || !this.geo || status?.phase !== MatchPhase.ENDED) return;
    this.detach();
    this.hold({ holding: false }); // Shift may go up unseen
    this.setHover(null);
    this.replay = new ReplayScreen(this.root, st, this.geo, matchKey, {
      who: () => ({ matchId: this.join.matchId, sessionToken: this.store.token }),
      closed: (byKey) => {
        this.replay = null;
        this.detach = this.attach();
        // Whoever came by Tab goes on from where they were.
        if (byKey) [...this.root.querySelectorAll<HTMLElement>(".watch")].find((b) => b.offsetParent)?.focus();
        this.requestDraw();
      },
    });
  }

  /** The map is without fog now. Nothing that the player had in hand is of use, and nothing on it is the player's own. */
  private beginWatching() {
    if (this.whole) return; // joined again
    this.setBox(null);
    this.setBuildTool(null);
    this.clearSelection();
    // Whoever comes back to such a match finds the bar.
    if (this.matchKey) this.announce(S.watch.news(this.store.isHost), "info", 15_000);
  }

  /** Whether the match goes on with opponents only. */
  private get watching(): boolean {
    return this.store.whole && this.store.status?.phase === MatchPhase.RUNNING;
  }

  /** Lists who stands in these provinces of the map without fog. */
  private look(cells: readonly number[]) {
    if (this.store.whole) this.cells ??= new CellsPanel(this.hint.parentElement!, this.hl, () => this.look([]));
    this.cells?.pick(cells, this.store);
    this.requestDraw();
  }

  private updateWatching() {
    const { static: st, isHost, whole } = this.store;
    this.root.classList.toggle("whole", whole);
    this.staffless.classList.toggle("idle", whole); // the staff has no part in this; the next match needs it again
    this.watchBar.hidden = !this.watching;
    this.watchEnd.hidden = !isHost;
    const text = isHost ? S.watch.left : `${S.watch.left} · ${S.watch.wait}`;
    if (this.watchText.textContent !== text) this.watchText.textContent = text;
    this.modeButtons.get("economy")!.hidden = whole;
    if (whole && st) this.nationsKey ??= nationsList(this.hint.parentElement!, st);
    if (this.nationsKey?.hidden === whole) this.nationsKey.hidden = !whole;
    this.clearNations();
  }

  /** The notices stand over the names of the nations, which take more rows on a narrow screen. */
  private clearNations() {
    if (this.nationsKey && this.store.whole) this.root.style.setProperty("--nations", `${this.nationsKey.offsetHeight}px`);
  }

  private askEnd() {
    this.confirm.ask({
      title: S.watch.ask,
      text: () => (this.watching && this.store.isHost ? S.watch.text : null),
      yes: S.watch.yes,
      no: S.watch.no,
      then: () => this.control({ case: "endMatch", value: {} }),
    });
  }

  /** The host gives the match up for a new one: a friend who came late finds no nation left in this one. */
  private askRenew() {
    this.confirm.ask({
      title: S.renewAsk,
      text: () => (this.store.isHost && this.store.status?.phase === MatchPhase.RUNNING ? [S.renewText, ...(this.store.status.players.length > 1 ? [S.renewOthers] : this.store.status.newcomer ? [S.renewWaiting] : [])].join(" ") : null),
      yes: S.renewYes,
      no: S.renewNo,
      then: () => this.control({ case: "rematch", value: {} }),
    });
  }

  // ---- Those who lead the nation together (docs/party-plan.md) ----

  private readonly party: PartyRows;
  /** That somebody is asked to let this player in, until they do. */
  private readonly awaited: HTMLElement;

  /** Gives what the player has, or what somebody else has if it is up to the player to deal it out. */
  private handOver({ corps, divisions, works }: Handed, seat: number) {
    this.control({ case: "handOver", value: { what: { corps: corps.map(({ id, founded }) => ({ armyId: id, founded: BigInt(founded) })), divisions, works }, seat } });
  }

  private answer(request: number, accept: boolean) {
    this.control({ case: "answerJoin", value: { request, accept } });
  }

  /** Who gave what to whom. The one who did it sees it on the cards. */
  private tellHandOver({ by, from, to, what, away }: HandOver) {
    const { charge, static: st, status } = this.store;
    if (!st || by === this.store.seat || status?.phase !== MatchPhase.RUNNING) return;
    const me = this.store.seat;
    const name = (seat: number) => charge?.partner(seat)?.name ?? "?";
    const corps = what.corps.flatMap(({ id, founded }) => this.store.corps().filter((a) => a.id === id && a.founded === founded));
    const text = S.charge.what(what.corps.length === 1 && corps.length ? [corps[0].name] : what.corps.map(() => ""), what.divisions.length, what.works);
    const other = to === by ? "" : name(to);
    const says = from === me ? (away ? S.charge.takenAway : S.charge.taken)(name(by), other, text)
      : to !== me ? S.charge.others(name(from), name(to), text)
      : from === by ? S.charge.given(name(by), text) : S.charge.dealt(name(by), name(from), text);
    const go = to !== me ? undefined : corps.length ? () => this.showArmies(corps) : what.works ? () => this.setMode("economy") : undefined;
    this.announce(says, from === me ? "error" : "info", 10_000, go);
  }

  /** The number of the last of what ended by a hand-over that was told. */
  private toldPartings = 0;

  private tellPartings() {
    for (const { number, what, divisions, army } of this.store.partings) {
      if (number <= this.toldPartings) continue;
      this.toldPartings = number;
      const corps = this.store.army(army);
      if (what === Parting_What.FLEET) this.announce(S.charge.partedFleet(divisions.length), "info", 10_000, () => this.pick(divisions));
      else if (what === Parting_What.ESCORT) this.announce(S.charge.partedEscort(divisions.length, divisions.filter((id) => this.store.division(id)?.unguarded).length), "error", 10_000, () => this.pick(divisions));
      else if (corps) this.announce(S.charge.partedCorps(corps.name), "error", 10_000, () => this.showArmies([corps]));
    }
  }

  private askRemove(seat: number) {
    const name = this.store.charge?.partner(seat)?.name ?? "?";
    this.confirm.ask({
      title: S.crew.removeAsk(name),
      text: () => {
        const { charge } = this.store;
        const partner = charge?.partner(seat);
        if (!charge || !partner || partner.present || partner.name !== name || charge.actingPersonnel !== charge.me) return null; // they are back
        const { corps, divisions, works } = charge.allOf(seat);
        return S.crew.removeText(name, S.charge.what(corps.map(({ id }) => this.store.army(id)?.name ?? ""), divisions.length, works));
      },
      yes: S.crew.remove,
      no: S.crew.keep,
      then: () => this.control({ case: "removePartner", value: { seat } }),
    });
  }

  private askSurrender() {
    const canStill = () => {
      const { status, factionId } = this.store;
      return status?.phase === MatchPhase.RUNNING && !status.defeats.some((d) => d.factionId === factionId);
    };
    this.confirm.ask({
      title: S.surrenderAsk,
      text: () => (canStill() ? [...(this.store.charge ? [S.charge.surrenderShared(this.store.charge.others.map((p) => p.name))] : []), S.surrenderText].join(" ") : null),
      yes: S.surrenderYes,
      no: S.surrenderNo,
      then: () => {
        this.surrender = this.session.command({ case: "surrender", value: {} });
        if (!this.surrender) this.toasts.show(S.conn.closed, "error");
        // It is taken when the match goes on. That is up to the player, unless it stands still for the guide.
        else if (this.guide.release(!!this.store.status?.paused) === false) this.pause(false);
        else if (this.store.status?.paused) this.toasts.show(S.surrenderLater, "info", 8000);
        this.updateChrome();
      },
    });
  }

  // ---- What happened on its own ----

  /** A notice of something that happened, which can be read again in the list of them. `short` is what stands over the map, where the list says more. */
  private announce(text: string, kind: ToastKind, ms: number, go?: () => void, short = text) {
    // What is told before the first view gets its time from that view.
    let line: HTMLElement | undefined;
    const note = () => void (line = this.log.add(text, kind, clock(this.store.tick), go));
    if (this.store.joined) note();
    else this.untimed.push(note);
    this.toasts.show(short, kind, ms, go, () => this.log.missed(line));
  }

  private tell(news: Happening[], armies: ArmyEvent[] = []) {
    this.news.push(...news);
    this.armyNews.push(...armies);
    if (this.store.whole) { // none of it is the player's
      this.news = [];
      this.armyNews = [];
      this.seaNews = [];
      this.brink = null;
    }
    if ((!this.news.length && !this.armyNews.length && !this.seaNews.length && !this.kills.length && !this.brink) || this.telling) return;
    this.telling = setTimeout(() => {
      this.telling = null;
      const { news, armyNews, seaNews, kills, brink } = this;
      this.kills = [];
      this.brink = null;
      this.news = [];
      this.seaNews = [];
      this.armyNews = [];
      // All of it goes with the match, or with the faction: the card says so.
      const { status, factionId } = this.store;
      if (status?.phase === MatchPhase.ENDED || status?.defeats.some((d) => d.factionId === factionId)) return;
      const great = greatLosses(news, (p) => provinceName(this.store, p));
      this.tellNews(great ? great.rest : news);
      for (const notice of seaNotices(seaNews, (p) => provinceName(this.store, p), whole)) {
        const { text, urgent, province, divisions } = notice;
        if (notice.repeats) {
          const { story, times, again } = this.repeats.tell(notice.repeats, divisions, this.store.tick);
          this.tellStory(`again ${story}`, { ...notice, again, text: times > 1 ? S.seaNews.times(text, times) : text }, true);
          continue;
        }
        if (notice.story !== undefined) {
          this.tellStory(`sea ${notice.story}`, notice);
          continue;
        }
        this.announce(text, urgent ? "error" : "info", 8000, () => this.showUnits(divisions, province));
      }
      for (const { text, urgent, armies } of armyNotices(armyNews)) {
        this.announce(text, urgent ? "error" : "info", 8000, () => this.showArmies(armies));
      }
      const killed = this.killStory.tell(kills, status?.defeats ?? [], this.store.tick, this.toasts.shows(this.stories.get(`kills ${this.killStory.story}`)?.toast), (p) => provinceName(this.store, p));
      if (killed) this.tellStory(`kills ${killed.story}`, { ...killed, urgent: false, divisions: [], again: true });
      // The last to come is on top.
      if (great) this.announce(great.text, "great", GREAT_MS, () => void this.showProvince(great.province));
      if (brink) {
        const text = S.notice.brink(kept(brink.share), percent(this.store.static!.surrenderBelow), brink.left, brink.step);
        this.announce(text, "great", GREAT_MS, () => this.showNations(true));
      }
    }, NOTICE_MS);
  }

  /** The units it was about, as far as they are still there, or else where it was. */
  private showUnits(divisions: readonly number[], province: number) {
    const ids = divisions.filter((id) => this.store.division(id)?.own);
    this.showProvince(ids.length ? this.store.division(ids[0])!.province : province);
    if (ids.length) this.pick(ids); // in hand, as the next thing is to send them somewhere
  }

  /**
   * One notice for something that goes on: what it says changes, and it comes up again when that is worth it.
   * What happens to `units` again and again is the newest in the list each time. It leads to `fleet`, if it is about one.
   */
  private tellStory(key: StoryKey, { text, short, urgent, province, divisions, again }: SeaNotice, units = false, fleet?: number) {
    const story = this.stories.get(key) ?? { province, ships: [] };
    this.stories.set(key, story);
    story.province = province;
    story.fleet = fleet;
    if (units) story.ships = divisions;
    const kind = urgent ? "error" : "info";
    const go = () => {
      if (story.fleet === undefined) return this.showUnits(story.ships, story.province);
      this.showProvince(story.province);
      this.pickFleet(FLEET + story.fleet);
    };
    const now = clock(this.store.tick);
    if (!story.line || !this.log.rewrite(story.line, text, again || units ? now : undefined)) story.line = this.log.add(text, kind, now, go);
    if (this.toasts.rewrite(story.toast, short ?? text) || !again) return;
    story.toast = this.toasts.show(short ?? text, kind, 8000, go, () => this.log.missed(story.line));
  }

  private tellNews(news: Happening[]) {
    if (!news.length) return;
    const { text, short, province } = bundle(news, (p) => provinceName(this.store, p));
    // The economy map for what was built, unless it leads to something else.
    const economy = news.some((n) => n.kind === "built" || n.kind === "empty" || n.kind === "stopped") && !news.some((n) => n.kind === "lost" || n.kind === "taken");
    this.announce(text, "info", 7000, () => {
      if (economy) this.setMode("economy");
      if (province !== undefined) this.showProvince(province);
    }, short);
  }

  /** Selects these organizations, as far as they are still there, and brings the first to the middle of the map. Several corps are picked together. */
  private showArmies(whom: ArmyNotice["armies"]) {
    const same = whom.filter(({ id, founded }) => this.store.army(id)?.founded === founded);
    const armies = same.map(({ id }) => this.ordersOf(id)).filter((a) => a !== null && !a.dissolved) as Army[];
    if (!armies.length) return;
    this.selectArmy(armies[0].id);
    const corps = armies.filter((a) => !a.field);
    if (corps.length > 1 && corps.length === armies.length) {
      for (const { id } of corps) this.picked.add(id);
      this.listed = corps.map((a) => a.id);
      this.updatePanel();
      this.updateArmies();
    }
    const divisions = sections(this.store, [armies[0].id]).flatMap((s) => s.divisions);
    const sites = divisions.map((d) => ({ at: d.province, ...this.geo!.sites[d.province] }));
    if (!sites.length) return;
    // The province of a division in the thick of it: between two fronts there is nobody.
    const mean = (of: (s: Point) => number) => sites.reduce((sum, s) => sum + of(s), 0) / sites.length;
    const [x, y] = [mean((s) => s.x), mean((s) => s.y)];
    const off = (s: Point) => Math.hypot(s.x - x, s.y - y);
    this.layout(); // the bar may have grown
    this.centre(sites.reduce((a, b) => (off(b) < off(a) ? b : a)).at);
  }

  // ---- Building ----

  private updateWorks() {
    this.works.update(this.store, this.hl.mode === "economy", this.buildTool, { erasing: this.erasing, erasable: this.erasable, size: this.size });
  }

  setBuildTool(tool: BuildTool | null) {
    if (tool === "raise") this.raiseInto = this.store.army(this.army)?.field === false ? this.army : 0;
    this.buildTool = tool;
    this.site = null;
    this.stroke = null;
    this.strokeLast = null;
    this.erase = false;
    this.railFrom = -1;
    if (tool) {
      this.clearSelection();
      this.hl.province = -1;
      this.updatePanel();
    }
    this.canvas.classList.toggle("drawing", tool !== null);
    this.repoint();
    this.updateWorks();
    this.showPreview();
  }

  /** What was spent on a division is lost with it: that is worth a question. A facility keeps it. */
  private cancelJob(job: Job) {
    const cancel = () => this.sendWorks([{ case: "cancelWorks", value: { workIds: ids(job) } }]);
    if (job.works[0].kind !== WorkKind.RAISE || job.done < 1) return cancel();
    const { building } = this.store;
    this.confirm.ask({
      title: S.work.cancelRaiseAsk,
      // Null once it is ready or lost, or the match is over.
      text: () => {
        if (this.store.status?.phase !== MatchPhase.RUNNING) return null;
        const [now] = building.jobs(this.store.works.filter((w) => ids(job).includes(w.id)));
        return now ? S.work.cancelRaiseText(jobName(this.store, now), whole(now.done)) : null;
      },
      yes: S.work.cancelRaiseYes,
      no: S.work.cancelRaiseNo,
      then: cancel,
    });
  }

  /** Nothing comes back for what is torn down: that is worth a question. */
  private askRaze(kind: BuildKind, province: number, other: number) {
    const { building } = this.store;
    const at = provinceName(this.store, province);
    const what = kind === WorkKind.FACTORY ? `${at} ${S.factory}` : kind === WorkKind.HUB ? `${at} ${S.supplyHub}`
      : `${at} ${S.railTo(provinceName(this.store, other))}`;
    const below = this.store.static?.surrenderBelow ?? 0;
    this.confirm.ask({
      title: S.work.razeAsk(what),
      // Null once it is lost or gone, or the match is over.
      text: () => {
        const raze = this.store.status?.phase === MatchPhase.RUNNING ? building.raze(kind, province, other) : null;
        if (!raze) return null;
        return [S.work.razeText(raze.level, raze.ticks), kind === WorkKind.HUB && S.work.razeHub,
          kind === WorkKind.FACTORY && below > 0 && S.work.razeFactory(percent(below))].filter(Boolean).join(" ");
      },
      yes: S.work.razeYes,
      no: S.work.razeNo,
      then: () => {
        const raze = building.raze(kind, province, other);
        if (raze) this.sendWorks([raze.cmd]);
      },
    });
  }

  /** The divisions are left in no corps, and have to be picked again one by one: that is worth a question. An empty corps is not. */
  private askDissolve() {
    // The corps asked about, by their numbers and when they were founded. A question goes when the page joins again, and only then
    // can one have been replaced; but what this sends cannot be taken back, so it looks at them once more.
    const told = this.ownCommanded().map((id) => ({ id, founded: this.store.army(id)?.founded }));
    const same = () => told.every(({ id, founded }) => this.store.army(id)?.founded === founded);
    const still = () => (same() ? told.map(({ id }) => this.ordersOf(id)).filter((a) => a !== null && !a.field && !a.dissolved) as Army[] : []);
    const troops = (corps: Army[]) => this.store.divisions.filter((d) => d.own && corps.some((a) => a.id === this.plans.corpsOf(d))).length;
    const dissolve = () => {
      for (const { id } of still()) this.sendToArmy({ case: "dissolveCorps", value: { armyId: id } });
    };
    const corps = still();
    if (!troops(corps)) return dissolve();
    this.confirm.ask({
      title: S.dissolveAsk(corps.map((a) => a.name)),
      // Null once they are gone, or the match is over.
      text: () => {
        const left = still();
        return left.length && this.store.status?.phase === MatchPhase.RUNNING ? S.dissolveText(troops(left)) : null;
      },
      yes: S.dissolve,
      no: S.dissolveNo,
      then: dissolve,
    });
  }

  /** Tells the staff to pile up products in a province before most others, or no longer. */
  private sendRally(province: number, on: boolean) {
    if (!this.session.order({ case: "rallyStock", value: { province, on } })) this.unsent();
  }

  /** Tells the staff to send no supplies over these seas, or to do so again. */
  private closeWaters(provinces: readonly number[], on: boolean): number {
    if (!provinces.length) return 0;
    const seq = this.session.order({ case: "forbidWaters", value: { provinces: [...provinces], on } });
    if (!seq) this.unsent();
    return seq;
  }

  /**
   * The seas right off a port, all at once. It is worth a question that supplies go to another port of the same land instead,
   * or are still kept from one, and that others lie behind these seas.
   */
  private closePort(port: number, on: boolean) {
    const { store } = this;
    const st = store.static!;
    const names = (ports: readonly number[]) => ports.map((p) => provinceName(store, p));
    const { forbidden } = store.supply;
    const go = (ports: number[]) => () => {
      const others = on ? closedWith(store, ports) : openedWith(store, ...ports);
      const off = new Set(ports.flatMap((p) => offPort(st, p)));
      const text = S.waters[on ? "portsClosed" : "portsOpened"](S.waters.names(names(ports)), names(others));
      const seq = this.closeWaters([...off].filter((p) => store.supply.forbidden.includes(p) !== on), on);
      if (seq && others.length) this.whenTaken([seq], () => this.toasts.show(text));
    };
    const land = on ? insteadOf(store, port) : closedBesides(store, port);
    // The others of its land get by land what goes to those.
    const beside = land.length ? portsBeside(store, port) : [];
    const behind = on ? behindPort(store, port).filter((p) => !beside.includes(p)) : [];
    const further = on && land.length ? behindPort(store, port, ...land).filter((p) => !behind.includes(p)) : [];
    if (!land.length && !behind.length) return go([port])();
    const instead = () => {
      const { shut, fighting } = heldUp(store, land);
      return S.waters.portInstead(names(land), names(shut), names(fighting));
    };
    const text = () => [
      land.length ? (on ? instead() : S.waters.portOpenText(names(land))) : "",
      behind.length ? S.waters.portText(names(behind)) : "",
      further.length ? S.waters.portTextAll(names(further)) : "",
    ].filter(Boolean).join(" ");
    this.confirm.ask({
      title: S.waters[on ? "portAsk" : "portOpenAsk"](provinceName(store, port)),
      // It asks no more once one of the ports is lost, or the closed seas are not as they were.
      text: () => ([port, ...land].every((p) => store.isPort(p)) && store.supply.forbidden.length === forbidden.length && store.status?.phase === MatchPhase.RUNNING ? text() : null),
      yes: land.length ? S.waters.portAll : S.waters.portYes,
      no: S.waters.portNo,
      then: go([port, ...land]),
      ...(land.length && { less: { label: S.waters.portOne, then: go([port]) } }),
    });
  }

  private sendWorks(cmds: WorksCommand[]) {
    for (const cmd of cmds) {
      const seq = this.session.command(cmd);
      if (!seq) {
        this.toasts.show(S.conn.closed, "error");
        return;
      }
      this.store.building.sent(seq, cmd);
    }
    this.updateWorks();
    this.updatePanel();
    this.updateArmies();
    this.showPreview();
  }

  /** Gives the staff the list of what the products left over go to. */
  private sendList(list: ProductionList) {
    const seq = this.session.order({ case: "setProduction", value: { list } });
    if (!seq) this.unsent();
    else this.store.building.listSent(seq, list);
    this.updateWorks();
  }

  /** Brings a province to the middle of the map and opens its panel. */
  private showProvince(province: number) {
    if (!this.centre(province)) return;
    if (this.store.whole) return this.look([province]);
    this.setBuildTool(null);
    this.clearSelection();
    this.raiseInto = 0;
    this.hl.province = province;
    this.updatePanel();
    this.requestDraw();
  }

  /** Goes to where enemies are at sea. What is picked stays picked, as it may be what goes after them. */
  private showEnemies(province: number) {
    if (this.selected.size) this.centre(province);
    else this.showProvince(province);
  }

  /** Sends warships after enemies that are in this sea. */
  private chase(ships: number[], prey: number[], sea: number) {
    const seq = this.session.order({ case: "chaseShips", value: { divisionIds: ships, prey, province: sea } });
    if (seq) this.pending.set(seq, ships.map((division) => ({ division, dest: sea, append: false })));
    else this.unsent();
    if (seq) this.tellLeft(seq, ships);
    this.syncPending();
    this.requestDraw();
  }

  /** The same from the list of the enemies at sea, with the warships that are picked. As with a right click on the map, not with divisions among them. */
  private chaseListed(ids: readonly number[]) {
    const { store } = this;
    const ships = [...this.selected].filter((id) => store.isShip(store.division(id)!));
    if (!ships.length) return this.toasts.show(S.enemies.chaseWho);
    if (!this.inHand()) return;
    if (this.troops().length) return this.toasts.show(S.enemies.chaseAlone);
    const { prey, sea } = huntable(store, ids);
    if (!prey.length) return this.toasts.show(S.enemies.chaseGone);
    this.chase(ships, prey, sea);
  }

  /** Brings a province to the middle of the map, at least `room` pixels wide. */
  private centre(province: number, room = 0): boolean {
    const site = this.geo?.sites[province];
    if (!site) return false;
    const s = this.cam.toScreen(site);
    this.cam.pan(this.renderer.width / 2 - s.x, this.renderer.height / 2 - s.y);
    const zoom = room / (this.geo!.spacing[province] * this.cam.scale);
    if (zoom > 1) this.cam.zoomAt({ x: this.renderer.width / 2, y: this.renderer.height / 2 }, zoom);
    this.requestDraw();
    return true;
  }

  /** Brings a division to the middle of the map. */
  private find(id: number) {
    const d = this.store.division(id);
    if (!d || !this.centre(d.province, ROOM) || d.progress <= 0) return;
    // On the march its counter is drawn part of the way to the border, which close up can be out of
    // sight: go where the drawing puts it. One folded into the "+N" has none, and that box is near the middle.
    this.draw();
    const at = this.renderer.boxOf(id);
    if (!at) return;
    this.cam.pan(this.renderer.width / 2 - at.x - at.w / 2, this.renderer.height / 2 - at.y - at.h / 2);
    this.requestDraw();
  }

  private siteStart(p: Point, shift: boolean) {
    if (!this.geo) return;
    const last = this.cam.toWorld(p);
    const at = this.geo.find(last);
    this.hl.hover = at;
    this.site = { cells: [at], last, shift, from: p };
    this.showPreview();
  }

  private siteMove(p: Point) {
    const { site } = this;
    if (!site || !this.geo) return;
    if (site.from && Math.hypot(p.x - site.from.x, p.y - site.from.y) < SLIP) return;
    site.from = null;
    const to = this.cam.toWorld(p);
    for (const cell of this.geo.crossed(site.last, to)) if (site.cells.at(-1) !== cell) site.cells.push(cell);
    site.last = to;
    this.hl.hover = this.geo.find(to);
    this.showPreview();
  }

  private siteEnd(p: Point) {
    if (!this.site) return;
    this.siteMove(p);
    const { cells: site, shift } = this.site;
    this.site = null;
    const { building } = this.store;
    if (this.buildTool === "raise") {
      const at = site.at(-1)!;
      if (!building.raisingHubs().includes(at)) return this.warn(this.raiseFault(at));
      this.setBuildTool(null);
      this.hl.province = at;
      this.updatePanel();
      return;
    }
    if (this.buildTool !== "rail") {
      const { cmds, left } = building.extend(this.buildKind(), site);
      if (cmds.length) this.sendWorks(cmds);
      if (left) this.warn(S.work.noRoom(left));
      else if (!cmds.length) this.warn(this.siteFault(site[0]));
      return;
    }
    // A click sets one end and then the other; a drag draws the route itself.
    const clicked = site.length === 1;
    if (clicked && this.railFrom < 0) {
      if (!building.route(site)) return this.warn(S.work.notHere);
      this.railFrom = site[0];
      return this.showPreview();
    }
    const route = building.route(clicked ? [this.railFrom, ...site] : site);
    if (route && route.length < 2) return this.showPreview(); // the start once more
    const laid = route && building.railway(route);
    if (!laid) return this.warn(!route ? S.work.noRoute : S.work.noHigher);
    if (laid.left) this.warn(S.work.noRoom(laid.left));
    if (!laid.cmds.length) return;
    this.railFrom = shift && !laid.left ? route.at(-1)! : -1;
    this.sendWorks(laid.cmds);
  }

  private buildKind(): WorkKind.FACTORY | WorkKind.HUB {
    return this.buildTool === "factory" ? WorkKind.FACTORY : WorkKind.HUB;
  }

  /** Why no division can be raised here: no hub, or one that stands still in a battle. */
  private raiseFault(province: number): string {
    const p = this.store.provinces[province];
    return p?.own && p.hub > 0 ? S.reject[RejectReason.NO_HUB] : S.work.raiseElsewhere;
  }

  private siteFault(province: number): string {
    return this.store.building.route([province]) ? S.work.noHigher : S.work.notHere;
  }

  /** What the seas closed to supplies would be, and the ports that no ship would get to then. */
  private watersPreview(): { text: string; invalid: boolean; costly?: boolean } {
    const { hover } = this.hl;
    if (!this.stroke && !this.store.static!.isSea(hover)) return { text: hover < 0 ? S.work.toolHint.waters : S.waters.onlySea, invalid: false };
    const { painted } = this.stroke ?? this.begin(hover);
    this.hl.closed = painted;
    const cut = severedBy(this.store, painted).map((p) => provinceName(this.store, p));
    const fresh = new Set([...painted].filter((p) => !this.store.supply.forbidden.includes(p)));
    const around = boundThrough(this.store, fresh).map((p) => provinceName(this.store, p)).filter((name) => !cut.includes(name));
    return { text: [S.waters.painted(painted.size), cut.length > 0 && S.waters.cut(cut), around.length > 0 && S.waters.around(around)].filter(Boolean).join(" · "), invalid: false, costly: cut.length > 0 };
  }

  /** What the building tool would do where the pointer is. */
  private buildPreview(): { text: string; invalid: boolean; costly?: boolean } {
    const { building } = this.store;
    const tool = this.buildTool!;
    const at = this.hl.hover;
    if (tool === "waters") return this.watersPreview();
    const site = this.site?.cells ?? (at >= 0 ? [at] : []);
    const name = (p: number) => provinceName(this.store, p);
    this.hl.site = null;
    if (tool === "raise") {
      const last = site.at(-1) ?? -1;
      const hub = this.hl.offered.includes(last);
      if (last >= 0) this.hl.site = { cells: [last], route: [], invalid: !hub };
      return { text: hub ? S.work.raiseAt(name(last)) : last >= 0 ? this.raiseFault(last) : S.work.toolHint.raise, invalid: last >= 0 && !hub };
    }
    // A long stroke can cost more than the player meant to give.
    const beyond = (left: number) => (left ? ` · ${S.work.noRoom(left)}` : "");
    const costly = (cost: number) => site.length > 1 && cost > this.store.stockpile().stock / 2;
    if (!site.length || site[0] < 0) {
      return { text: this.railFrom >= 0 ? S.work.railFrom(name(this.railFrom)) : S.work.toolHint[tool], invalid: false };
    }
    if (tool !== "rail") {
      const more = building.extend(this.buildKind(), site);
      const { cmds, cost, sites, left } = more;
      const what = tool === "factory" ? S.factory : S.supplyHub;
      this.hl.site = { cells: site, route: [], invalid: !cmds.length };
      if (!cmds.length) return { text: left ? S.work.noRoom(left) : this.siteFault(site[0]), invalid: true };
      const worth = tool === "factory" ? ` · ${this.worth(more)}` : "";
      if (sites > 1) return { text: S.work.buildMany(what, sites, whole(cost)) + worth + beyond(left), invalid: false, costly: left > 0 || costly(cost) };
      const [p] = cmds[0].case === "build" ? cmds[0].value.provinces : site;
      return { text: S.work.build(what, name(p), building.goal(this.buildKind(), p) + 1, whole(cost)) + worth, invalid: false };
    }
    const drawn = site.length > 1;
    if (!drawn && this.railFrom < 0) {
      const ours = building.route(site) !== null;
      this.hl.site = { cells: site, route: [], invalid: !ours };
      return { text: ours ? S.work.toolHint.rail : S.work.notHere, invalid: !ours };
    }
    const route = building.route(drawn ? site : [this.railFrom, ...site]);
    const laid = route && building.railway(route);
    this.hl.site = { cells: route ? [] : site, route: route ?? [], invalid: !laid };
    if (laid && !laid.cmds.length) return { text: S.work.noRoom(laid.left), invalid: true };
    if (laid) return { text: S.work.railway(laid.edges, laid.level, whole(laid.cost)) + beyond(laid.left), invalid: false, costly: laid.left > 0 || costly(laid.cost) };
    if (route && route.length < 2) return { text: S.work.railFrom(name(route[0])), invalid: false };
    return { text: route ? S.work.noHigher : S.work.noRoute, invalid: true };
  }

  /** What these factories add to the score, if there is the time to build them. */
  private worth({ cost, gain, ticks }: { cost: number; gain: number; ticks: number }): string {
    const rounded = gain.toLocaleString("ko-KR", { maximumFractionDigits: 1 });
    const counts = !this.store.timeLimit ? "" : `, ${this.store.building.inTime(ticks, cost) ? S.work.counts : S.work.late}`;
    return S.work.yields(rounded) + counts;
  }

  // ---- Army orders ----

  /** Starts or stops the operations of every picked corps, or of the selected organization. */
  private run(start: boolean) {
    if (!this.commanded().length) return this.toasts.show(S.needArmy);
    const armies = this.ownCommanded();
    if (!armies.length) return;
    let sent = 0;
    for (const armyId of armies) {
      const army = this.ordersOf(armyId);
      if (!army || !(start ? startable : stoppable)(army)) continue;
      this.sendToArmy({ case: start ? "startOperations" : "stopOperations", value: { armyId } });
      sent++;
    }
    if (!sent) this.toasts.show(start ? S.nothingToRun : S.nothingToStop);
  }

  /** Orders what had to wait for the server to found a corps, or for the staff to make a field army. */
  private followUp() {
    for (const { armyId, divisionIds } of this.plans.founded()) {
      this.sendToArmy({ case: "assignDivisions", value: { divisionIds, armyId, newCorps: false } });
    }
    for (const value of this.plans.grouped()) this.sendToArmy({ case: "attachCorps", value });
    this.tellStranded();
  }

  /** Says which divisions stay where they are, though the player had them join a new corps. */
  private tellStranded() {
    const n = this.plans.takeStranded();
    if (n) this.announce(S.strandedDivisions(n), "error", 10_000);
  }

  private alertChanges() {
    const queued = new Set<number>();
    const dropped: string[] = [];
    for (const d of this.store.divisions) {
      if (!this.store.isMine(d)) continue;
      if (d.waypoints.length) queued.add(d.id);
      else if (d.retreating && this.queued.has(d.id)) dropped.push(d.name);
    }
    this.queued = queued;
    if (dropped.length) this.announce(S.queueDropped(dropped), "error", 8000);
    this.tell([], this.armyWatch.observe(this.store.mine, (a) => isAtSea(this.store, a, this.store.armies)));
  }

  /** `cards`: writes them too. Without, only what the map shows of the corps follows, unless there is a new corps or one is gone. */
  private updateArmies(cards = true) {
    const shown = !this.armyBar.root.hidden;
    const plans = this.store.armies.map((a) => this.plans.orders(a)).filter((a) => !a.dissolved);
    // A new corps can have the number of one that was dissolved, where this did not see the gap: what was chosen of the old one is
    // not chosen of the new one.
    const founded = new Map(plans.map((a) => [a.id, a.founded]));
    const gone = (id: number) => id > 0 && (!founded.has(id) || (this.founded.has(id) && this.founded.get(id) !== founded.get(id)));
    if (gone(this.army)) this.army = 0;
    const army = plans.find((a) => a.id === this.army);
    if (army) this.paintOn(army);
    for (const id of this.picked) if (gone(id)) this.picked.delete(id);
    // A new corps can have the ID of one that was dissolved: its divisions are not what was listed.
    if (gone(this.raiseInto)) this.raiseInto = 0;
    if (this.listed.some(gone)) {
      this.listed = this.listed.filter((id) => !gone(id));
      this.updatePanel();
    }
    if (this.sector && !plans.some((c) => c.id === this.sector && c.parent === this.army)) this.sector = 0;
    this.founded = founded;
    // A predecessor can finish during a brush stroke. Keep editing the same
    // mission wherever it moved, and drop the stroke if that mission vanished.
    const edited = army?.queue[this.editingIndex(army)];
    const over = !army || (this.editing !== undefined && (!edited || edited.kind === MissionKind.BREACHED)) ||
      (this.tool === "sector" && army.queue[0]?.kind !== MissionKind.FRONT);
    // Seas are painted without an army.
    if (over && this.buildTool !== "waters") this.resetTool();
    this.hl.army = this.army;
    this.hl.armies = plans;
    this.hl.picked = this.picked;
    const followed = this.followed(plans);
    this.waitFor(followed);
    const asks = followed?.step.kind ?? "";
    if (this.root.dataset.guide !== asks) this.root.dataset.guide = asks;
    this.guideCard.update(this.store, followed, this.guide.stands(!!this.store.status?.paused));
    const mixed = this.isMixed();
    if (cards || !this.armyBar.shows(plans)) {
      this.marked = this.marks();
      this.armyBar.update(this.store, {
        selected: this.army, tool: this.tool, editing: this.editingIndex(army), erase: this.erasing,
        size: this.size, sector: this.sector, plans, picked: this.picked,
        loose: this.listed[0] === 0,
        fleets: mixed ? this.wholeFleets(this.selected).fleets.map((n) => FLEET + n) : this.listed.filter(isFleet),
        marked: new Set(mixed ? this.wholeCorps() : []),
        asked: followed?.step.kind === "pick" ? followed.step.corps : [],
      });
    }
    this.legend.replaceChildren();
    if (army) {
      const front = army.queue[0]?.kind === MissionKind.FRONT;
      if (front && army.field && army.sectors.length) {
        for (const corps of plans.filter((a) => a.parent === army.id)) {
          const n = army.sectors.filter((s) => s.corps === corps.id).length;
          if (!n) continue;
          const label = el("span", "sector-key", this.legend, corps.name + " · " + S.cells(n));
          label.style.setProperty("--army", armyColor(this.store, corps.id));
        }
      } else if (army.queue.length) el("span", "current", this.legend, S.currentTarget);
      if (army.queue.length > 1) el("span", "next", this.legend, S.nextTarget);
      if (front && army.queue[0].coast.length) el("span", "rest-coast", this.legend, S.restCoast);
      if (front) el("span", "unmanned", this.legend, S.unmanned);
      if (front && army.pins.length) el("span", "pinned", this.legend, S.pinned);
      if (this.tool) el("span", "preview", this.legend, S.previewTarget);
    }
    const economy = !army && !this.building && this.hl.mode === "economy";
    this.legend.classList.toggle("economy-legend", economy);
    if (economy) {
      for (const [cls, text] of Object.entries(S.economyLegend)) el("span", `economy-${cls}`, this.legend, text);
    }
    this.showLegend();
    this.canvas.classList.toggle("drawing", this.tool !== null || this.buildTool !== null);
    this.showPreview();
    if (shown !== !this.armyBar.root.hidden) {
      this.fitted = null;
      this.layout();
    }
  }

  /** What a player who is led through the match does next. The bar lights up what to press (style.css). */
  private followed(armies: Army[]): Followed | null {
    const { status, factionId, divisions, static: st } = this.store.mine;
    if (!st || !teaches(st)) return null;
    // Nobody to give orders, or nobody to take them.
    if (status?.phase !== MatchPhase.RUNNING || status.defeats.some((d) => d.factionId === factionId) || this.session.staffDown) return null;
    const manned = new Set(divisions.filter((d) => d.own).map((d) => this.plans.corpsOf(d)));
    return this.guide.next({ armies: this.store.charge ? armies.filter((a) => !this.store.holderOf(a)) : armies, manned, army: this.picked.size > 1 ? 0 : this.army, tool: this.tool });
  }

  /** Someone who plays against the computer and reads what to do is waited for (guide.ts). */
  private waitFor(followed: Followed | null) {
    const { status } = this.store;
    this.tellReading(followed);
    // Without a staff nobody is ready: the match is not to go on while the player cannot order anything.
    if (status?.phase !== MatchPhase.RUNNING || this.session.staffDown) return;
    const paused = this.guide.hold(followed, { computer: status.opponents.length > 0, paused: status.paused });
    this.pause(paused);
  }

  /** What the server was last told of it on this connection. */
  private toldReading = false;

  /** Has the others know that this one reads the guide: a match of several people begins paused then (docs/protocol.md §6). */
  private tellReading(followed: Followed | null) {
    const { status, static: st, joined, whole, charge } = this.store;
    if (!joined || whole || !st) return;
    // There is nothing to read for one who leads nothing. Said from the start, or it would look as if they were through with it.
    const idle = charge !== null && isNothing(charge.allOf(charge.me));
    const reading = status?.phase === MatchPhase.LOBBY ? this.guide.on && teaches(st) && !idle : followed !== null && followed.step.kind !== "done";
    if (reading !== this.toldReading && this.session.send({ case: "setReading", value: { reading } })) this.toldReading = reading;
  }

  /** What the guide wants of the match, if anything. */
  private pause(paused: boolean | null) {
    if (paused !== null) this.control({ case: "setPause", value: { paused } });
  }

  /** Leads this player through the match, or no longer. */
  private followAlong(on: boolean) {
    this.guide.follow(on);
    this.updateChrome();
    this.updateArmies();
  }

  selectArmy(army: number, listed: readonly number[] = army ? [army] : []) {
    if (army && this.buildTool) this.setBuildTool(null);
    this.listed = listed;
    this.selected.clear();
    this.hl.province = -1;
    this.army = army;
    this.picked.clear();
    this.sector = 0;
    this.armyBar.reveal();
    this.updatePanel();
    this.setTool(null);
  }

  /** Ctrl+click on a corps card adds the corps to the picked ones, or takes it out. */
  private pickCorps(id: number) {
    // With warships picked its divisions come on top of them, or are taken out: they are ordered together.
    if (!this.army && [...this.selected].some((d) => this.store.isShip(this.store.division(d)!))) {
      const all = new Set(this.selected);
      const corps = sections(this.store, [id]).flatMap((s) => s.divisions.map((d) => d.id));
      const out = corps.length > 0 && corps.every((d) => all.has(d));
      for (const d of corps) if (out) all.delete(d); else all.add(d);
      return this.pickAll(all);
    }
    const picked = new Set(this.picked);
    if (!picked.size && this.ordersOf(this.army)?.field === false) picked.add(this.army);
    if (!picked.delete(id)) picked.add(id);
    const last = [...picked].at(-1) ?? 0;
    this.selectArmy(picked.has(id) ? id : last);
    if (picked.size > 1) {
      for (const p of picked) this.picked.add(p);
      this.listed = [...picked];
      this.updatePanel();
    }
    this.updateArmies();
  }

  /** The card of a fleet picks all of its warships. With Ctrl they come on top of the fleets picked already, or are taken out. */
  private pickFleet(fleet: number, add = false) {
    if (this.buildTool) this.setBuildTool(null);
    const all = new Set(add ? this.pickedDivisions() : []);
    const ships = this.store.divisions.filter((d) => d.own && this.store.isShip(d) && listedIn(this.store, d) === fleet);
    const out = ships.length > 0 && ships.every((d) => all.has(d.id));
    for (const { id } of ships) if (out) all.delete(id); else all.add(id);
    this.pickAll(all);
  }

  /** The divisions and warships that are picked, those of the picked corps among them. */
  private pickedDivisions(): number[] {
    return this.army ? sections(this.store, this.commanded()).flatMap((s) => s.divisions.map((d) => d.id)) : [...this.selected];
  }

  /** Whether divisions are picked along with warships, to cross the sea with them. */
  private isMixed(): boolean {
    const ashore = this.troops().length;
    return !this.army && ashore > 0 && ashore < this.selected.size;
  }

  /** The corps all of whose divisions are picked. */
  private wholeCorps(): number[] {
    const corps = [...new Set(this.troops().map((id) => this.store.division(id)!.army))].filter((id) => id > 0);
    return corps.filter((id) => this.store.divisions.every((d) => !d.own || d.army !== id || this.selected.has(d.id)));
  }

  /** What the cards show as picked when it is divisions and warships together. */
  private marks(): string {
    return this.isMixed() ? [...this.wholeCorps(), "", ...this.wholeFleets(this.selected).fleets].join() : "";
  }

  /** The list has the fleets of what is picked. With divisions among it there is no list, as when it is picked on the map. */
  private pickAll(all: ReadonlySet<number>) {
    const groups = new Set([...all].map((id) => groupOf(this.store, this.store.division(id)!)));
    this.selectArmy(0, [...groups].every(isFleet) ? [...groups] : []);
    for (const id of all) this.selected.add(id);
    this.updatePanel();
    this.showPreview();
  }

  /** A warship that comes to a fleet all of which is picked is picked with it: what is ordered next is for the fleet. */
  private followFleets() {
    for (const { number, ships } of this.store.fleets) {
      const before = this.crews.get(number)?.filter((id) => this.store.division(id));
      if (before?.length && before.every((id) => this.selected.has(id))) for (const id of ships) this.selected.add(id);
    }
    this.crews = new Map(this.store.fleets.map((f) => [f.number, f.ships]));
  }

  /**
   * The same for a division that comes to a corps whose card is picked along with warships. Otherwise one that is raised in
   * the meantime stays behind when they are sent across. A corps that the player has taken some out of is not picked.
   * One that leaves such a corps for another is not picked any more, or it would be sent along with those it was with.
   */
  private followCorps() {
    const own = this.store.divisions.filter((d) => d.own && d.army > 0 && !this.store.isShip(d));
    const mixed = this.isMixed();
    const ranks = new Map<number, number[]>();
    for (const d of own) {
      const rank = ranks.get(d.army);
      if (rank) rank.push(d.id);
      else ranks.set(d.army, [d.id]);
    }
    for (const [corps, all] of mixed ? this.ranks : []) {
      const stay = ranks.get(corps) ?? [];
      if (!stay.some((id) => all.includes(id)) || !all.every((id) => this.selected.has(id) || !this.store.division(id))) continue;
      for (const id of all) if (!stay.includes(id)) this.selected.delete(id);
    }
    for (const [corps, ids] of ranks) {
      const before = this.ranks.get(corps)?.filter((id) => ids.includes(id));
      if (mixed && before?.length && before.every((id) => this.selected.has(id))) for (const id of ids) this.selected.add(id);
    }
    this.ranks = ranks;
  }

  private tellWatches() {
    const { status, factionId, whole } = this.store;
    const news = this.fleetWatch.observe(this.store);
    if (whole || status?.phase === MatchPhase.ENDED || status?.defeats.some((d) => d.factionId === factionId)) return;
    for (const { text, kind, fleet, sea } of news) {
      // Of which sea an enemy is too strong for it is news each time that it is another.
      const { story, times, again } = this.repeats.tell(kind === "out" ? `out ${sea}` : kind, [fleet], this.store.tick);
      const notice = { text: times > 1 ? S.seaNews.times(text, times) : text, urgent: true, province: sea, divisions: [], again };
      this.tellStory(`again ${story}`, notice, true, fleet);
    }
  }

  /** Makes a field army of the picked corps, or of the selected one. */
  private group() {
    const corps = this.ownCommanded();
    if (!corps.length) return;
    const [first, ...rest] = corps;
    if (corps.some((id) => this.plans.creating(id))) return;
    if (this.sendToArmy({ case: "createField", value: { armyId: first } }) && rest.length) {
      this.plans.groupLater(first, rest);
      this.updateArmies();
    }
  }

  /**
   * Puts the selected divisions in a corps: its ID, 0 for none, "new" to found one. Or the selected warships in a fleet: what
   * stands for it (../fleets.ts). `news` is told once the corps has them.
   */
  private assign(corps: number | "new", news = "") {
    if (!this.inHand()) return;
    if (corps !== "new" && isFleet(corps)) return this.assignFleet(fleetNumber(corps));
    const divisionIds = this.troops().sort((a, b) => a - b);
    if (!divisionIds.length) return this.selected.size ? this.toasts.show(S.noCorpsForShips) : undefined;
    const newCorps = corps === "new";
    const sent = this.sendToArmy({ case: "assignDivisions", value: { divisionIds, armyId: newCorps ? 0 : corps, newCorps } });
    if (!sent) return;
    if (news) this.whenTaken([sent], () => this.toasts.show(news));
    this.assigned();
  }

  /** Puts the selected warships in the fleet of that number, which is founded if there is none, or in no fleet. */
  private assignFleet(fleet: number) {
    const divisionIds = [...this.selected].filter((id) => this.store.isShip(this.store.division(id)!)).sort((a, b) => a - b);
    if (!divisionIds.length) return;
    const seq = this.session.order({ case: "assignShips", value: { divisionIds, fleet } });
    if (!seq) return this.unsent();
    this.regroups.add(seq);
    this.assigned();
  }

  /** Of these, the fleets to order as a whole. None while the plan shows them as they were. */
  private wholeFleets(ids: Iterable<number>): { fleets: number[]; others: number[] } {
    return this.regroups.size || this.regrouped ? { fleets: [], others: [...ids] } : wholeFleets(this.store, ids);
  }

  /** The selected divisions without the warships. */
  private troops(): number[] {
    return [...this.selected].filter((id) => !this.store.isShip(this.store.division(id)!));
  }

  /** What is moved out of a list is no longer picked: the next divisions go somewhere else. */
  private assigned() {
    this.panel.moved();
    if (this.panel.listing) this.selected.clear();
    this.updatePanel();
    this.showPreview();
  }

  /** Ctrl and a digit: the corps of that number, or a new one if there is none. If only warships are selected, the fleet. */
  private assignByNumber(n: number) {
    if (!this.selected.size) return this.toasts.show(S.selectDivisionsFirst);
    if (!this.inHand()) return;
    if (!this.troops().length) return this.assignFleet(n);
    const corps = this.plans.lineup().find((c) => c.place === n);
    if (corps && corps.id > 0) this.assign(corps.id);
    else if (!corps) {
      const next = this.plans.next();
      this.assign("new", next ? S.founds(next) : "");
    }
    else if (!this.session.ready) this.unsent();
    else {
      this.plans.joinLater(corps.place, this.troops());
      this.assigned();
      this.updateArmies();
    }
  }

  private resetTool() {
    const held = this.tool !== null;
    this.editing = undefined;
    this.painting = false;
    this.erase = false;
    this.tool = null;
    this.stroke = null;
    this.strokeLast = null;
    if (held) this.repoint();
  }

  setTool(tool: Tool | null) {
    if (tool && !this.army) {
      this.toasts.show(S.needArmy);
      return;
    }
    if (tool && !this.ownArmy(this.army)) return;
    // Each corps would line up along the whole of the same front.
    if (tool && this.picked.size > 1) {
      this.toasts.show(S.groupFirst);
      return;
    }
    if (tool && this.buildTool) this.setBuildTool(null);
    if (!tool || tool === "sector" || this.painting) this.resetTool();
    this.tool = tool;
    this.erase = false;
    this.stroke = null;
    this.strokeLast = null;
    if (tool) {
      this.setBox(null);
      this.hl.province = -1;
      this.updatePanel();
    }
    this.repoint();
    this.updateArmies();
  }

  /**
   * Nothing can follow an occupation, so more painting is for the one that stands last, as if it
   * were picked from the list. Another tool lets go of it again (`painting`).
   */
  private paintOn(army: Army) {
    if (this.tool !== "occupy" || this.editing !== undefined || this.stroke) return;
    if (army.queue.at(-1)?.kind !== MissionKind.OCCUPY) return;
    this.editing = army.orderIds.at(-1);
    this.painting = true;
  }

  /** Whether the next stroke, or what is left of this one, takes provinces out. */
  private get erasing(): boolean {
    return this.brushing && (this.erase || this.holding);
  }

  /** Whether what is in hand paints: land for an occupation, or seas that supplies are not to go over. */
  private get brushing(): boolean {
    return this.tool === "occupy" || this.buildTool === "waters";
  }

  /** Whether what is in hand builds, or raises divisions. */
  private get building(): boolean {
    return this.buildTool !== null && this.buildTool !== "waters";
  }

  /** The size of the brush, from 1. Each kind keeps its own. */
  private get size(): number {
    return this.buildTool === "waters" ? this.waterSize : this.landSize;
  }

  private set size(size: number) {
    if (this.buildTool === "waters") this.waterSize = size;
    else this.landSize = size;
  }

  private get sizes(): readonly string[] {
    return this.buildTool === "waters" ? S.waters.sizes : S.sizes;
  }

  /** How many provinces the brush goes out from the pointer, itself included. */
  private get layers(): number {
    return this.buildTool === "waters" ? WATER_LAYERS[this.size - 1] : this.size;
  }

  /** There is an occupation to take provinces out of, or a stroke that has some. */
  private get erasable(): boolean {
    if (this.buildTool === "waters") return this.stroke !== null || this.store.supply.forbidden.length > 0;
    return this.stroke !== null || this.editedMission()?.kind === MissionKind.OCCUPY;
  }

  /** Takes another painting tool in hand, in the middle of a stroke too. */
  private hold({ erase = this.erase, size = this.size, holding = this.holding }) {
    if (erase === this.erase && size === this.size && holding === this.holding) return;
    const before = this.erasing;
    const resized = size !== this.size;
    this.erase = erase;
    this.size = size;
    this.holding = holding;
    // Shift comes with every move of the pointer, and is used without the brush too.
    if (!this.tool && !this.brushing) return this.showPreview(); // with Shift an order goes on from the last one
    if (!this.brushing || (before === this.erasing && !resized)) return;
    this.stroke?.take(this.erasing, this.layers);
    this.updateArmies();
    if (this.buildTool === "waters") this.updateWorks();
  }

  private editingIndex(army?: Army): number {
    return army && this.editing !== undefined ? army.orderIds.indexOf(this.editing) : -1;
  }

  private editOrder(orderId?: bigint) {
    const army = this.ordersOf(this.army);
    if (!army || !this.ownArmy(army.id)) return;
    this.resetTool();
    if (orderId === undefined) {
      const tail = army.queue.at(-1);
      if (tail?.kind === MissionKind.OCCUPY) this.toasts.show(S.appendToOccupation);
      else if (tail && persistent(tail)) this.warn(S.persistent(S.mission[tail.kind]));
      this.updateArmies();
      return;
    }
    const target = army.queue[army.orderIds.indexOf(orderId)];
    if (!target || target.kind === MissionKind.BREACHED) {
      this.warn(S.reject[RejectReason.STALE_ORDER]);
      this.updateArmies();
      return;
    }
    this.editing = orderId;
    this.setTool(target.kind === MissionKind.FRONT ? "front" : target.kind === MissionKind.OCCUPY ? "occupy" : "destroy");
  }

  ordersOf(id: number): Army | null {
    const a = this.store.army(id);
    return a ? this.plans.orders(a) : null;
  }

  /** Says why an order of the player was not sent. */
  private unsent() {
    this.toasts.show(this.session.staffDown ? S.staffDownOrder : S.conn.closed, "error");
  }

  /** Sends what the player does to the match itself: pause, speed, start. Says so if it cannot go. */
  private control(msg: ClientMsg): boolean {
    const sent = this.session.send(msg);
    if (!sent) this.toasts.show(S.conn.closed, "error");
    return sent;
  }

  /** Tells of orders once all of them are answered, by the numbers of those that were taken: never of what was refused in the end. */
  private whenTaken(seqs: readonly number[], tell: (taken: number[]) => void) {
    const taken: number[] = [];
    let left = seqs.length;
    for (const seq of seqs) {
      const hear = (accepted: boolean) => {
        if (accepted) taken.push(seq);
        if (!--left && taken.length) tell(taken);
      };
      this.whenAnswered.set(seq, [...this.whenAnswered.get(seq) ?? [], hear]);
    }
  }

  /** Warships that retreat stay behind when the others go. When none can go, the refusal says it. */
  private tellLeft(seq: number, ships: readonly number[]) {
    const left = this.leaving(ships);
    if (!left.length || left.length === ships.length) return;
    const text = S.shipsLeft(left.map((d) => d.name).join(", "));
    this.whenTaken([seq], () => this.toasts.show(text));
  }

  private sendToArmy(cmd: ArmyCommand): number {
    if (cmd.case !== "assignDivisions" && !this.ownArmy(cmd.value.armyId)) return 0; // divisions can be given to the corps of another
    this.toasts.dismiss(this.inputError);
    const seq = cmd.case === "setCommander" ? this.session.command(cmd) : this.session.order(cmd);
    if (!seq) {
      this.unsent();
      return 0;
    }
    if (cmd.case === "cancelOrders" || cmd.case === "disbandField" || cmd.case === "dissolveCorps") this.resetTool();
    if (cmd.case === "queueOrder" || cmd.case === "replaceOrder") {
      const { orderId, task } = cmd.value;
      if (task.kind === TaskKind.OCCUPY && task.provinces.length) {
        // Successive strokes target the same order, including while paused.
        if (cmd.case === "queueOrder") this.painting = true;
        this.editing = orderId;
      } else if (task.kind === TaskKind.OCCUPY) {
        // The last province is gone and the order with it. The brush stays, to paint a new one.
        this.editing = undefined;
        this.painting = this.erase = false;
      } else if (this.editing !== undefined) this.resetTool();
    }
    this.plans.sent(seq, cmd);
    this.updateArmies();
    // The list at the side shows the same corps as the cards, and what left it is no longer picked.
    if (cmd.case === "attachCorps" || cmd.case === "disbandField") this.updatePanel();
    return seq;
  }

  /** Whether the player leads this organization. Says who does if not. */
  private ownArmy(id: number): boolean {
    const army = this.store.army(id);
    const holder = army && this.store.holderOf(army);
    if (holder) this.warn(S.charge.corps(holder.name));
    return !holder;
  }

  /** The same of what the map and the keys give orders to, without those of others. With none left it says who leads them. */
  private ownCommanded(): number[] {
    const all = this.commanded();
    const own = all.filter((id) => !this.holds(id));
    if (!own.length && all.length) this.ownArmy(all[0]);
    return own;
  }

  private holds(army: number): boolean {
    const a = this.store.army(army);
    return !!a && this.store.holderOf(a) !== null;
  }

  /** Whether the player leads what is selected. Says who does if not. */
  private inHand(): boolean {
    this.leaveTheirs();
    const [first] = this.selected;
    const d = first === undefined ? undefined : this.store.division(first);
    const holder = d && this.store.holderOf(d);
    if (holder) this.warn((d.army ? S.charge.corps : S.charge.units)(holder.name));
    return !holder;
  }

  /** Of divisions of the player's and of others picked together only the player's own stay: those of others are there to be looked at. */
  private leaveTheirs() {
    const { store } = this;
    if (!store.charge || this.selected.size < 2) return;
    const own = [...this.selected].filter((id) => store.isMine(store.division(id)!));
    if (!own.length || own.length === this.selected.size) return;
    this.selected.clear();
    for (const id of own) this.selected.add(id);
  }

  /** The organizations that the keys and the map give orders to: the picked corps, or the selected one. */
  private commanded(): number[] {
    if (this.picked.size) return [...this.picked].sort((a, b) => a - b);
    return this.army ? [this.army] : [];
  }

  /** Takes back every order of the picked corps, or of the selected organization. */
  private cancelArmyOrders(ids = this.ownCommanded()): { army: Army; seq: number }[] {
    const armies = ids.map((id) => this.ordersOf(id)).filter((a) => a !== null);
    const busy = armies.filter(independent);
    const sent = busy.map((army) => {
      const { id } = army;
      // Those under its orders on the water, but not the ones with a direct order of their own: that one stays.
      const under = (d: Division) => d.own && d.post >= 0 && (d.army === id || this.store.army(d.army)?.parent === id);
      const afloat = this.store.divisions.filter((d) => under(d) && this.store.afloat(d)).map((d) => d.id);
      const seq = this.sendToArmy({ case: "cancelOrders", value: { armyId: id } });
      if (seq && afloat.length) this.cancels.set(seq, afloat);
      return { army, seq };
    }).filter((s) => s.seq);
    if (!busy.length && armies.length) {
      // Those with a direct order keep it, and the card tells of what they do.
      const led = new Set(armies.flatMap((a) => directlyLed(this.store, a, this.store.armies)));
      this.toasts.show(S.nothingToCancel(armies.map((a) => a.name).join(", "), led.size), "info", led.size ? 8000 : undefined);
    }
    return sent;
  }

  /** The organizations whose divisions are listed while divisions are what is selected. */
  private listedArmies(): readonly number[] {
    return !this.army && this.panel.listing ? this.listed.filter((id) => id > 0) : [];
  }

  /** The same for the corps whose list the selected divisions were picked from. Its orders are out of sight: say so. */
  private cancelListedOrders() {
    const sent = this.cancelArmyOrders([...this.listedArmies()]);
    this.whenTaken(sent.map((s) => s.seq), (taken) => {
      this.toasts.show(S.canceled(sent.filter((s) => taken.includes(s.seq)).map((s) => s.army.name).join(", ")));
    });
  }

  /**
   * Takes back the orders given to the selected divisions themselves, with what was queued: each
   * follows its corps again. One that fights in enemy land pulls out, unless its corps has it take
   * that province; the staff decides (docs/operations.md section 5.6, X). What became of each is told
   * with the plan that answers.
   */
  cancelDivisionOrders() {
    if (!this.inHand()) return;
    const { fleets, others } = this.wholeFleets(this.selected);
    const able = this.store.fleets.filter((f) => fleets.includes(f.number) && (f.watch || this.leaving(f.ships).length < f.ships.length));
    const { called, led, dropped } = calledOff(this.store, fleets, others);
    const seqs: number[] = [];
    for (const { number: fleet } of able) {
      const seq = this.session.order({ case: "recallFleet", value: { fleet } });
      if (!seq) return this.unsent();
      seqs.push(seq);
    }
    for (const id of called) {
      const d = this.store.division(id);
      if (!d?.own || d.retreating) continue;
      const seq = this.session.order({ case: "recallDivision", value: { divisionId: id } });
      if (!seq) {
        this.unsent();
        return;
      }
      this.recalls.set(seq, id);
      seqs.push(seq);
    }
    this.whenTaken(seqs, () => {
      if (led.length) this.toasts.show(S.lanes.calledOff(led.map(S.fleet).join(", ")), "info", 8000);
      // A fleet keeps nothing any more once one of its warships alone is called off (docs/operations.md section 5.9).
      if (dropped.length) this.toasts.show(S.lanes.dropped(dropped.map(S.fleet).join(", ")), "info", 8000);
    });
    this.syncPending();
    this.requestDraw();
  }

  /** The fleets that are picked and do not keep the sea lanes yet. */
  private watchable() {
    const { fleets } = this.wholeFleets(this.selected);
    return this.store.fleets.filter((f) => !f.watch && fleets.includes(f.number));
  }

  /** Has the fleets that are picked keep the sea lanes, or no more if all of them do. */
  private watchLanes() {
    if (!this.inHand()) return;
    const { fleets } = this.wholeFleets(this.selected);
    if (!fleets.length) return this.toasts.show(S.lanes.whole);
    const on = !this.store.fleets.every((f) => f.watch || !fleets.includes(f.number));
    for (const fleet of fleets) if (!this.session.order({ case: "watchFleet", value: { fleet, on } })) return this.unsent();
  }

  /** Those of these that retreat, and take no orders. */
  private leaving(ids: readonly number[]): Division[] {
    return ids.flatMap((id) => this.store.division(id) ?? []).filter((d) => d.retreating);
  }

  /** Told once for all the corps that had it cancelled together: when the last of them is answered. */
  private tellCancelled() {
    if (this.cancels.size) return;
    const landing = this.landingFirst(this.cancelled.splice(0));
    if (landing.length) this.toasts.show(S.landThenStop(landing.length, this.shoresOf(landing), this.comesHome(landing)));
  }

  /** Those of `ids` that are on the water and go on to a shore though nobody sends them any more. */
  private landingFirst(ids: number[]): Division[] {
    return ids.map((id) => this.store.division(id)).filter((d) => d !== undefined && d.landing && this.store.afloat(d)) as Division[];
  }

  /** Whether all of these on the water get off on shores of the player's: nobody has to tell them to come back. */
  private comesHome(divisions: readonly Division[]): boolean {
    return divisions.every((d) => !d.path.length || this.store.provinces[this.store.landing(d.path)]?.controller === this.store.factionId);
  }

  /** Where divisions on the water get off, by name, each once. */
  private shoresOf(divisions: readonly Division[]): string[] {
    const shores = divisions.filter((d) => d.path.length).map((d) => this.store.landing(d.path));
    return [...new Set(shores)].map((p) => provinceName(this.store, p));
  }

  /** Recalled divisions that go on: over the sea to where they land (unless their corps is gathering, which calls them itself), or fighting for their corps or with no way out. Told of together, once every order is answered. */
  private tellRecalled() {
    if (this.recalls.size) return;
    const ids = this.recalled.splice(0);
    const sailing = this.landingFirst(ids);
    if (sailing.length) this.toasts.show(S.landsFirst(sailing[0].name, sailing.length, this.shoresOf(sailing), this.comesHome(sailing)));
    for (const id of ids) {
      const d = this.store.division(id);
      if (!d || !this.store.attacks(d) || d.retreating) continue;
      if (d.post >= 0) this.toasts.show(S.armySentIt(d.name));
      else if (!d.path.length) this.toasts.show(S.noWayOut(d.name));
    }
  }

  /** `same`: the order would only repeat the last one of the list. */
  private preview(army: Army, task: Task): { mission: Mission | null | undefined; fault: string | null; same?: boolean } {
    const st = this.store.static!;
    const index = this.editingIndex(army);
    const stale = this.editing === undefined ? army.lastOrderId === 0xffff_ffff_ffff_ffffn : index < 0;
    if (stale) return { mission: null, fault: S.reject[RejectReason.STALE_ORDER] };
    if (this.session.staffDown) return { mission: null, fault: S.staffDownOrder };
    const mission = this.store.designate(task);
    const last = army.queue.at(-1);
    if (this.editing === undefined && mission && last && task.kind !== TaskKind.OCCUPY && covers(last, mission)) {
      return { mission, fault: null, same: true };
    }
    const reason = checkTask(st, army.queue, task, mission, index);
    if (reason === RejectReason.PERSISTENT) {
      const conflict = index < 0 ? army.queue.at(-1) : mission;
      if (conflict && persistent(conflict)) return { mission, fault: S.persistent(S.mission[conflict.kind]) };
    }
    return { mission, fault: reason === null ? null : S.reject[reason] };
  }

  private warn(fault: string) {
    this.toasts.dismiss(this.inputError);
    this.inputError = this.toasts.show(fault, "error");
  }

  private queue(task: Task) {
    const army = this.ordersOf(this.army);
    if (!army) return;
    const { mission, fault, same } = this.preview(army, task);
    if (fault) return this.warn(fault);
    if (same) {
      this.toasts.show(S.already);
      return;
    }
    // A front takes nothing: what is behind it waits until others take the last of its borders, and nothing else would say so.
    const behind = this.editing === undefined && army.queue.some((m) => m.kind === MissionKind.FRONT);
    const seq = this.sendToArmy(orderCommand(army, task, this.editing));
    if (!seq) return;
    if (behind) this.whenTaken([seq], () => this.toasts.show(S.behindFront(mission ? mission.kind : null), "info", 10_000));
    if (mission) this.tellShared(seq, army, mission);
  }

  /** What a front that is pointed at comes to: which ports it is about, and how far the divisions of the army go. */
  private guards(army: Army, front: Mission): string {
    const [borders, ports, coast] = frontSize(front);
    const names = S.portNames(front.ports.map((p) => provinceName(this.store, p)));
    const troops = followers(this.store, army, this.hl.armies).length;
    return names + (borders || !troops || troops >= ports + coast ? "" : S.reaches(troops, ports, coast));
  }

  /** Others that hold the same border with a front of their own, rather than as one field army. */
  private tellShared(seq: number, army: Army, front: Mission) {
    const { others, cells, fields, on } = sharers(army, front, this.hl.armies);
    if (!others.length) return;
    const holders = others.map((a) => this.store.holderOf(a));
    const names = others.map((a, i) => (holders[i] ? S.charge.of(holders[i].name, a.name) : a.name));
    const text = holders.some((h) => h) ? S.sharedWithPartner(names, cells) : S.sharedFront(names, cells, fields, on);
    this.whenTaken([seq], () => this.toasts.show(text, "info", 10_000));
  }

  private editedMission() {
    const army = this.ordersOf(this.army);
    return army?.queue[this.editingIndex(army)];
  }

  private begin(province: number): Stroke {
    const st = this.store.static!;
    if (this.buildTool === "waters") {
      const stroke = new Stroke(st, this.erasing, this.layers, this.store.supply.forbidden, water(st));
      stroke.add(province);
      return stroke;
    }
    const target = this.editedMission();
    const initial = target?.kind === MissionKind.OCCUPY ? target.targets : [];
    const stroke = new Stroke(st, this.erasing, this.layers, initial);
    stroke.add(province);
    return stroke;
  }

  private strokeStart(p: Point) {
    if (!this.geo || !this.brushing) return;
    this.pointer = p;
    this.strokeLast = this.cam.toWorld(p);
    this.hl.hover = this.geo.find(this.strokeLast);
    this.stroke = this.begin(this.hl.hover);
    this.showPreview();
  }

  private strokeMove(p: Point) {
    if (!this.stroke || !this.geo || !this.strokeLast) return;
    this.pointer = p;
    const to = this.cam.toWorld(p);
    for (const cell of this.geo.crossed(this.strokeLast, to)) this.stroke.add(cell);
    this.strokeLast = to;
    this.hl.hover = this.geo.find(to);
    this.showPreview();
  }

  private strokeEnd(p: Point) {
    if (!this.stroke) return;
    this.strokeMove(p);
    if (this.buildTool === "waters") {
      const { added, removed } = this.stroke.changes();
      this.resetStroke();
      this.closeWaters(added, true);
      this.closeWaters(removed, false);
      return;
    }
    const task = this.stroke.task();
    this.resetStroke();
    const current = this.editedMission();
    if (current?.kind === MissionKind.OCCUPY && current.targets.length === task.provinces.length &&
        current.targets.every((p, i) => p === task.provinces[i])) return;
    // The eraser found nothing, or took back all that this stroke painted.
    if (current?.kind !== MissionKind.OCCUPY && !task.provinces.length) return;
    this.queue(task);
  }

  private resetStroke() {
    this.stroke = null;
    this.site = null;
    this.strokeLast = null;
    this.hl.hover = -1;
    this.showPreview();
  }

  private clicked(province: number): Task {
    return { kind: this.tool === "front" ? TaskKind.FRONT : TaskKind.DESTROY, provinces: [province] };
  }

  private showPreview() {
    const { hover } = this.hl;
    const army = this.hl.armies.find((a) => a.id === this.army);
    const units = this.store.charge && !this.army ? [...this.selected].map((id) => this.store.division(id)).filter((d) => d !== undefined) : [];
    const unit = units.find((d) => this.store.isMine(d)) ?? units[0]; // those of others picked with them do not go
    const holder = (army && this.store.holderOf(army)) ?? (unit?.own ? this.store.holderOf(unit) : null);
    let text = holder && this.picked.size < 2 ? (army ? S.charge.corps : S.charge.units)(holder.name)
      : this.tool ? (this.erasing ? S.eraseHint : S.hintTool[this.tool])
      : this.picked.size > 1 ? S.hintArmies : this.army ? S.hintArmy
      : this.store.whole ? S.watch.pick
      : this.selected.size && !this.troops().length ? S.hintFleet
      : this.selected.size ? (this.listedArmies().length ? `${S.hintDivision} · ${S.hintListed}` : S.hintDivision) : S.hintSelect;
    let invalid = false;
    let costly = false;
    this.hl.stroke = null;
    this.hl.crossing = null;
    this.hl.lost = [];
    this.hl.site = null;
    this.hl.closed = null;
    this.hl.watched = this.store.fleets.filter((f) => f.watch && f.ships.some((id) => this.selected.has(id))).flatMap((f) => watched(this.store, f));
    this.hl.havens = [...this.selected].some((id) => this.store.naval(id)) ? this.store.havens() : [];
    this.hl.offered = this.buildTool === "raise" ? this.store.building.raisingHubs() : [];
    if (this.buildTool) ({ text, invalid, costly = false } = this.buildPreview());
    if (this.tool && army && (hover >= 0 || this.stroke)) {
      if (this.tool === "sector") {
        const mission = army.queue[0];
        const borders = mission.borders.filter((b) => b.friendly === hover);
        invalid = !assignable(army, hover);
        const ports = borders.length || invalid ? [] : [hover];
        const name = (id: number | undefined) => this.hl.armies.find((a) => a.id === id)?.name;
        const current = name(army.sectors.find((s) => s.province === hover)?.corps);
        const pin = name(army.pins.find((s) => s.province === hover)?.corps);
        text = invalid ? S.sectorInvalid : S.assignment(current || S.unassigned, pin || S.sectorAuto);
        this.hl.stroke = { mission: { ...mission, borders, ports, coast: [] }, invalid, index: -1 };
      } else {
        const task = this.tool === "occupy" ? (this.stroke ?? this.begin(hover)).task() : this.clicked(hover);
        const { mission, fault, same } = this.preview(army, task);
        invalid = !!fault;
        // While nobody here can tell there is nothing to draw, and it can be given all the same.
        this.hl.stroke = mission === undefined && !invalid ? null : { mission: mission ?? null, invalid, index: this.editingIndex(army) };
        if (!task.provinces.length && this.editedMission()?.kind !== MissionKind.OCCUPY) text = S.nothingToErase;
        else if (fault) text = fault;
        else if (mission === undefined) text = this.store.designator.failed ? S.previewFailed : S.noPreview;
        else if (!mission) text = S.emptyOccupation;
        else if (same) text = S.already;
        else {
          const detail = mission.kind === MissionKind.FRONT ? S.front(...frontSize(mission)) + this.guards(army, mission)
            : mission.kind === MissionKind.SWEEP && !mission.targets.length ? S.wait[Wait.NO_TARGETS]
            : S.cells(mission.targets.length);
          text = S.preview(missionName(mission, nationNames(this.store.static!, mission)), detail);
        }
      }
    }
    if (!this.tool && !this.buildTool && hover >= 0) {
      const way = this.wayTo(hover);
      if (way) ({ text, invalid = false, crossing: this.hl.crossing = null, lost: this.hl.lost = [] } = way);
    }
    const aimed = this.aiming ? this.watchable() : [];
    if (aimed.length) {
      const seas = new Set(aimed.flatMap((f) => wouldWatch(this.store, f)));
      this.hl.watched = [...seas];
      const lane = laneWithin(this.store, seas);
      text = S.lanes.aim(lane && { ...lane, port: provinceName(this.store, lane.port) });
    }
    this.hint.classList.toggle("invalid", invalid);
    this.hint.classList.toggle("costly", costly);
    if (this.hint.textContent !== text) this.hint.textContent = text;
    this.showHeld();
    this.requestDraw();
  }

  /**
   * What an order to go there would mean, if it is more than a walk: that there is no way, or where they get on and off
   * a ship and what is in sight on the way, or how long warships sail. Of several ways the one with the most divisions
   * tells, and where the others land. With Shift they start from the end of what is ordered so far.
   */
  private wayTo(dest: number): { text: string; invalid?: boolean; crossing?: Crossing[]; lost?: number[] } | null {
    const { store } = this;
    const st = store.static;
    const troops = this.army ? sections(store, this.commanded()).flatMap((s) => s.divisions.map((d) => d.id)) : this.troops();
    const fleet = !troops.length && this.selected.size > 0;
    const known = (fleet ? [...this.selected] : troops).filter((id) => store.division(id));
    // Of what several lead only the player's own goes.
    const mine = store.charge ? known.filter((id) => store.isMine(store.division(id)!)) : known;
    const ids = mine.length ? mine : known;
    if (!st || !ids.length) return null;
    const holder = store.holderOf(store.division(ids[0])!);
    if (holder) return { text: (this.army ? S.charge.corps : S.charge.units)(holder.name), invalid: true };
    const none = { text: S.reject[RejectReason.NO_PATH], invalid: true };
    if (!st.reachable(dest)) return none;
    if (fleet && !st.isSea(dest)) return { text: S.shipsStay, invalid: true };
    const start = (id: number) => {
      const d = store.division(id)!;
      return (this.holding && !this.army ? stopsOf(store, d, this.hl.pending).at(-1) : undefined) ?? d.province;
    };
    const later = (left: "old" | "missing") => this.askLater(left === "missing" ? 0 : 200);
    const rest = { walk: 0, ticks: 0, stay: 0 };
    const own = waysOver(store, ids, dest, start, WAYS_MS, later, rest);
    if (own === null) return none;
    if (!own?.length) return null; // nobody here can tell yet, or they walk
    const mixed = !this.army && !fleet && troops.length < this.selected.size && !st.isSea(dest);
    const guards = [...this.selected].filter((id) => !troops.includes(id));
    const all = mixed && !this.holding ? together(store, own) : null;
    const rested = all && restAshore(store, all.gather, dest, all.ways[0].divisions, guards, WAYS_MS, later);
    // Those that land beside the place they are sent to do not come back out for the others.
    const onward = rested?.onward ?? [];
    const walkOn = onward.flatMap((w) => w.divisions);
    const goes = all?.ways[0].divisions.filter((id) => !walkOn.includes(id)) ?? [];
    const convoy = goes.length ? all : null;
    const ways = convoy ? [{ ...convoy.ways[0], divisions: goes }, ...convoy.ways.slice(1)] : all ? [...onward, ...all.ways.slice(1)] : own;
    const [{ type, from, path, boards, lands }] = ways;
    const ticks = st.ticks(type, from, path);
    const name = (p: number) => provinceName(store, p);
    if (fleet) return { text: (this.holding ? null : this.chasePreview(dest, ticks)) ?? S.sailingPreview(name(dest), ticks), crossing: ways };
    // Off the ship at a shore of another they need what it takes to attack, and at sea it does not come back.
    const hostile = ways.filter((w) => w.lands >= 0 && store.provinces[w.lands].controller !== store.factionId);
    const spent = hostile.flatMap((w) => w.divisions).filter((id) => store.isSpent(store.division(id)!)).length;
    if (spent && spent === ids.length) return { text: S.tooSpent(name(hostile[0].lands)), invalid: true, crossing: ways };
    // Of a convoy the time runs on from when all have gathered: the walk there is in `gathers`.
    const sail = convoy ? onwardFrom(ways[0], convoy.gather) : { from, path };
    const landed = lands < 0 ? ticks : st.ticks(type, sail.from, sail.path.slice(0, sail.path.indexOf(lands) + 1));
    if (boards < 0 && lands < 0) return null; // on the water and to stay there
    const gathers = convoy ? gathersIn(store, convoy, ways[0].divisions, guards, WAYS_MS, later) : undefined;
    if (convoy && guards.every((id) => store.isWeary(store.division(id)!))) return { text: S.escortWorn, invalid: true, crossing: ways };
    if (gathers === null) return { text: S.escortNoWay, invalid: true };
    const way = convoy && lands >= 0 ? S.escortPreview(name(convoy.gather), name(lands), gathers, landed)
      : lands < 0 ? S.boardingPreview(name(boards), ticks)
      : boards < 0 ? S.landingPreview(name(lands), landed) : S.crossingPreview(name(boards), name(lands), landed);
    const coming = convoy ? comeAlone(store, convoy.gather, ways[0].divisions, WAYS_MS, later) : [];
    const wait = convoy && waitBare(store, convoy.gather, goes.filter((id) => !rested!.ashore.includes(id)), guards, WAYS_MS, later);
    const back = convoy ? convoy.back.filter((id) => goes.includes(id) && !rested!.ashore.includes(id)).length : 0;
    const shown = [...ways, ...(convoy ? onward : []), ...coming];
    const { unseen, ships, lost } = dangers(store, shown);
    const ashore = ways.filter((w) => w.lands >= 0);
    // Those that land at one place go on by one way.
    const bare = new Map(ashore.map((w) => [w.lands, w]));
    for (const [at, w] of bare) if (!landsWithoutPort(store, w)) bare.delete(at);
    const count = (of: Way[]) => of.reduce((n, w) => n + w.divisions.length, 0);
    const unfed = count(ashore.filter((w) => bare.has(w.lands)));
    const text = [
      (count(ways) < ids.length ? S.ofThem(count(ways)) : "") + way,
      wait ? S.escortWait(wait.divisions, wait.ticks) : "",
      convoy && rested!.ashore.length ? S.escortRest(rested!.ashore.length) : "",
      walkOn.length ? S.escortOnward(walkOn.length) : "",
      lands >= 0 && lands !== dest ? S.onwards(name(dest), convoy ? (gathers ?? 0) + st.ticks(type, sail.from, sail.path) : ticks) : "",
      S.landElsewhere(elsewhere(ways).map(([p, n]) => [name(p), n])),
      unfed ? S.noPortThere(unfed < count(ashore) ? unfed : 0) : "",
      ships ? S.shipsOnTheWay(ships) : "",
      lost.length ? S.lostOnTheWay(lost.length) : "",
      unseen ? S.unseenSeas(unseen) : "",
      spent ? S.someSpent(spent) : "",
      convoy ? (convoy.apart ? S.escortApart(convoy.apart) : "") : mixed ? S.shipsStayBehind : "",
      coming.length ? S.escortBare(count(coming)) : "",
      back ? S.escortBack(back) : "",
      rest.walk ? S.restWalk(rest.walk, rest.ticks) : "",
      rest.stay ? S.restStay(rest.stay) : "",
      !mixed && !this.holding && !st.isSea(dest) && store.fleets.length && (unseen || ships || lost.length) ? S.escortHint : "",
    ].filter(Boolean).join(" · ");
    return { text, crossing: shown, lost };
  }

  /** That a click of the fleet there goes after an enemy, and which, or null. */
  private chasePreview(sea: number, ticks: number): string | null {
    const { store } = this;
    const foes = this.prey.at(store, sea, performance.now()).ids.flatMap((id) => store.division(id) ?? []);
    if (!foes.length) return null;
    const nations = new Set(foes.map((d) => d.faction));
    const nation = nations.size === 1 ? store.static!.faction(foes[0].faction) : undefined;
    const ships = foes.filter((d) => store.isShip(d)).length;
    return S.lanes.chasePreview(nation?.name || nation?.key || S.lanes.foes, ships, foes.length - ships, ticks);
  }

  /** The preview once more, for the ways it had no time to ask for. */
  private askLater(ms: number) {
    clearTimeout(this.asking);
    this.asking = window.setTimeout(() => this.showPreview(), ms);
  }

  /** The painting tool in hand, beside the pointer. */
  private showHeld() {
    const { pointer } = this;
    this.held.hidden = !this.brushing || (this.tool === "occupy" && !this.army) || !pointer;
    if (!pointer || this.held.hidden) return;
    const text = S.held(this.erasing ? S.erase : S.brush, this.sizes[this.size - 1]);
    if (this.held.textContent !== text) this.held.textContent = text;
    this.held.classList.toggle("erase", this.erasing);
    // Below and to the right of the pointer, but never past the edge of the map.
    const x = Math.min(pointer.x + 16, this.renderer.width - 150);
    const y = Math.min(pointer.y + 18, this.renderer.height - 26);
    this.held.style.transform = `translate(${x}px, ${y}px)`;
  }

  private onConn(s: ConnState) {
    this.conn = s;
    if (s === "closed") {
      this.lost = true;
      this.newcomes = false;
    }
    if (s === "open") this.lost = false;
    else this.steady = false;
    this.updateChrome();
  }

  private showNations(open: boolean) {
    this.nations.root.hidden = !open;
    this.topbar.pressed(open);
    this.nations.update(this.store);
  }

  /** Tells the host of somebody who wants to come in, and how they can. Whether they can ask for a seat in this match is what the join page reads. */
  private showNewcomer(waits: boolean) {
    const { status } = this.store;
    if (!waits) {
      this.newcomer.hidden = true;
      this.newcomerOf = null;
    } else if (this.newcomerOf !== status) {
      // Who sits where comes with the status, and so may the answer.
      this.newcomerOf = status;
      void fetchMatch(this.join.matchId).then(({ factions }) => factions.some((f) => f.shares), () => false).then((shares) => {
        if (this.newcomerOf !== status) return;
        setText(this.newcomer, shares ? S.newcomerMayAsk : S.renewNewcomer);
        this.newcomer.classList.toggle("long", shares);
        this.newcomer.hidden = false;
      });
    }
  }

  private updateChrome() {
    const { status, matchKey, factionId } = this.store;
    // One who takes over a nation that was beaten already has no part in that.
    if (status?.phase === MatchPhase.RUNNING && this.store.joined && !status.defeats.some((d) => d.factionId === factionId)) {
      this.played.mark(matchKey, factionId);
    }
    const mine = this.played.has(matchKey, factionId);
    this.topbar.update(this.store, this.conn, this.surrender !== 0, mine);
    this.renew.hidden = !this.store.isHost || this.store.status?.phase !== MatchPhase.RUNNING;
    this.renew.disabled = this.conn !== "open";
    this.showNewcomer(!this.renew.hidden && !!status?.newcomer && !this.store.requests.length); // who asks has a row of their own
    this.updateWatching();
    this.result.update(this.store, mine);
    this.lobby.update(this.store, mine, this.result.behind || !!this.opening?.start || this.looking || this.store.status?.searchLeft !== undefined, this.guide.on, this.opened);
    this.search.update(this.store, this.lost);
    this.nations.update(this.store);
    if (this.lost || status?.phase !== MatchPhase.RUNNING) this.crew.open(false);
    this.crew.update(this.store);
    this.party.update(this.store);
    this.party.root.hidden ||= this.lost || status?.phase !== MatchPhase.RUNNING; // the lobby has them too
    // A server that was started again has forgotten the player, and waits for the other to let them in. It is there.
    const { letIn } = this.session;
    const asking = this.session.asking || letIn || (this.newcomes && this.store.token === "");
    this.banner.hidden = !this.lost || asking;
    this.awaited.hidden = !asking;
    setText(this.awaitedOf, letIn ? S.asking.letIn : S.asking.wait(this.whoAnswers() ?? this.join.askedOf ?? ""));
    const why = standstill(status, this.store);
    this.stopped.hidden = this.lost || why?.kind !== "unattended";
    const text = why && why.kind !== "unattended" ? this.standstillText(why) : "";
    this.why.hidden = this.lost || !text;
    if (this.why.textContent !== text) this.why.textContent = text;
  }

  setMode(mode: MapMode) {
    if (mode === "economy" && this.store.whole) return; // stocks and what is on the way are nobody's to see
    this.hl.mode = mode;
    for (const [m, b] of this.modeButtons) {
      b.classList.toggle("active", m === mode);
      b.setAttribute("aria-pressed", String(m === mode));
    }
    if (mode !== "economy" && this.buildTool) this.setBuildTool(null);
    if (this.store.joined) {
      this.updateArmies(); // the legend
      this.updateWorks();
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
    if (this.control({ case: "setSpeed", value: { speed } })) this.askedSpeed = speed;
  }

  // ---- Selection and orders ----

  private click(p: Point, add: boolean) {
    if (!this.geo) return;
    if (this.store.whole) return this.look(this.pressedCells);
    this.raiseInto = 0;
    if (this.army && this.tool) {
      const province = this.geo.find(this.ground);
      if (province < 0) return;
      this.hl.hover = -1;
      if (this.tool === "sector") {
        const army = this.ordersOf(this.army);
        if (!army || !assignable(army, province)) return this.warn(S.sectorInvalid);
        this.sendToArmy({ case: "assignSector", value: { armyId: this.army, province, corps: this.sector } });
      } else if (this.tool !== "occupy") this.queue(this.clicked(province));
      return;
    }
    if (!add && !this.army) this.unlist();
    const hit = this.pressed === undefined ? this.renderer.hit(p) : this.pressed;
    this.pressed = undefined;
    // From far the divisions that stand together are picked together.
    if (hit && "stack" in hit && hit.own) {
      const ids = hit.stack.filter((id) => this.store.division(id)?.own);
      if (!add) this.selected.clear();
      return this.toggle(ids);
    }
    if (hit && "division" in hit && this.store.division(hit.division)?.own) {
      const id = hit.division;
      const keep = add && this.panel.lists(id);
      if (this.army) this.selectArmy(0, keep ? this.listed : []);
      else if (!keep) this.unlist(); // the panel shows what is selected together
      if (!add) {
        this.selected.clear();
        this.selected.add(id);
      } else if (this.selected.has(id)) this.selected.delete(id);
      else this.selected.add(id);
      this.hl.province = -1;
    } else if (hit && "overflow" in hit && add) {
      return this.toggle(this.ownIn(hit.overflow));
    } else if (hit && "overflow" in hit) {
      // A crowded province: its panel lists every division there.
      this.selected.clear();
      this.hl.province = hit.overflow;
    } else if (add && this.selected.size) {
      return this.toggle(this.ownIn(this.aim(p, hit, this.ground))); // with those of the provinces picked before
    } else {
      this.selected.clear();
      this.hl.province = this.aim(p, hit, this.ground);
    }
    this.updatePanel();
    this.showPreview();
  }

  /** Draws the rectangle anew, or takes it away. It holds on to the land where it began. */
  private setBox(box: Game["box"]) {
    this.box = box;
    this.marquee.hidden = !box;
    if (!box) return;
    const { width, height } = this.renderer;
    const on = (at: number, size: number) => Math.max(0, Math.min(size, at));
    const { x0, y0, x1, y1 } = this.boxed(box);
    const [left, top, right, bottom] = [on(x0, width), on(y0, height), on(x1, width), on(y1, height)];
    Object.assign(this.marquee.style, { left: `${left}px`, top: `${top}px`, width: `${right - left}px`, height: `${bottom - top}px` });
  }

  /**
   * What the rectangle covers, on the screen. The pointer reaches as far as the map in sight; where
   * it began can be out of sight by now, and what was passed on the way is in it all the same.
   */
  private boxed({ from, to }: { from: Point; to: Point }): Rect {
    const a = this.cam.toScreen(from);
    const on = (at: number, size: number) => Math.max(0, Math.min(size, at));
    const { width, height } = this.renderer;
    const b = { x: on(to.x, width), y: on(to.y, height) };
    return { x0: Math.min(a.x, b.x), y0: Math.min(a.y, b.y), x1: Math.max(a.x, b.x), y1: Math.max(a.y, b.y) };
  }

  /**
   * Selects the own divisions in the rectangle, or adds them to those selected. With none it lets
   * go of those, as a click on bare land does; a corps in hand stays. A click that slipped is a click:
   * what is smaller than a "+N" box cannot be meant to go around one.
   */
  private pickBox(p: Point, add: boolean) {
    if (!this.box) return; // dropped on the way
    const within = this.boxed({ ...this.box, to: p });
    this.setBox(null);
    // The counters stand where they were last drawn: before the map moved, perhaps.
    const { x, y, scale } = this.cam;
    if (x !== this.seen.x || y !== this.seen.y || scale !== this.seen.scale) this.draw();
    const marks = this.renderer.within(within);
    const own = (ids: readonly number[]) => ids.filter((id) => this.store.division(id)?.own);
    const slipped = Math.max(within.x1 - within.x0, within.y1 - within.y0) <= SMALL_BOX;
    if (slipped) {
      const map = this.canvas.getBoundingClientRect();
      if (this.toasts.follow(this.spot.x + map.left, this.spot.y + map.top)) return;
      // On the counter of a division it was pressed on, too: with Ctrl that can take it out.
      const pressed = JSON.stringify(this.pressed);
      if (!marks.some((m) => !("overflow" in m.hit) && own(m.ids).length && JSON.stringify(m.hit) !== pressed)) return this.click(p, add);
    }
    const ids = own(marks.flatMap((m) => m.ids));
    this.raiseInto = 0;
    if (!add) {
      if (!this.army) this.unlist();
      this.selected.clear();
    }
    if (ids.length) {
      this.leaveCorps(ids);
      for (const id of ids) this.selected.add(id);
      this.hl.province = -1;
    }
    this.updatePanel();
    this.showPreview();
  }

  private ownIn(province: number): number[] {
    return this.store.divisionsIn(province).filter((d) => d.own).map((d) => d.id);
  }

  /** Selects all own divisions in a province. Its panel stays, as it does for one of them. */
  private selectHere(province: number, add: boolean) {
    if (!add) this.selected.clear();
    this.toggle(this.ownIn(province), true);
  }

  /** Adds own divisions to the selection, or takes them out if all of them are in it. */
  private toggle(ids: number[], keepList = false) {
    const own = ids.filter((id) => this.store.division(id)?.own);
    if (!own.length) return;
    this.leaveCorps(own);
    const all = own.every((id) => this.selected.has(id));
    for (const id of own) {
      if (all) this.selected.delete(id);
      else this.selected.add(id);
    }
    if (!keepList) this.hl.province = -1;
    this.updatePanel();
    this.showPreview();
  }

  /** Closes the list of divisions. */
  private unlist() {
    if (!this.listed.length) return;
    this.listed = [];
    this.updateArmies(); // the card of those in no corps
  }

  /**
   * From the corps that is picked to divisions. Its list stays only if it shows them all: one that does not would take
   * them out of the selection. The province that is open stays open.
   */
  private leaveCorps(ids: number[]) {
    const listed = ids.every((id) => this.panel.lists(id)) ? this.listed : [];
    if (this.army) {
      const { province } = this.hl;
      this.selectArmy(0, listed);
      this.hl.province = province;
    } else if (!listed.length) this.unlist();
  }

  /** Selects these divisions, from the list of a corps, which stays, or from the panel of a province. */
  private pick(ids: number[]) {
    this.leaveCorps(ids);
    this.selected.clear();
    for (const id of ids) if (this.store.division(id)?.own) this.selected.add(id);
    this.updatePanel();
    this.showPreview();
  }

  selectOnly(id: number) {
    if (!this.store.division(id)?.own) return;
    if (this.army) this.selectArmy(0);
    else this.unlist();
    this.selected.clear();
    this.selected.add(id);
    this.hl.province = -1;
    this.updatePanel();
    this.showPreview();
  }

  clearSelection() {
    this.selectArmy(0);
  }

  /**
   * Right-click sends the selected divisions to a province, or gathers the corps there: its operations
   * stop and stay in the list. With Shift they go there after the orders they have.
   */
  private order(p: Point, append: boolean) {
    if (!this.geo || this.stroke || this.store.whole) return;
    if (this.buildTool) return this.setBuildTool(null);
    // With a tool in hand it only puts the tool down: nobody sends a corps away in the middle of painting.
    if (this.tool) return this.setTool(null);
    const dest = this.goal(p);
    if (dest < 0) return;
    if (this.army) {
      if (!this.store.static?.reachable(dest)) return this.warn(S.reject[RejectReason.NO_PATH]);
      for (const armyId of this.ownCommanded()) {
        this.sendToArmy({ case: "moveArmy", value: { armyId, destination: dest, append } });
      }
      return;
    }
    if (!this.selected.size || !this.inHand()) return;
    if (!this.store.static?.reachable(dest)) return this.warn(S.reject[RejectReason.NO_PATH]);
    // Warships cannot go ashore: of a mixed selection the divisions go alone.
    const ashore = !!this.store.static?.passable(dest);
    const going = ashore ? this.troops() : [...this.selected];
    // Those that cross the sea do so with the warships that are picked along with them. A stop on the way there is for each alone.
    const ships = [...this.selected].filter((id) => this.store.isShip(this.store.division(id)!));
    const together = ashore && !append && ships.length > 0 && going.length > 0;
    const ways = together ? waysOver(this.store, going, dest, (id) => this.store.division(id)?.province ?? -1) : [];
    const escort = ways === undefined || !!ways?.length; // as long as nobody here can tell, the staff sees who walks
    if (!going.length) this.toasts.show(S.shipsStay, "error");
    const { ids: prey, sea } = append || this.troops().length ? { ids: [], sea: dest } : this.prey.at(this.store, dest, performance.now());
    const { fleets, others } = this.wholeFleets(going);
    const move = (seq: number, ids: readonly number[], to = dest) => {
      if (seq) this.pending.set(seq, ids.map((division) => ({ division, dest: to, append })));
      else this.unsent();
      return seq > 0;
    };
    if (escort) {
      const seq = this.session.order({ case: "escortShips", value: { ships, troops: going, province: dest } });
      if (move(seq, going)) {
        this.convoys.add(seq);
        this.tellLeft(seq, ships);
      }
      this.syncPending();
      return this.requestDraw();
    }
    if (prey.length) return this.chase(going, prey, sea);
    this.seaWatch.sent(going);
    for (const { number, ships } of this.store.fleets) {
      if (!fleets.includes(number)) continue;
      const seq = this.session.order({ case: "moveFleet", value: { fleet: number, destination: dest, append } });
      if (!move(seq, ships)) return;
      const home = this.store.fleets.find((f) => f.number === number)?.watch?.home ?? dest;
      if (home !== dest && this.leaving(ships).length < ships.length) {
        const text = S.lanes.moved(S.fleet(number), provinceName(this.store, dest));
        this.whenTaken([seq], () => this.toasts.show(text));
      }
      this.tellLeft(seq, ships);
    }
    const alone: number[] = [];
    for (const id of others) {
      const seq = this.session.move(id, dest, append);
      if (!move(seq, [id])) return;
      alone.push(seq);
    }
    if (going.length < this.selected.size) this.whenTaken(alone, () => this.toasts.show(S.shipsStayBehind));
    this.syncPending();
    this.requestDraw();
  }

  /**
   * The province that a click at this point is about. A marker from far covers the cells under it,
   * and may have made way for another one: it stands for the province where most of its divisions
   * are. With a tool in hand it is the cell under the pointer, as the preview shows.
   */
  private aim(p: Point, hit = this.renderer.hit(p), ground = this.cam.toWorld(p)): number {
    const cell = this.geo!.find(ground);
    if (this.tool || this.buildTool || !hit || !("stack" in hit)) return cell;
    return this.crowded(hit.stack);
  }

  /**
   * The same for a right click and what is shown before it. The marker of a fleet covers the seas next to it: warships
   * that are sent there mean the enemy that lies under it.
   */
  private goal(p: Point): number {
    const at = this.aim(p);
    const hit = this.renderer.hit(p);
    if (this.tool || this.buildTool || !hit || !("stack" in hit)) return at;
    const cell = this.geo!.find(this.cam.toWorld(p));
    const now = performance.now();
    const under = cell >= 0 && cell !== at && this.selected.size > 0 && !this.army && !this.troops().length;
    return under && !this.prey.at(this.store, at, now).ids.length && this.prey.at(this.store, cell, now).ids.length ? cell : at;
  }

  /** The province with the most of these divisions, the first of those with as many. */
  private crowded(ids: readonly number[]): number {
    const count = new Map<number, number>();
    for (const id of ids) {
      const at = this.store.division(id)?.province;
      if (at !== undefined) count.set(at, (count.get(at) ?? 0) + 1);
    }
    return [...count].sort(([a, n], [b, m]) => m - n || a - b)[0]?.[0] ?? -1;
  }

  private onCommandResult(r: CommandResult) {
    const convoy = this.convoys.delete(r.clientSeq);
    const accepted = r.status === CommandStatus.ACCEPTED;
    // One that is refused changes nothing, and no plan comes of it.
    if (this.regroups.delete(r.clientSeq) && accepted) this.regrouped = true;
    const waiting = this.whenAnswered.get(r.clientSeq);
    this.whenAnswered.delete(r.clientSeq);
    for (const hear of waiting ?? []) hear(accepted);
    const moves = this.pending.get(r.clientSeq);
    if (accepted) {
      this.pending.delete(r.clientSeq); // the plan that follows has it
      const recalled = this.recalls.get(r.clientSeq);
      if (recalled !== undefined) this.recalled.push(recalled);
      this.recalls.delete(r.clientSeq);
      this.cancelled.push(...this.cancels.get(r.clientSeq) ?? []);
      this.cancels.delete(r.clientSeq);
      this.plans.accepted(r.clientSeq, Number(r.applyTick));
      this.store.building.accepted(r.clientSeq, Number(r.applyTick));
      return;
    }
    const move = moves?.[0] ?? this.plans.command(r.clientSeq);
    const queued = move && ("append" in move ? move.append : move.case === "moveArmy" && move.value.append);
    if (this.store.building.rejected(r.clientSeq) || this.plans.rejected(r.clientSeq)) {
      this.updateArmies();
      this.updateWorks();
      this.updatePanel();
      this.tellStranded();
    }
    if (this.recalls.delete(r.clientSeq)) this.tellRecalled();
    if (this.cancels.delete(r.clientSeq)) this.tellCancelled();
    // Refused by the staff or by the server: on receipt, or (rarely) later when it was applied.
    this.pending.delete(r.clientSeq);
    this.syncPending();
    this.requestDraw();
    const whose = (moves ?? []).flatMap((m) => this.store.division(m.division) ?? []);
    if (r.clientSeq === this.surrender) {
      this.surrender = 0;
      this.updateChrome();
      if (r.reason === RejectReason.MATCH_OVER) return; // it has ended another way by now
    }
    const reason = convoy && r.reason === RejectReason.NO_PATH ? S.escortNoWay : refusal(r.reason, { queued: !!queued, unsent: this.session.unsent(r.clientSeq), staffDown: this.session.staffDown, paused: !!this.store.status?.paused });
    if (!whose.length) {
      this.toasts.show(S.commandRejected(reason), "error");
      return;
    }
    // An order to many divisions is refused one by one: say it once.
    if (!this.refused.size) setTimeout(() => this.showRefused(), 60);
    this.refused.set(reason, [...(this.refused.get(reason) ?? []), ...whose]);
  }

  private showRefused() {
    for (const [reason, whose] of this.refused) {
      const each = [...new Map(whose.map((d) => [d.id, d])).values()];
      const ships = each.filter((d) => this.store.isShip(d)).length;
      this.toasts.show(S.commandRejected(S.rejectedDivisions(each.map((d) => d.name), ships, reason)), "error");
    }
    this.refused.clear();
  }

  private onServerError(e: ServerError) {
    this.opening = undefined; // it may have been refused: the lobby shows what there is to do
    const text = S.error[e.code] ?? e.message;
    if (this.lobby.root.hidden) this.toasts.show(text, "error");
    else this.lobby.refuse(text);
  }

  private syncPending() {
    const moves = [...this.pending.values()].flat();
    this.hl.pending = moves;
    // Only where a division will still go: a later order can take an earlier one back.
    const stops = new Map(moves.map((m) => [m.division, this.store.division(m.division)]));
    this.hl.rings = new Set([...stops.values()].flatMap((d) => (d ? stopsOf(this.store, d, moves) : []))
      .filter((p) => moves.some((m) => m.dest === p)));
  }

  // ---- Keys ----

  private key(e: KeyboardEvent) {
    const status = this.store.status;
    const tools: Record<string, Tool> = { f: "front", g: "occupy", r: "destroy" };
    const letter = letterOf(e);
    const digit = /^[1-9]$/.test(e.key);
    // With Shift the key is another character. Ctrl, Alt and a digit are taken: by the corps, and by the browser.
    const fleet = e.shiftKey && !e.ctrlKey && !e.metaKey ? Number(/^Digit([1-9])$/.exec(e.code)?.[1] ?? 0) : 0;
    const space = e.code === "Space" || e.key === " ";
    // There is nothing to command: what is left is the time, and the map.
    if (this.store.whole && e.key !== "Escape" && !space && !"+=-_".includes(e.key)) return;
    // Also when the key repeats: the browser would scroll, or change tabs.
    if (space || (digit && (e.ctrlKey || e.metaKey))) e.preventDefault();
    // Held down, a key does what one press does. Only the speed and the size of the brush go on, a step at a time.
    if (e.repeat && !"+=-_".includes(e.key) && e.code !== "BracketLeft" && e.code !== "BracketRight") return;
    if (e.key === "Escape") {
      if (this.store.whole) this.look([]);
      else if (this.box) this.setBox(null);
      else if (this.buildTool && (this.site || this.stroke || this.railFrom >= 0)) {
        if (this.site || this.stroke) this.resetStroke(); // only what is being drawn
        else this.railFrom = -1;
        this.showPreview();
      } else if (this.buildTool) this.setBuildTool(null);
      else if (this.tool) this.setTool(null);
      else this.clearSelection();
    } else if (this.brushing && letter === "e") {
      // While Shift holds the eraser there is nothing to swap: letting go brings back what was in hand.
      if (this.holding) return;
      if (!this.erase && !this.erasable) this.warn(this.buildTool ? S.waters.nothing : S.nothingToErase);
      else this.hold({ erase: !this.erase });
    } else if (this.brushing && (e.code === "BracketLeft" || e.code === "BracketRight")) {
      const size = this.size + (e.code === "BracketLeft" ? -1 : 1);
      this.hold({ size: Math.min(this.sizes.length, Math.max(1, size)) });
    } else if (tools[letter]) {
      const tool = tools[letter];
      this.setTool(this.tool === tool ? null : tool);
    } else if (letter === "x") {
      if (this.army) this.cancelArmyOrders();
      else if (e.shiftKey && this.listedArmies().length) this.cancelListedOrders();
      else this.cancelDivisionOrders();
    } else if (letter === "v" && !this.army && this.selected.size && !this.troops().length) {
      this.watchLanes();
    } else if (letter === "v" || letter === "c") {
      this.run(letter === "v");
    } else if (space) {
      if (status?.phase === MatchPhase.RUNNING) this.control({ case: "setPause", value: { paused: !status.paused } });
    } else if (fleet) {
      if (this.store.fleets.some((f) => f.number === fleet)) this.pickFleet(FLEET + fleet);
      else this.toasts.show(S.noFleetAt(fleet));
    } else if (digit) {
      const n = Number(e.key);
      if (e.ctrlKey || e.metaKey) {
        this.assignByNumber(n);
        return;
      }
      const corps = this.plans.lineup().find((c) => c.place === n);
      if (corps && corps.id > 0) this.selectArmy(corps.id);
      else this.toasts.show(corps ? S.corpsSoon(n) : S.noCorps(n));
    } else if ("+=-_".includes(e.key) && status) {
      const speed = (this.askedSpeed || status.speed) + ("+=".includes(e.key) ? 1 : -1);
      if (!this.store.isHost || SPEEDS.includes(speed)) this.setSpeed(speed);
    }
  }

  // ---- Drawing ----

  private updatePanel() {
    this.leaveTheirs();
    if (this.store.whole) this.cells?.fill(this.store);
    const corps = this.store.army(this.army)?.field === false ? this.army : this.raiseInto;
    const { listing } = this.panel;
    this.panel.update(this.store, this.selected, this.store.whole ? -1 : this.hl.province, corps, this.listed);
    // A list shows all that is picked: one that leaves it another way than by
    // the player's hand, unseen, must not go along with the next move. The last
    // corps or division to leave takes the list itself away.
    const emptied = listing && !this.panel.listing && this.listed.length > 0 && this.hl.province < 0;
    const gone = [...this.selected].filter((id) => (this.panel.listing || emptied) && !this.panel.lists(id));
    if (gone.length) {
      for (const id of gone) this.selected.delete(id);
      this.panel.update(this.store, this.selected, this.hl.province, corps, this.listed);
      this.showPreview();
    }
    // Once the last one has found a corps, or gone down, the list is over, not waiting for the next.
    if (this.listed[0] <= 0 && this.hl.province < 0 && !this.panel.listing) this.listed = [];
    this.showLegend();
    if (this.marks() !== this.marked) this.updateArmies();
  }

  /** In the same corner as the panel, but beside a list of divisions. */
  private showLegend() {
    this.legend.hidden = !this.legend.childElementCount || (!this.panel.box.hidden && !this.panel.listing);
  }

  private layout() {
    this.renderer.resize();
    this.clearNations();
    // Expanding the controls changes the viewport. Refit only while the
    // player still has the original overview, preserving every pan and zoom.
    const fit = this.fitted;
    const { x, y, scale } = this.cam;
    const height = this.renderer.height - this.hintRoom();
    if (this.geo && this.renderer.width > 1 && (!fit || (x === fit.x && y === fit.y && scale === fit.scale))) {
      this.cam.fit(this.geo.bounds, this.renderer.width, height, 16, this.geo.typical);
      this.fitted = { x: this.cam.x, y: this.cam.y, scale: this.cam.scale };
    } else if (this.geo && this.renderer.width > 1) {
      // Elsewhere the view stays, but how far it can be zoomed out goes by the window as it is now.
      this.cam.limit(this.geo.bounds, this.renderer.width, height, 16, this.geo.typical);
    }
    this.draw();
  }

  /** How much of the map the hint lies over, from the bottom: the whole map is shown above it. */
  private hintRoom(): number {
    const hint = this.hint.getBoundingClientRect();
    return hint.height ? Math.max(0, this.canvas.getBoundingClientRect().bottom - hint.top) : 0;
  }

  /** A tool means the cell under the pointer, where a click without one means a whole marker. */
  private repoint() {
    if (this.geo && this.hl.hover >= 0 && this.pointer) this.hl.hover = this.goal(this.pointer);
    this.showCursor();
  }

  /** A click on the map is an order with the tool in hand, or a stroke of it. */
  private get armed(): boolean {
    return this.buildTool !== null || (this.tool !== null && this.army !== 0);
  }

  private setHover(p: Point | null) {
    this.pointer = p;
    this.showCursor();
    const id = p && this.geo ? this.goal(p) : -1;
    if (id !== this.hl.hover) {
      this.hl.hover = id;
      this.showPreview();
    } else this.showHeld();
  }

  /** What a click where the pointer is would be: for a notice, an order, or what stands there. */
  private showCursor() {
    const p = this.pointer;
    const hit = p ? this.renderer.hit(p) : null;
    const own = hit && "division" in hit && this.store.division(hit.division)?.own;
    const { left, top } = this.canvas.getBoundingClientRect();
    const notice = this.toasts.point(p ? left + p.x : -1, p ? top + p.y : -1);
    this.canvas.style.cursor = notice ? "pointer"
      : this.armed
        ? "crosshair"
        : own || (hit && (this.store.whole || "overflow" in hit || ("stack" in hit && hit.own)))
          ? "pointer"
          : this.selected.size > 0 && p && this.geo && this.goal(p) >= 0
            ? "crosshair"
            : "";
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

  /**
   * Whether the last change is on screen: no frame is waiting to be drawn, for tests. While a match
   * runs on a map that takes longer than a tick to draw, a newer view is always waiting: then wait
   * for {@link drawings} instead.
   */
  get drawn(): boolean {
    return this.frame === 0 && this.resting === null && !this.again && !this.settle;
  }

  /** How many drawings are over, for tests. */
  get drawings(): number {
    return this.finished;
  }

  /** Draws the last state in the next frame, or after the rest a slow drawing asks for. */
  requestDraw() {
    if (this.drawnAt) this.again = true;
    if (this.frame || this.resting || this.drawnAt) return;
    const rest = this.calm - performance.now();
    if (rest > 0) {
      this.resting = setTimeout(() => {
        this.resting = null;
        this.requestDraw();
      }, rest);
      return;
    }
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.draw();
    });
  }

  /**
   * The page is free again after a drawing. After a slow one while the match runs, it rests as long
   * as the drawing took. Then it draws what changed meanwhile.
   */
  private freed() {
    const end = performance.now();
    const busy = end - this.drawnAt;
    note(this.session.measured.draws, busy);
    metered()?.painted(busy);
    this.finished++;
    // While paused no view comes: the page is the player's alone.
    const running = this.store.status ? !this.store.status.paused : false;
    this.calm = busy > REST_FROM_MS && running ? end + busy : 0;
    this.drawnAt = 0;
    if (!this.again) return;
    this.again = false;
    this.requestDraw();
  }

  /** Times of the staff and of drawing, and the marches refused, for measurements (see {@link Measured}). */
  get measured(): Measured {
    return this.session.measured;
  }

  private draw() {
    const start = performance.now();
    const hurry = start < this.zooming;
    this.hl.loose = this.listed[0] === 0;
    this.seen = { x: this.cam.x, y: this.cam.y, scale: this.cam.scale };
    if (this.box) this.setBox(this.box);
    const animating = timed("draw", () => this.renderer.draw(this.store, this.cam, this.hl, start, hurry));
    metered()?.drawn(this.store.tick);
    if (hurry && !this.settle) {
      this.settle = setTimeout(() => {
        this.settle = null;
        this.requestDraw();
      }, this.zooming - start);
    }
    // A drawing out of turn (on a resize) adds to the one whose message is still to come.
    if (!this.drawnAt) {
      this.drawnAt = start;
      this.painted.port2.postMessage(null);
    }
    // Battles blink; a slow timer is enough and costs nothing when there are none.
    if (animating && !this.blink && !this.replay) {
      this.blink = setTimeout(() => {
        this.blink = null;
        this.requestDraw();
      }, 150);
    }
  }

  destroy() {
    this.session.stop();
    this.armyBar.dropDrag();
    this.replay?.close();
    for (const f of this.cleanup) f();
    if (this.frame) cancelAnimationFrame(this.frame);
    if (this.resting) clearTimeout(this.resting);
    if (this.panelsDue) clearTimeout(this.panelsDue);
    if (this.blink) clearTimeout(this.blink);
    if (this.settle) clearTimeout(this.settle);
    if (this.telling) clearTimeout(this.telling);
    clearTimeout(this.asking);
    this.root.remove();
    const w = window as unknown as { sandtable?: unknown };
    if (w.sandtable === this) delete w.sandtable;
  }
}
