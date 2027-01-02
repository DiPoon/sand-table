// The page's side of the connection to the server: Protobuf encoding, and a Session that shows
// what the server says and passes on what the player orders. The connection itself, the join
// handshake and reconnection are the line's (line.ts), which runs in the thread of the staff:
// every message passes the staff there, which turns the player's plan into marches; then it is
// applied here to a Store together with the plan that fits it. See docs/protocol.md.

import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { BinaryReader, WireType } from "@bufbuild/protobuf/wire";
import {
  ClientMessageSchema,
  type CommandResult,
  CommandSchema,
  DeltaSchema,
  type Error as ServerError,
  ServerMessageSchema,
  type ServerMessage,
  type Welcome,
  CommandResultSchema,
  CommandStatus,
  ErrorCode,
  MatchPhase,
  RejectReason,
} from "./gen/sandtable/v1/sandtable_pb";
import { StaffOrderSchema, type StaffPlan } from "./gen/sandtable/v1/staff_pb";
import { PlanReader } from "./plan-reader";
import { type Decided, Line, type LinePort, type Seen, type StaffNews, type Told } from "./line";
import { reshapes } from "./ops";
import { staffLoader } from "./staff";
import { StaffDesk } from "./staff-desk";
import { StaffThread } from "./staff-link";
import { metered, timed } from "./perf";
import type { Store } from "./store";

export const PROTOCOL_VERSION = 26;
export const RETRY_MS = 2000;

/** The oneof of ClientMessage, e.g. {case: "setPause", value: {paused: true}}. */
export type ClientMsg = NonNullable<MessageInitShape<typeof ClientMessageSchema>["msg"]>;

/** The oneof of Command, e.g. {case: "haltDivision", value: {divisionId: 1}}. */
export type CommandCmd = NonNullable<MessageInitShape<typeof CommandSchema>["cmd"]>;

/** The oneof of StaffOrder, e.g. {case: "startOperations", value: {armyId: 1}}. */
export type StaffCmd = NonNullable<MessageInitShape<typeof StaffOrderSchema>["order"]>;

/**
 * What a measurement reads from outside, as `window.sandtable.measured`: how long the staff took
 * over each view, from its coming in to what it gave being sent; how long each view took from
 * coming in to being in the store of the page; how long each drawing of the map kept the page busy,
 * painting included; and how many marches and halts the staff sent and how many of them were
 * refused, by reason. Only the last `MEASURED` times are kept.
 */
export interface Measured {
  answers: number[];
  shown: number[];
  draws: number[];
  marches: number;
  refused: Record<string, number>;
}

const MEASURED = 1000;

/** Adds a time to one of the lists of {@link Measured}. */
export function note(times: number[], ms: number) {
  times.push(ms);
  if (times.length > MEASURED) times.splice(0, times.length - MEASURED);
}

/** `matchKey`: the match it is said about. The server takes nothing about another, and only a hello without. */
export function encodeClient(msg: ClientMsg, matchKey = ""): Uint8Array<ArrayBuffer> {
  // toBinary always allocates a fresh ArrayBuffer.
  return toBinary(ClientMessageSchema, create(ClientMessageSchema, { msg, matchKey })) as Uint8Array<ArrayBuffer>;
}

export function decodeServer(data: ArrayBuffer | Uint8Array): ServerMessage {
  return fromBinary(ServerMessageSchema, data instanceof Uint8Array ? data : new Uint8Array(data));
}

/** The number of `Delta delta` in ServerMessage, and of `uint64 tick` in Delta. */
const DELTA = ServerMessageSchema.field.delta.number;
const TICK = DeltaSchema.field.tick.number;

/**
 * The tick of a Delta, read without the rest: late in a large match that is 150 KB with every tick.
 * Null for any other message, and for one that does not begin with its tick or is cut short: those are to be decoded.
 */
export function deltaTick(data: Uint8Array): number | null {
  try {
    const reader = new BinaryReader(data);
    const [message, wire] = reader.tag();
    if (message !== DELTA || wire !== WireType.LengthDelimited) return null;
    const length = reader.uint32();
    if (reader.pos + length !== data.length) return null;
    const [field, type] = reader.tag();
    return field === TICK && type === WireType.Varint ? Number(reader.uint64()) : null;
  } catch {
    return null; // it ends in the middle of a number
  }
}

/** URL of the WebSocket endpoint on the server that served the page. */
export function defaultURL(loc: { protocol: string; host: string } = location): string {
  return `${loc.protocol === "https:" ? "wss" : "ws"}://${loc.host}/ws`;
}

export interface JoinInfo {
  matchId: string;
  faction: string; // faction key
  playerName: string;
  /** Ask whoever leads the nation already to lead it together. */
  beside?: boolean;
  /** Who is asked, by name, for the screen to say so. None if it may be any of several. */
  askedOf?: string;
  /** The map to open the match on, for one who opens it. The server takes them in nowhere else while it is another one. */
  scenario?: string;
  /** Look for an opponent: the server picks the map and the nation. */
  versus?: boolean;
  /** An opponent was being looked for in that seat when the server was last heard of. */
  sought?: boolean;
}

/** What tells a second try of this page from a rival, before the server has given it a token. */
const madeUp = () => [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");

/**
 * The way back in after `w`: to the faction it seated us in. The map is the room's by now. The nation is another one than we joined when the player moved in the
 * lobby, or when the host picked a map without ours.
 */
export const seatedAs = (join: JoinInfo, w: Welcome): JoinInfo =>
  ({ matchId: join.matchId, playerName: join.playerName, faction: w.static?.factions[w.factionId - 1]?.key ?? join.faction });

/** What survives a page reload: who we joined as and the token that proves it. */
export interface SavedSession extends JoinInfo {
  token: string;
}

export interface SessionStorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const STORAGE_KEY = "sandtable.session";

export function loadSession(storage: SessionStorageLike): SavedSession | null {
  try {
    const raw = storage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const s = JSON.parse(raw) as Partial<SavedSession>;
    if (typeof s.matchId !== "string" || typeof s.faction !== "string" || typeof s.playerName !== "string") return null;
    return {
      matchId: s.matchId, faction: s.faction, playerName: s.playerName, token: s.token ?? "", ...(s.sought && { sought: true }),
      ...(s.beside === true && { beside: true }), ...(typeof s.askedOf === "string" && { askedOf: s.askedOf }),
    };
  } catch {
    return null;
  }
}

export function saveSession(storage: SessionStorageLike, s: SavedSession) {
  storage.setItem(STORAGE_KEY, JSON.stringify(s));
}

export function clearSession(storage: SessionStorageLike) {
  storage.removeItem(STORAGE_KEY);
}

const DECIDED_KEY = "sandtable.decided";

/** What the line had this tab remember of the player's last decision. */
function loadDecided(storage: SessionStorageLike): Decided | null {
  try {
    const d = JSON.parse(storage.getItem(DECIDED_KEY) ?? "null") as Partial<Decided> | null;
    return typeof d?.key === "string" && typeof d.serial === "number" ? { key: d.key, serial: d.serial } : null;
  } catch {
    return null;
  }
}

export type ConnState = "connecting" | "open" | "closed";

export interface SessionEvents {
  /** Connection state changed, or `asking` or `letIn` did. "closed" also when the server was silent for too long. */
  state?(s: ConnState): void;
  commandResult?(r: CommandResult): void;
  /** A non-fatal error; the connection stays open. */
  error?(e: ServerError): void;
  /** Something about the staff or the plan that the player has to know. */
  staff?(what: StaffNews, count?: number): void;
  /** The page could not keep up with the views, and joins again. */
  behind?(): void;
  /** The server refused us for good (faction taken, unknown match, ...). The session has stopped. */
  fatal?(e: ServerError): void;
  /** Every decoded message, after the store applied it. */
  message?(m: ServerMessage): void;
}

/**
 * A page this far behind the views (it gets to one this long after the line posted it), that is as
 * far behind again once it has put all that was waiting in the store, joins again to start from a
 * snapshot: as the server cut off a page that did not keep up when the page read the socket itself.
 * A page that only stood still for a while catches up at once, and goes on: to join again costs a
 * whole snapshot, and the room waits only a moment for its last player to come back. Each time the page joins again, it
 * waits twice as long before the next, up to `BEHIND_MAX_MS`: a page that cannot keep up at all
 * should not keep the line joining again.
 */
export const BEHIND_MS = 5000;
const BEHIND_MAX_MS = 80_000;

/**
 * How long a session that stops waits to hear that its connection is closed. With much ordered just
 * before, or on a busy machine, that takes a second or two: asked then, the server may still count
 * the player in. Only a server or a thread that is gone uses all of it.
 */
export const STOP_MS = 5000;

/** Makes the line of a session, telling the session what happens on it. */
export type LineMaker = (tell: (told: Told) => void) => LinePort;

/**
 * The line in the thread of the staff, as the browser has it. Should that thread not start, the
 * line runs in the page, with the staff loaded here.
 *
 * The line comes with the page, and is not fetched when it is needed. A page that was open before the server
 * was built again finds none of its other files there, the thread's among them. It can still say hello, and
 * hears that the versions differ.
 */
export const threaded: LineMaker = (tell) =>
  new StaffThread(tell, async (tell) =>
    // Told later, as from the thread: an order's number is known before what became of it.
    new Line(new StaffDesk(staffLoader()), (told) => queueMicrotask(() => tell(told))));

/**
 * One player's session as the page has it: shows every message the line tells, together with the
 * plan that fits it, and passes on what the player sends and orders.
 */
export class Session {
  private readonly line: LinePort;
  private stopped = false;
  /** Set by stop(): kept when the connection is closed. */
  private stopping: Promise<void> | null = null;
  /** Set by stop(): called when the line says that the connection is closed. */
  private closed = () => {};
  private fatalError: ServerError | null = null;
  private seq = 0;
  private readonly plans = new PlanReader();
  /** Whether the socket is open: commands can go, though the match may not be joined yet. */
  private wired = false;
  private staffBroken = false;
  /** Orders, commands and the like that found no match joined on the line. */
  private readonly lost = new Set<number>();
  /** Views of connections before this one are of no use: the page fell behind and joins again. */
  private skipBelow = 0;
  /** How far behind the views the page may fall before it joins again. */
  private behindMs = BEHIND_MS;
  /** When the page found itself too far behind: the views posted before this are what was waiting. 0 while it keeps up. */
  private foundBehind = 0;
  /** When the page was done with the last view. One posted later found nothing waiting. */
  private doneAt = 0;
  /** The connection of the last message. */
  private generation = 0;
  /**
   * The connection and the match whose view the page shows, null from a welcome to its snapshot: until then the old view stays
   * drawn, and what the player does is about that one.
   */
  private seen: Seen | null = null;
  readonly measured: Measured = { answers: [], shown: [], draws: [], marches: 0, refused: {} };
  state: ConnState = "closed";
  /** Whether the server waits for who leads the nation to let us in: on first joining, and after it has forgotten us. */
  asking = false;
  /** They let us in, and the match is yet to show. */
  letIn = false;

  constructor(
    private readonly store: Store,
    private join: JoinInfo,
    private readonly opts: {
      url: string;
      storage: SessionStorageLike;
      retryMs?: number;
      line?: LineMaker;
    },
    private readonly events: SessionEvents = {},
  ) {
    this.line = (opts.line ?? threaded)((told) => this.told(told));
  }

  start() {
    this.stopped = false;
    this.stopping = null;
    const { url, retryMs, storage } = this.opts;
    this.line.start({ url, join: this.join, token: this.token(), decided: loadDecided(storage), retryMs });
  }

  /** The page is going, or may be: what the line holds back goes to the server. */
  leave() {
    this.line.leave();
  }

  /**
   * Closes the connection and stops reconnecting. The promise is kept once the connection is closed,
   * which the server does after it has freed the faction, or after `STOP_MS` should that not be heard.
   * The line is told once: leaving stops the session, and so does the screen as it goes.
   */
  stop(): Promise<void> {
    if (this.stopping) return this.stopping;
    this.stopping = new Promise<void>((done) => {
      const timer = setTimeout(done, STOP_MS);
      this.closed = () => {
        clearTimeout(timer);
        done();
      };
    });
    this.stopped = true;
    this.line.stop();
    this.wired = false;
    this.setState("closed");
    return this.stopping;
  }

  /**
   * Sends what the player does to the match: pause, speed, start. Returns false when it cannot go, as an order cannot. If the
   * line finds that later, it is refused as a command is.
   */
  send(msg: ClientMsg): boolean {
    return this.post(msg, ++this.seq);
  }

  /** Sends a message of the player, numbered. If the line finds it cannot send it after all, it is refused. */
  private post(msg: ClientMsg, seq: number): boolean {
    if (!this.wired || this.stopped) return false;
    // The map may be picked again before the page has the one picked last, and between a welcome and its snapshot: it is
    // about no match in particular, and the last pick is to stand.
    const seen = msg.case === "setScenario" ? null : this.seen;
    if (!seen && msg.case !== "setScenario") return false;
    this.line.send(encodeClient(msg, seen?.match), seq, seen);
    return true;
  }

  /** Whether the staff takes orders now: the match is joined, and its view is what the page shows. */
  get ready(): boolean {
    return this.state === "open" && this.seen !== null && !this.staffBroken;
  }

  /** Whether an order or command of that number was refused because the connection had gone when it came to be sent. */
  unsent(seq: number): boolean {
    return this.lost.has(seq);
  }

  /** Gives the staff an order to a division. Returns its number, or 0 without a connection. */
  move(division: number, destination: number, append = false): number {
    return this.order({ case: "moveDivision", value: { divisionId: division, destination, append } });
  }

  /** Whether the match goes on without a staff: the plan cannot change until the page is reloaded. */
  get staffDown(): boolean {
    return this.staffBroken;
  }

  /**
   * Says of a corps in a command when it was founded, as the page shows it: its number may be another's by the time the
   * server hears of it.
   */
  private dated<T extends StaffCmd | CommandCmd>(cmd: T): T {
    if (cmd.case !== "assignDivisions" && cmd.case !== "dissolveCorps" && cmd.case !== "raise" && cmd.case !== "setCommander") return cmd;
    const armyId = cmd.value.armyId ?? 0;
    const founded = armyId ? this.store.army(armyId)?.founded : undefined;
    return founded ? { ...cmd, value: { ...cmd.value, armyFounded: BigInt(founded) } } : cmd;
  }

  /**
   * Gives the staff an order of the player, a change of the plan. Returns its number, or 0 without
   * a connection or a staff. What became of it comes as a commandResult, like that of a command.
   */
  order(order: StaffCmd): number {
    const { seen } = this;
    if (!this.ready || !seen) return 0;
    const seq = ++this.seq;
    const closed = this.orderless();
    if (closed) {
      queueMicrotask(() => this.given(seq, CommandStatus.REJECTED, closed));
      return seq;
    }
    const bytes = toBinary(StaffOrderSchema, create(StaffOrderSchema, { order: this.dated(order) }));
    this.line.order(seq, bytes, reshapes(order.case), seen);
    return seq;
  }

  private given(clientSeq: number, status: CommandStatus, reason = RejectReason.UNSPECIFIED) {
    this.events.commandResult?.(create(CommandResultSchema, { clientSeq, status, reason }));
  }

  /** Why the player cannot order anything now, as the server would say it. */
  private orderless(): RejectReason {
    const { status, factionId } = this.store;
    if (status?.phase === MatchPhase.LOBBY) return RejectReason.MATCH_NOT_STARTED;
    const out = status?.phase === MatchPhase.ENDED || status?.defeats.some((d) => d.factionId === factionId);
    return out ? RejectReason.MATCH_OVER : RejectReason.UNSPECIFIED;
  }

  /** Sends one command with the next client_seq. Returns the seq, or 0 if not sent. */
  command(cmd: CommandCmd, seq = ++this.seq): number {
    return this.post({ case: "command", value: { clientSeq: seq, cmd: this.dated(cmd) } }, seq) ? seq : 0;
  }

  /** What the line tells, in the order it happened there. */
  private told(t: Told) {
    if (this.stopped) {
      if (t.kind === "stopped") this.closed();
      return;
    }
    switch (t.kind) {
      case "state":
        this.wired = t.state === "open" || t.wired;
        this.setState(t.state, false);
        break;
      case "asking":
        this.setState(this.state, true);
        break;
      case "letIn":
        if (this.state !== "open") this.setState(this.state, false, true);
        break;
      case "message": {
        if (t.answered !== undefined) note(this.measured.answers, t.answered);
        this.measured.marches = t.marches;
        this.measured.refused = t.refused;
        // What is not a view is passed on still: a refusal to tell, the last error before the end.
        if (t.view && t.generation < this.skipBelow) break;
        this.generation = t.generation;
        const [message, plan] = timed("decode", () => [decodeServer(t.message), t.plan && this.plans.read(t.plan)] as const);
        timed("store", () => this.handle(message, plan));
        if (message.msg.case === "delta") metered()?.viewed(this.store.tick, t.at, t.answered ?? 0, t.posted);
        else metered()?.aside(message.msg.case !== "commandResult");
        if (!t.view) break;
        note(this.measured.shown, clock() - t.at);
        this.keepUp(t.posted, t.generation);
        break;
      }
      case "unsent":
        this.lost.add(t.seq);
        this.given(t.seq, CommandStatus.REJECTED);
        break;
      case "ordered":
        // A change of corps is done when the server has applied it. The rest is done with the plan.
        for (const { seq, refusal } of t.orders) {
          if (refusal !== undefined) this.given(seq, CommandStatus.REJECTED, refusal);
          else if (!t.posts) this.given(seq, CommandStatus.ACCEPTED);
        }
        if (t.plan) this.store.planned(this.plans.read(t.plan));
        metered()?.aside(false);
        break;
      case "staff":
        if (t.what === "broken" || t.what === "unstarted") this.staffBroken = true;
        this.events.staff?.(t.what, t.count);
        break;
      case "decided":
        this.opts.storage.setItem(DECIDED_KEY, JSON.stringify(t.decided));
        break;
      case "fatal":
        this.stopped = true;
        // On another map the seat may be there still, in the nation a partner was moved to: the token is the way back.
        // Not so after a search for an opponent that was given up.
        if (this.fatalError?.code !== ErrorCode.UNKNOWN_FACTION || this.join.sought) clearSession(this.opts.storage);
        if (this.fatalError) this.events.fatal?.(this.fatalError);
        break;
    }
  }

  /** Joins again if the page is too far behind the views, and still is after it worked off what was waiting. */
  private keepUp(posted: number, generation: number) {
    const now = clock();
    const caughtUp = posted > this.doneAt; // before this one: what made it late came since
    this.doneAt = now;
    if (now - posted <= this.behindMs) {
      this.foundBehind = 0;
    } else if (!this.foundBehind || caughtUp) {
      this.foundBehind = now;
    } else if (posted >= this.foundBehind && !this.stopped) {
      console.warn(`the page is ${Math.round(now - posted)} ms behind the views: joining again`);
      this.skipBelow = generation + 1;
      this.behindMs = Math.min(this.behindMs * 2, BEHIND_MAX_MS);
      this.line.reconnect(generation);
      this.events.behind?.();
    }
  }

  private handle(m: ServerMessage, plan?: StaffPlan) {
    const s = this.store;
    switch (m.msg.case) {
      case "welcome":
        this.seen = null;
        s.welcome(m.msg.value);
        this.join = seatedAs(this.join, m.msg.value);
        this.join.sought = s.status?.searchLeft !== undefined;
        saveSession(this.opts.storage, { ...this.join, token: m.msg.value.sessionToken });
        break;
      case "snapshot":
        this.seen = { generation: this.generation, match: s.matchKey };
        s.snapshot(m.msg.value, plan);
        break;
      case "delta":
        if (!s.delta(m.msg.value, plan)) {
          console.warn(`delta for tick ${m.msg.value.tick} after tick ${s.tick}: reconnecting`);
          this.line.reconnect(this.generation);
          return;
        }
        break;
      case "matchStatus":
        s.setStatus(m.msg.value);
        if (this.join.sought && s.status?.searchLeft === undefined) {
          this.join.sought = false;
          saveSession(this.opts.storage, { ...this.join, token: s.token });
        }
        break;
      case "commandResult":
        if (plan) s.planned(plan); // of a corps that is not dissolved after all
        this.events.commandResult?.(m.msg.value);
        break;
      case "charges": {
        s.setCharges(m.msg.value);
        if (plan && s.settled) s.planned(plan);
        // Should the token be of no use when this tab comes back, as after a new start of the server, the other may have come first.
        const saved = loadSession(this.opts.storage);
        const others = m.msg.value.seats.filter((p) => p.seat !== s.seat);
        const beside = others.length > 0, askedOf = others.length === 1 ? others[0].name : undefined; // which of several is not known by then
        if (saved && (beside !== !!saved.beside || askedOf !== saved.askedOf)) saveSession(this.opts.storage, { ...saved, beside, askedOf });
        break;
      }
      case "partnerPlans":
        if (plan && s.settled) s.planned(plan);
        break;
      case "joinRequests":
        s.setRequests(m.msg.value);
        break;
      case "error":
        if (m.msg.value.fatal) this.fatalError = m.msg.value; // the line stops next
        else this.events.error?.(m.msg.value);
        break;
    }
    this.events.message?.(m);
  }

  private setState(s: ConnState, asking = false, letIn = false) {
    if (this.state === s && this.asking === asking && this.letIn === letIn) return;
    this.state = s;
    this.asking = asking;
    this.letIn = letIn;
    this.events.state?.(s);
  }

  /** Of no use for another nation than it was given for, unless the seat was moved there with a partner. */
  private token(): string {
    if (this.join.versus) return madeUp();
    const saved = loadSession(this.opts.storage);
    return saved?.matchId === this.join.matchId ? saved.token : "";
  }
}

/** The wall clock in ms, the same in the page and in a worker. */
export const clock = () => performance.timeOrigin + performance.now();
