// The connection to the server together with the staff that answers it (docs/operations.md
// section 8). In the browser it runs in the thread of the staff (staff-worker.ts): a view comes in,
// the staff answers it, and its marches go out, without waiting for the page however long the page
// takes to draw. The page (net.ts) is told every message to show, with the plan that fits it.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  MatchPhase,
  type MatchStatus,
  ClientMessageSchema,
  type Command,
  CommandSchema,
  type CommandResult,
  CommandStatus,
  ErrorCode,
  type Error as ServerError,
  RejectReason,
  type ServerMessage,
} from "./gen/sandtable/v1/sandtable_pb";
import { CancelledWorksSchema, CancelStage, DroppedCommandSchema, StaffCommandsSchema, type StaffOrder, StaffOrderSchema } from "./gen/sandtable/v1/staff_pb";
import {
  type ClientMsg, clock, type CommandCmd, type ConnState, decodeServer, deltaTick, encodeClient, type JoinInfo, PROTOCOL_VERSION, RETRY_MS, seatedAs,
} from "./net";
import { reshapes } from "./ops";
import type { Answer, Request } from "./staff-desk";
import type { StaffPort } from "./staff-link";

/** What the line reads of a message. Of a delta that is the tick: the staff and the page decode it, each for itself. */
type Read = Exclude<ServerMessage["msg"], { case: "delta" }> | { case: "delta"; value: { tick: bigint | number } };

/** How the page starts a line. */
export interface Begin {
  url: string;
  join: JoinInfo;
  /** The session token to rejoin with, "" for none. */
  token: string;
  /** The last decision of the player that the page knows of: whether the server has it shows when the match is joined. */
  decided: Decided | null;
  retryMs?: number;
}

/**
 * How many decisions the player has made in a match. The plans that the server keeps say how many are in them: fewer, and
 * the last ones never got there.
 */
export interface Decided {
  /** The match and the faction. */
  key: string;
  serial: number;
}

/**
 * What the page shows: the match of its last snapshot, and the connection that brought it. The next match opens on the same
 * connection, and a page that is behind still shows the last one then.
 */
export interface Seen {
  generation: number;
  match: string;
}

/** A StaffOrder of the player, and the page's number for it. */
export type Numbered = [seq: number, order: Uint8Array];

/** What the page asks of a line. */
export interface LinePort {
  start(begin: Begin): void;
  /**
   * A StaffOrder of the player, numbered by the page. `posts`: a change of corps, done when the server has applied it.
   * `seen` is what the player saw. For another connection or another match it is not taken: much may have changed.
   */
  order(seq: number, order: Uint8Array, posts: boolean, seen: Seen): void;
  /** StaffOrders that the player gave at one go, such as a move of each division picked. None of them `posts`. */
  orders(orders: Numbered[], seen: Seen): void;
  /**
   * A ClientMessage of the player to send as it is, numbered by the page like an order. If it cannot go, or the connection
   * or the match that the player saw is gone, the page is told.
   */
  send(message: Uint8Array<ArrayBuffer>, seq: number, seen: Seen | null): void;
  /** The page could not follow the views of connection `generation`: join again, unless that one is gone already. */
  reconnect(generation: number): void;
  /** The page is going: what waits to be kept goes now, and the marches the staff holds back. It may be too late for them to arrive. */
  leave(): void;
  /** Closes the connection for good, after what `leave` sends. The page is told "stopped" once it is closed. */
  stop(): void;
}

/** What a line tells the page, in the order it happened. */
export type Told =
  /**
   * The state of the connection: "open" once the match is joined. `wired`: the socket is open, and a command can go.
   */
  | { kind: "state"; state: ConnState; wired: boolean; generation: number }
  /** The server is there, and holds this connection open until who leads the nation answers whether they let us in. */
  | { kind: "asking" }
  /** They let us in. The match shows once the staff has loaded: on a slow connection that is a while yet. */
  | { kind: "letIn" }
  /**
   * A message of the server for the page: any but the results of the staff's own marches. With a
   * view, the plan the staff made of it. `at` is when it came in (ms since the epoch), `answered`
   * how long the staff took over it, until what it gave was sent. Then the counts of the marches.
   */
  | {
      kind: "message";
      /** The connection it came on: one more with each connection. */
      generation: number;
      /** A welcome, snapshot or delta: what the page builds its view of the match from. */
      view: boolean;
      message: Uint8Array;
      plan?: Uint8Array;
      at: number;
      /** When it was posted to the page (ms since the epoch): from then on the wait is the page's. */
      posted: number;
      answered?: number;
      marches: number;
      refused: Record<string, number>;
    }
  /**
   * What became of an order of the player, or of those given at one go: refused (`refusal`, 0 when the staff failed on it)
   * or taken, and the plan. A change of corps that was taken (`posts`) went to the server by the same number.
   */
  | { kind: "ordered"; orders: { seq: number; refusal?: number }[]; posts: boolean; plan?: Uint8Array }
  /**
   * An order of the player that came when no match was joined, or a command or the like that came when
   * the socket was not open, or either for the view of a connection or a match gone: nothing of it went out.
   */
  | { kind: "unsent"; seq: number }
  /** Something about the staff or the plan that the player has to know. */
  | { kind: "staff"; what: StaffNews; count?: number }
  /** The page is to remember this over a reload: {@link Begin.decided}. */
  | { kind: "decided"; decided: Decided }
  /** The server refused us for good: the error it sent last says why. The line has stopped. */
  | { kind: "fatal" }
  /**
   * The page stopped the line, and its connection is closed: the server has let the player go. The last thing told.
   * A server that does not answer keeps it back until the browser gives the connection up.
   */
  | { kind: "stopped" };

/**
 * - broken: the staff stopped for good.
 * - unstarted: it could not even start.
 * - inpage: its thread did not start, so it runs in the page's: all works, but the page stands still while the staff thinks.
 * - forgotten: it could not read the plans the server kept, and starts from none.
 * - undone: the last decisions of the player never got to the server.
 * - short: `count` divisions sent somewhere do not get there: they go only as far as the server has their way, if it has any.
 * - oversized: the plans are too large for the server to keep.
 * - unheard: `count` commands of the player may not have been applied. The connection went before the server answered, or it took
 *   them and was shut down before their tick.
 */
export type StaffNews = "broken" | "unstarted" | "inpage" | "forgotten" | "undone" | "short" | "oversized" | "unheard";

/** The plans that the server takes at most, in bytes. */
export const MOST_KEPT = 256 << 10;
/** Plans in which only the ground changed, and nothing the player or the staff decided, are kept this often while the match runs. */
const KEEP_MS = 1000;

/**
 * The server says that it is there once a second. After this long without a word it is gone, though the socket does not know:
 * the network went, or it is asleep.
 */
const SILENT_MS = 5000;
const LISTEN_MS = 1000;
/**
 * A new connection has this long for its welcome, twice as long each time that was too short: without a network nothing else
 * would end the wait. Then a snapshot has WELCOMED_MS, as it may be large.
 */
const JOIN_MS = 20_000;
const LONGEST_JOIN_MS = 160_000;
const WELCOMED_MS = 180_000;

/**
 * How long a first join is tried again although the faction is taken, once a Hello went without an answer: the server may have
 * seated us on that connection, and holds the seat until it gives the connection up, after 50 s of silence.
 */
const DOUBT_MS = 60_000;

/** Why a march of the staff may be refused in the normal run of things: its division broke, died, walked on, or the match ended. */
const EXPECTED = new Set([
  RejectReason.DIVISION_RETREATING, RejectReason.NOT_YOUR_DIVISION, RejectReason.MATCH_OVER,
  RejectReason.INVALID_ROUTE, // it came late and the division had walked on: the staff gives it again from where it is
  // Works of the production list: the province or the hub was lost, the work was done or cancelled, or
  // the player ordered the same or filled the list of works meanwhile. The staff looks again.
  RejectReason.INVALID_SITE, RejectReason.NO_HUB, RejectReason.UNKNOWN_WORK, RejectReason.MAX_LEVEL, RejectReason.WORKS_FULL,
  RejectReason.UNKNOWN_SEND, // all of it had gone already
  RejectReason.NOT_YOUR_CHARGE, // it went to another who leads the nation meanwhile
  RejectReason.MATCH_NOT_STARTED, // the staff supplies from the first view on, also in the lobby
]);

// Fatal errors after which joining again with the same Hello makes sense.
const RETRYABLE = new Set([ErrorCode.SLOW_CONSUMER, ErrorCode.SERVER_SHUTDOWN]);

/** The provinces and edges a command builds on, or tears down. */
function sites(cmd: Command["cmd"]): string[] {
  if (cmd.case === "build" || cmd.case === "demolish") return cmd.value.provinces.map((p) => `${cmd.value.facility}:${p}`);
  if (cmd.case !== "buildRail" && cmd.case !== "demolishRail") return [];
  const { route } = cmd.value;
  return route.slice(1).map((b, i) => `rail:${Math.min(route[i], b)}:${Math.max(route[i], b)}`);
}

/** Whether the production list ordered this, and not the player. */
const listed = (cmd: Command["cmd"]) => (cmd.case === "build" || cmd.case === "buildRail") && cmd.value.byList !== undefined;

/** A staff that fails again so soon after a new start will not do better the next time. */
const STAFF_TRIAL_MS = 10_000;

/** The line numbers its own commands from here: the page numbers those of the player from 1. */
export const LINE_SEQ = 2 ** 31;

/**
 * One player's connection: keeps it open, rejoins with the session token after any disconnect, and
 * reconnects when a delta skips a tick. Every message passes the staff first, and what the staff
 * gives for it goes to the server at once. Views of the whole map are kept from it.
 */
export class Line implements LinePort {
  private ws: WebSocket | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = true;
  private fatalError: ServerError | null = null;
  private begin: Begin | null = null;
  private token = "";
  /** A Hello went out, and nothing has come of it yet. */
  private asked = false;
  /** The server let us in on this connection. */
  private seated = false;
  /** Who leads the nation has to let us in: we are new to it, or the server says that it waits for them. */
  private asks = false;
  /** Until then the one who took the faction may be ourselves ({@link DOUBT_MS}). */
  private doubtUntil = -Infinity;
  private seq = LINE_SEQ;
  /** When the staff last failed. */
  private staffFailed = -Infinity;
  private staffBroken = false;
  /** The last time it failed it had not even started. */
  private neverStarted = false;
  /**
   * Marches and halts of the staff whose results are still to come, with the tick they were to be
   * applied in, -1 until accepted, and what they are. Nobody asked for them one by one.
   */
  private readonly quiet = new Map<number, { applied: number; what: string }>();
  /** The marches, halts and changes of corps of the staff that the server has yet to answer, each with its number among those: the staff counts them as well. */
  private readonly numbers = new Map<number, number>();
  /** How many of those the staff has given since the last welcome. */
  private numbered = 0;
  /** Those that the server has answered since the staff last got a message. */
  private heard: number[] = [];
  /** What the staff ordered that does not come, since it last got a message: it would take the player's own for it later. */
  private dropped: Uint8Array[] = [];
  /** The tick of the last view handed to the staff, -1 before a snapshot. */
  private fed = -1;
  /** The server keeps no plans of this match yet, so the next snapshot begins them: the first time in it, not a return to it. */
  private begins = false;
  /** Whether the player builds, raises and supplies, and not another who leads the nation with them. */
  private builds = true;
  private seat = 0;
  /** Ask to be let in beside who leads the nation already: who did so once is to get back as well when the server has forgotten them. */
  private beside = false;
  /**
   * The views are the whole map (Snapshot.whole): only opponents are left in the match. The staff sees no more than its own
   * faction does, so from here on nothing gets to it, and nothing that it still gives goes out.
   */
  private whole = false;
  /** The match has not started: the server takes no sends. */
  private lobby = false;
  /** The match stands still: paused, not started or over. */
  private still = false;
  /** Begun and not over, also while it is paused. */
  private running = false;
  /** The match being played, as the last welcome named it. */
  private match = "";
  /** That match and the faction. */
  private key = "";
  /** The last decision of the player. */
  private decided: Decided | null = null;
  /** The number of the last decision in the plans that went to the server. */
  private kept = 0;
  /** Decisions that the staff has yet to answer. */
  private readonly undecided = new Set<number>();
  /**
   * Decisions whose loss needs no word of its own: they changed nothing, or they went to the server as a command as well, and
   * what became of that is told ("unsent", "unheard").
   */
  private readonly excused = new Set<number>();
  /** Plans to keep in which only the ground changed, and when they go. */
  private later: { send: () => void; timer: ReturnType<typeof setTimeout> } | null = null;
  /** When plans last went to the server. */
  private keptAt = -Infinity;
  private oversized = false;
  /** Looks whether the server still speaks, from the first snapshot of a connection on: that may take long to come. */
  private listening: ReturnType<typeof setInterval> | null = null;
  /** When the server last said something. */
  private heardAt = 0;
  /** Ends a connection that brings no match. */
  private joining: ReturnType<typeof setTimeout> | null = null;
  private joinMs = JOIN_MS;
  private marches = 0;
  private readonly refused: Record<string, number> = {};
  private state: ConnState = "closed";
  /** The number of the connection, one more with each. */
  private generation = 0;

  constructor(
    private readonly staff: StaffPort,
    private readonly tell: (told: Told) => void,
    private readonly socket: (url: string) => WebSocket = (url) => new WebSocket(url),
  ) {}

  start(begin: Begin) {
    this.begin = begin;
    this.token = begin.token;
    this.decided = begin.decided;
    this.beside = !!begin.join.beside;
    this.stopped = false;
    this.connect();
  }

  stop() {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.hush();
    this.waited();
    const { ws } = this;
    // The staff answers at once, being in this thread, and what a socket was given before it is closed still goes. A staff that
    // is still loading holds nothing back.
    this.leave();
    this.dropLater();
    this.ws = null;
    this.staff.close();
    const stopped = () => this.tell({ kind: "stopped" });
    if (!ws || ws.readyState === WebSocket.CLOSED) return stopped();
    // The server closes its end after it has freed the faction. Only then is it true to ask who holds what.
    ws.onclose = stopped;
    if (ws.readyState === WebSocket.OPEN) ws.send(encodeClient({ case: "leaveMatch", value: {} }));
    ws.close(1000);
  }

  /** `seen`: null for what is said about no match in particular. */
  send(message: Uint8Array<ArrayBuffer>, seq: number, seen: Seen | null) {
    if (this.ws?.readyState !== WebSocket.OPEN || (seen && !this.current(seen))) return this.tell({ kind: "unsent", seq });
    if (!this.heed(message, seq)) this.ws.send(message);
  }

  reconnect(generation: number) {
    if (!this.stopped && generation === this.generation) this.reconnectNow();
  }

  /** Whether the page shows the match that is played on this connection now. */
  private current(seen: Seen): boolean {
    return seen.generation === this.generation && seen.match === this.match;
  }

  order(seq: number, bytes: Uint8Array, posts: boolean, seen: Seen) {
    // The page saw the match joined, but the connection went meanwhile: the order is not taken,
    // as it would not have been on the page.
    if (this.state !== "open" || !this.current(seen)) return this.tell({ kind: "unsent", seq });
    // A change of corps has to reach the server: once the socket is closing the staff is not to take it for done.
    if (posts && this.ws?.readyState !== WebSocket.OPEN) return this.tell({ kind: "unsent", seq });
    this.decide({ order: bytes }, (answer, past, serial) => {
      const refused = answer.refusal || answer.error;
      if (past) {
        if (posts && !refused) this.tell({ kind: "unsent", seq });
        return;
      }
      const { plan, unsent } = this.take(answer, posts && !refused ? seq : undefined);
      if (unsent || this.unheard.has(seq)) this.excused.add(serial);
      // The plan has it, but the server never will: the view of the next connection puts that right.
      if (unsent) return this.tell({ kind: "unsent", seq });
      this.tell({ kind: "ordered", orders: [{ seq, refusal: refused ? (answer.refusal ?? 0) : undefined }], posts, plan });
    });
  }

  orders(orders: Numbered[], seen: Seen) {
    if (this.state !== "open" || !this.current(seen)) return orders.forEach(([seq]) => this.tell({ kind: "unsent", seq }));
    // One decision: the plans to keep that come of it have all of them, or none.
    this.decide({ orders: orders.map(([, bytes]) => bytes) }, (answer, past) => {
      if (past) return;
      const { plan } = this.take(answer);
      const became = orders.map(([seq], i) => ({ seq, refusal: answer.error ? 0 : answer.refusals?.[i] || undefined }));
      this.tell({ kind: "ordered", orders: became, posts: false, plan });
    });
  }

  /** Builds, raises and sends of the staff whose results are still to come: the staff is told of those refused. */
  private readonly works = new Map<number, Command["cmd"]>();
  /** What the player builds that the staff has not seen yet: by command, the sites and the tick that applies it, -1 until accepted. */
  private readonly byHand = new Map<number, { sites: string[]; applied: number }>();

  /** Commands of the player that no view has yet, by the page's numbers, and the tick that applies them, -1 until accepted. */
  private readonly unheard = new Map<number, { cmd: Command["cmd"]; applied: number }>();
  /** Those ticks of the commands that the last welcome did not have waiting. The snapshot tells which were applied. */
  private missing: number[] = [];
  /** The works the player cancels, by command, until the server has answered. */
  private readonly cancels = new Map<number, number[]>();

  /**
   * Asks the staff about a decision of the player. It is numbered at once: should the connection or the page go before the
   * server keeps it, the next welcome shows that it is missing. `past`: this answer is about a connection or a match gone.
   * One that then goes to the server as a command, too, is to be `excused` by its number.
   */
  private decide(request: Request, done: (answer: Answer, past: boolean, serial: number) => void) {
    const { ws, key } = this;
    const serial = (this.decided?.serial ?? 0) + 1;
    this.undecided.add(serial);
    this.excused.delete(serial);
    this.remember(serial);
    this.staff.ask(request, (answer) => {
      if (this.past(ws, key)) return done(answer, true, serial);
      this.undecided.delete(serial);
      if (answer.keep) {
        this.kept = serial;
        answer.keep.decided = true;
      } else {
        this.excused.add(serial);
        this.remember(Math.max(this.kept, ...this.undecided)); // refused, it changed nothing, or the staff failed: the page is told
      }
      done(answer, false, serial);
    });
  }

  private remember(serial: number) {
    if (serial === this.decided?.serial && this.key === this.decided.key) return;
    this.decided = { key: this.key, serial };
    this.tell({ kind: "decided", decided: this.decided });
  }

  /**
   * Gives the server the plans to keep. What the player or the staff decided goes at once, the ground that the operations
   * follow once a second. In a match that stands still that goes at once, too: a player may pause and reload in one go, and
   * the staff that starts from older plans takes the ground for changed and sends the divisions anew.
   */
  private keep(plans: Uint8Array, now: boolean) {
    if (this.staffBroken) return;
    this.dropLater();
    if (plans.length > MOST_KEPT) {
      if (!this.oversized) this.tell({ kind: "staff", what: "oversized" });
      this.oversized = true;
      return;
    }
    this.oversized = false;
    const send = () => {
      this.later = null;
      this.keptAt = Date.now();
      this.sendMsg({ case: "keepPlans", value: { serial: this.kept, plans } });
    };
    const wait = this.keptAt + KEEP_MS - Date.now();
    if (now || this.still || wait <= 0) return send();
    this.later = { send, timer: setTimeout(send, wait) };
  }

  /**
   * The plans first: they tell of the marches that the staff holds back. Then those, so that the divisions do not go to their old
   * places while nobody is here. In a paused match as well: somebody else may resume it.
   */
  leave() {
    this.keepNow();
    if (!this.running || this.whole) return;
    const { ws, key } = this;
    this.staff.ask({ leaving: true }, (answer) => {
      if (!this.past(ws, key)) this.take(answer);
    });
  }

  /** What waits to be kept goes now. */
  private keepNow() {
    const { later } = this;
    this.dropLater();
    later?.send();
  }

  private follow(status: MatchStatus | undefined) {
    this.lobby = status?.phase === MatchPhase.LOBBY;
    this.running = status?.phase === MatchPhase.RUNNING;
    this.still = !this.running || !!status?.paused;
    if (this.still) this.keepNow();
  }

  private dropLater() {
    if (this.later) clearTimeout(this.later.timer);
    this.later = null;
  }

  /**
   * Remembers what the player builds, so that the production list does not order it as well, and lower. What the player
   * cancels goes out from here (true), once the staff knows of it and the server keeps that: with the work gone and
   * nobody to say that it was cancelled, it would pass for done.
   */
  private heed(message: Uint8Array<ArrayBuffer>, seq: number): boolean {
    const { msg } = fromBinary(ClientMessageSchema, message);
    const built = msg.case === "command" ? sites(msg.value.cmd) : [];
    if (built.length) this.byHand.set(seq, { sites: built, applied: -1 });
    // Who gets it goes on by the plans that the server has.
    if (msg.case === "handOver") this.keepNow();
    if (msg.case !== "command") return false;
    if (msg.value.cmd.case !== "cancelWorks") {
      this.unheard.set(seq, { cmd: msg.value.cmd, applied: -1 });
      return false;
    }
    const { cmd } = msg.value;
    const { workIds } = msg.value.cmd.value;
    const { ws } = this;
    this.decide({ order: news({ case: "cancelledWorks", value: create(CancelledWorksSchema, { workIds, stage: CancelStage.SENT }) }) }, (answer, past, serial) => {
      if (!past) this.take(answer);
      if (past || ws !== this.ws || ws?.readyState !== WebSocket.OPEN) return this.tell({ kind: "unsent", seq });
      this.excused.add(serial);
      this.cancels.set(seq, workIds);
      this.unheard.set(seq, { cmd, applied: -1 });
      ws.send(message);
    });
    return true;
  }

  /** Tells the staff what it cannot see in a view. Nobody waits for its word. */
  private inform(order: Uint8Array) {
    const { ws, key } = this;
    this.staff.ask({ order }, (answer) => {
      if (!this.past(ws, key)) this.take(answer);
    });
  }

  /**
   * Whether the connection or the match that the staff was asked in is over. It may answer late: while it loads, or on a
   * large map. What it gives then is about what was, and goes nowhere.
   */
  private past(ws: WebSocket | null, key: string): boolean {
    return ws !== this.ws || key !== this.key;
  }

  /**
   * Something the staff ordered does not come. It hears of that with the next message, as nothing it does hangs on that before
   * the next view, and each request has it write its whole plan: with thousands refused at once the views would wait for those.
   */
  private drop(cmd: Command["cmd"]) {
    this.dropped.push(dropped(cmd));
  }

  /** Sends one command with the line's next number. Returns the number, or 0 if not sent. */
  private command(cmd: CommandCmd, seq = ++this.seq): number {
    return this.sendMsg({ case: "command", value: { clientSeq: seq, cmd } }) ? seq : 0;
  }

  private sendMsg(msg: ClientMsg): boolean {
    if (this.ws?.readyState !== WebSocket.OPEN) return false;
    this.ws.send(encodeClient(msg, this.match));
    return true;
  }

  /**
   * Sends what the staff gave, and has the server keep its plans, and returns the plan to show. `posting` is the number of
   * the player's order that changed a corps: its command goes by the same number, and is `unsent` if the socket was closing.
   * It does not go with the next connection: much may have happened that nobody here saw.
   *
   * The plans go first. If the connection goes in between, a march that arrived without them would have no goal, and they
   * without it are seen to be ahead. But a change of corps goes before them: if it does not arrive, neither do plans that count
   * on it. A corps that is to be dissolved is in them as it was, until the server has dissolved it.
   */
  private take(answer: Answer, posting?: number): { plan?: Uint8Array; unsent: boolean } {
    if (this.whole) return { plan: answer.plan, unsent: posting !== undefined };
    let unsent = false;
    const { keep } = answer;
    if (keep && posting === undefined) this.keep(keep.plans, keep.decided);
    if (answer.error) this.staffFails(answer.error, !answer.unstarted);
    if (answer.forgotten) {
      console.warn("the plans the server kept are of no use:", answer.forgotten);
      this.tell({ kind: "staff", what: "forgotten" });
    }
    if (answer.short) this.tell({ kind: "staff", what: "short", count: answer.short });
    if (answer.commands) {
      for (const { cmd } of fromBinary(StaffCommandsSchema, answer.commands).commands) {
        if (reshapes(cmd.case)) {
          const seq = this.command(cmd, posting);
          const number = ++this.numbered; // counted even if the socket is closing
          if (seq) this.numbers.set(seq, number);
          if (!seq) unsent = true;
          else if (posting !== undefined) this.unheard.set(posting, { cmd, applied: -1 });
        }
        // The server would take the goal of the list for that of the player, who was first.
        else if (sites(cmd).some((at) => [...this.byHand.values()].some((b) => b.sites.includes(at)))) this.drop(cmd);
        // Nothing moves before the match starts. The staff gives it again when it next looks, within six ticks of the start.
        else if (cmd.case === "send" && this.lobby) this.drop(cmd);
        else if (cmd.case) {
          const seq = this.command(cmd);
          if (!seq) continue; // the socket is closing
          if (cmd.case === "build" || cmd.case === "buildRail" || cmd.case === "raise" || cmd.case === "send") this.works.set(seq, cmd);
          const marches = cmd.case === "marchDivision" || cmd.case === "haltDivision";
          if (marches) {
            this.marches++;
            this.numbers.set(seq, ++this.numbered);
          }
          this.quiet.set(seq, { applied: -1, what: cmd.case });
        }
      }
    }
    if (keep && posting !== undefined) this.keep(keep.plans, keep.decided);
    if (answer.read) {
      this.keepNow(); // the server lets go of what it held for this player: their plans have it
      this.sendMsg({ case: "readHandedOver", value: { number: answer.read } });
    }
    return { plan: answer.plan, unsent };
  }

  /**
   * The staff missed a view, or stopped altogether. It must not go on from there: a new one starts
   * from what the server kept and a snapshot. If that does not help the match goes on without a staff.
   */
  private staffFails(error: string, ran: boolean) {
    if (this.staffBroken) return;
    console.error("the staff stopped:", error);
    const now = Date.now();
    // On a slow connection it takes longer than that to find out that its file does not come.
    const again = now - this.staffFailed < STAFF_TRIAL_MS || (!ran && this.neverStarted);
    this.neverStarted = !ran;
    if (again) {
      // What is kept may be what makes it fail: a reload starts over with an empty plan. A staff
      // that never started has not read it.
      if (ran) this.keep(new Uint8Array(), true);
      this.staffBroken = true;
      this.tell({ kind: "staff", what: ran ? "broken" : "unstarted" });
      return;
    }
    this.staffFailed = now;
    this.staff.restart();
    this.reconnectNow();
  }

  private setState(s: ConnState) {
    if (this.state === s) return;
    this.state = s;
    this.tell({ kind: "state", state: s, wired: this.ws?.readyState === WebSocket.OPEN, generation: this.generation });
  }

  /** Joins again once the server has been silent for too long. */
  private listen() {
    this.hush();
    let looked = Date.now();
    this.heardAt = looked;
    this.listening = setInterval(() => {
      const now = Date.now();
      // Late itself: this thread was frozen, or busy, and what the server said meanwhile is still to be read.
      if (now - looked > 2 * LISTEN_MS) this.heardAt = now;
      looked = now;
      if (now - this.heardAt < SILENT_MS) return;
      console.warn("nothing heard from the server: joining again");
      this.reconnectNow();
    }, LISTEN_MS);
  }

  private hush() {
    if (this.listening) clearInterval(this.listening);
    this.listening = null;
  }

  /** The connection has this long to come further. */
  private expect(ms: number) {
    this.waited();
    this.joining = setTimeout(() => {
      console.warn("the match does not come: joining again");
      this.joinMs = Math.min(2 * this.joinMs, LONGEST_JOIN_MS);
      this.reconnectNow();
    }, ms);
  }

  private waited() {
    if (this.joining) clearTimeout(this.joining);
    this.joining = null;
  }

  private connect() {
    const begin = this.begin;
    if (this.stopped || !begin) return;
    // Joined again before the retry was due: one socket at a time.
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.hush();
    this.dropLater(); // of a staff that is to start over
    this.expect(this.joinMs);
    if (this.asked && !this.token) this.doubtUntil = Date.now() + DOUBT_MS;
    this.asked = false;
    this.seated = false;
    this.asks = this.beside && !this.token;
    this.fatalError = null;
    this.generation++;
    this.setState("connecting");
    const ws = this.socket(begin.url);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      if (ws !== this.ws) return;
      this.tell({ kind: "state", state: this.state, wired: true, generation: this.generation });
      const { matchId, faction, playerName, scenario, versus } = begin.join;
      this.sendMsg({
        case: "hello",
        value: { protocolVersion: PROTOCOL_VERSION, matchId, faction, playerName, sessionToken: this.token, scenario, versus, beside: this.beside },
      });
      this.asked = true;
    };
    ws.onmessage = (ev) => {
      if (ws !== this.ws || !(ev.data instanceof ArrayBuffer)) return;
      const at = clock();
      this.heardAt = Date.now();
      const bytes = new Uint8Array(ev.data);
      let msg: Read;
      try {
        const tick = deltaTick(bytes);
        msg = tick === null ? decodeServer(bytes).msg : { case: "delta", value: { tick } };
      } catch (err) {
        console.warn("undecodable message, reconnecting", err);
        this.reconnectNow();
        return;
      }
      this.receive(msg, bytes, at);
    };
    ws.onclose = () => {
      if (ws !== this.ws) return;
      this.ws = null;
      this.hush();
      this.waited();
      this.closed();
    };
    // onerror is always followed by onclose.
  }

  /** Hands a message to the staff, sends what it gives, and tells the page the message with the plan that fits it. */
  private receive(msg: Read, bytes: Uint8Array, at: number) {
    const { ws } = this;
    if (msg.case === "alive") {
      if (this.seated) return;
      this.expect(this.joinMs); // who leads the nation has yet to answer whether they let us in
      if (this.beside) {
        this.asks = true;
        this.tell({ kind: "asking" });
      }
      return;
    }
    if (msg.case === "snapshot" && !this.listening) {
      this.waited();
      this.listen();
    }
    // These two are no news to the staff. The last error must be known before the connection closes.
    if (msg.case === "error" || msg.case === "welcome") this.asked = false;
    if (msg.case === "error") {
      if (msg.value.fatal) this.fatalError = msg.value; // the server closes the connection next
      return this.show(bytes, at);
    }
    if (msg.case === "commandResult") return this.result(msg.value, bytes, at);
    if (msg.case === "matchStatus") this.follow(msg.value);
    if (msg.case === "welcome") {
      if (!this.seated && this.asks) this.tell({ kind: "letIn" });
      this.seated = true;
      this.doubtUntil = -Infinity;
      this.match = msg.value.matchKey;
      this.whole = false; // the snapshot that follows says
      this.seat = msg.value.seat;
      this.builds = true;
      this.key = `${msg.value.matchKey}.${msg.value.factionId}${this.seat > 1 ? `.${this.seat}` : ""}`;
      if (!this.listening) {
        this.joinMs = JOIN_MS;
        this.expect(WELCOMED_MS);
      }
      this.joined(msg.value.keptPlans?.serial ?? 0, msg.value.pendingCommands);
      this.begins = !msg.value.keptPlans; // emptied or unreadable ones are there all the same
      this.follow(msg.value.status);
      this.token = msg.value.sessionToken;
      if (this.begin) {
        const { join } = this.begin;
        this.begin = { ...this.begin, join: seatedAs(join, msg.value) };
        // Alone in another nation, until it is told who leads that one too.
        if (this.begin.join.faction !== join.faction) this.beside = false;
      }
      this.quiet.clear();
      this.numbers.clear();
      this.numbered = 0;
      this.works.clear();
      this.dropped = [];
      this.byHand.clear();
      // What the server took and has yet to apply: the next view does not show it either. It has no number any more.
      msg.value.pendingCommands.forEach(({ cmd }, i) => {
        const built = listed(cmd) ? [] : sites(cmd);
        if (built.length) this.byHand.set(-1 - i, { sites: built, applied: -1 });
      });
      this.cancels.clear(); // what the server still has to apply comes with the welcome, and the staff reads that
    }
    // A view that skips one is not handed on: the staff would follow a view that went wrong.
    if (msg.case === "snapshot") {
      this.fed = Number(msg.value.tick);
      this.whole = msg.value.whole;
      if (this.whole) this.dropLater();
      for (const [seq, built] of this.byHand) if (seq < 0) built.applied = this.fed + 1;
      const count = this.missing.filter((applied) => applied < 0 || applied > this.fed).length;
      this.missing = [];
      if (count) this.tell({ kind: "staff", what: "unheard", count });
    }
    if (msg.case === "delta") {
      if (Number(msg.value.tick) !== this.fed + 1) {
        console.warn(`delta for tick ${msg.value.tick} after tick ${this.fed}: reconnecting`);
        return this.reconnectNow();
      }
      this.fed++;
      for (const [seq, { applied }] of this.unheard) if (applied >= 0 && this.fed >= applied) this.unheard.delete(seq);
    }
    const { key } = this;
    if (msg.case === "charges") {
      this.builds = msg.value.works === this.seat;
      this.beside = msg.value.seats.length > 1;
    }
    // Only who builds has a list to switch on. It goes along with that to who gets it later.
    const begins = msg.case === "snapshot" && this.begins && this.builds;
    if (msg.case === "snapshot") this.begins = false;
    // An empty request keeps the turn: the page is told in the order things came.
    const heard = this.heard.length ? this.heard.splice(0) : undefined;
    const refused = this.dropped.length ? this.dropped.splice(0) : undefined;
    this.staff.ask(this.whole ? {} : { message: bytes, begins, heard, dropped: refused }, (answer) => {
      if (ws !== this.ws) return;
      if (this.past(ws, key)) {
        // The next match is open already. The page is still to be told how this one went.
        return this.show(bytes, at, isView(msg), answer.plan, clock() - at);
      }
      // From the view on that has it the staff knows what the player built. Views that came in since are still to be answered.
      if (msg.case === "snapshot" || msg.case === "delta") {
        for (const [seq, { applied }] of this.byHand) if (applied >= 0 && Number(msg.value.tick) >= applied) this.byHand.delete(seq);
      }
      const { plan } = this.take(answer);
      if (ws !== this.ws) return; // the staff failed, and all of it comes again
      if (msg.case === "delta") {
        const tick = Number(msg.value.tick);
        for (const [seq, { applied }] of this.quiet) {
          if (applied < 0 || tick < applied) continue;
          this.quiet.delete(seq);
          this.works.delete(seq);
        }
      }
      this.show(bytes, at, isView(msg), plan, clock() - at);
      if (msg.case === "welcome") this.setState("open");
    });
  }

  /** The server has the player's decisions up to `serial`. If there were more, the player is told: what came back is without them. */
  private joined(serial: number, pending: readonly Command[]) {
    const { decided } = this;
    if (decided?.key === this.key) {
      const waiting = new Set(pending.map(({ cmd }) => written(cmd)));
      for (const { cmd, applied } of this.unheard.values()) if (!waiting.has(written(cmd))) this.missing.push(applied);
      const lost = Array.from({ length: Math.max(0, decided.serial - serial) }, (_, i) => serial + 1 + i);
      if (lost.some((n) => !this.excused.has(n))) this.tell({ kind: "staff", what: "undone" });
    } else this.missing = [];
    this.unheard.clear();
    this.dropLater();
    this.undecided.clear();
    this.excused.clear();
    this.kept = serial;
    this.keptAt = -Infinity;
    this.oversized = false;
    this.remember(serial);
  }

  /** Tells the page a message. */
  private show(message: Uint8Array, at: number, view = false, plan?: Uint8Array, answered?: number) {
    const { generation, marches, refused } = this;
    this.tell({ kind: "message", generation, view, message, plan, at, posted: clock(), answered, marches, refused });
  }

  /**
   * A march can come too late, when its division has just broken. The staff sees that in the next
   * view and goes on from there: nothing the player has to know.
   */
  private result(r: CommandResult, bytes: Uint8Array, at: number) {
    const number = this.numbers.get(r.clientSeq);
    this.numbers.delete(r.clientSeq);
    if (number) this.heard.push(number);
    const said = this.unheard.get(r.clientSeq);
    if (said && r.status === CommandStatus.ACCEPTED) said.applied = Number(r.applyTick);
    else if (said?.cmd.case === "dissolveCorps") return this.stays(said.cmd, r.clientSeq, bytes, at);
    else this.unheard.delete(r.clientSeq);
    const built = this.byHand.get(r.clientSeq);
    if (built && r.status === CommandStatus.ACCEPTED) built.applied = Number(r.applyTick);
    else this.byHand.delete(r.clientSeq);
    // Gone with the next view, as a work is that was done. The staff has to hear of it before that view.
    const workIds = this.cancels.get(r.clientSeq);
    this.cancels.delete(r.clientSeq);
    if (workIds) {
      const stage = r.status === CommandStatus.ACCEPTED ? CancelStage.ACCEPTED : CancelStage.REFUSED;
      this.inform(news({ case: "cancelledWorks", value: create(CancelledWorksSchema, { workIds, stage, applyTick: r.applyTick }) }));
    }
    if (r.clientSeq <= LINE_SEQ) return this.show(bytes, at); // the player's own
    const asked = this.quiet.get(r.clientSeq);
    if (!asked) return; // given in the last match, and this one opened before it got to the server
    if (r.status === CommandStatus.ACCEPTED) {
      asked.applied = Number(r.applyTick);
      return;
    }
    this.quiet.delete(r.clientSeq);
    const work = this.works.get(r.clientSeq);
    this.works.delete(r.clientSeq);
    if (work) this.drop(work);
    const why = RejectReason[r.reason] ?? String(r.reason);
    this.refused[why] = (this.refused[why] ?? 0) + 1;
    if (!EXPECTED.has(r.reason)) console.warn(`an order of the staff was refused: ${asked.what}, ${RejectReason[r.reason]}`);
  }

  /**
   * The server did not dissolve the corps: the staff goes on with what it was to do, and the page is told with the plan that
   * has it. Should the connection go first, the command counts as one that nobody heard of (`joined`).
   */
  private stays(cmd: Command["cmd"], seq: number, bytes: Uint8Array, at: number) {
    const { ws, key } = this;
    this.staff.ask({ order: dropped(cmd) }, (answer) => {
      if (this.past(ws, key)) return;
      this.unheard.delete(seq);
      const { plan } = this.take(answer);
      this.show(bytes, at, false, plan);
    });
  }

  private reconnectNow() {
    const ws = this.ws;
    this.ws = null;
    ws?.close(1000);
    this.setState("closed");
    this.connect();
  }

  private closed() {
    this.setState("closed");
    const f = this.fatalError;
    const taken = f?.code === ErrorCode.FACTION_TAKEN;
    // Another window of the player has our place now. Without the token we do not take it back, but get in once it is free.
    const replaced = taken && this.seated;
    if (replaced) {
      this.token = "";
      this.beside = false; // not to ask ourselves
    }
    const doubt = taken && Date.now() < this.doubtUntil;
    if (f && !replaced && !doubt && !RETRYABLE.has(f.code)) {
      this.stopped = true;
      this.tell({ kind: "fatal" });
      return;
    }
    if (this.stopped) return;
    this.timer = setTimeout(() => this.connect(), this.begin?.retryMs ?? RETRY_MS);
  }
}

/** What the page builds its view of the match from: of a connection that it fell behind on it is of no use. */
const isView = ({ case: of }: Read) => of === "welcome" || of === "snapshot" || of === "delta";

/** A command without its number, to compare. */
const written = (cmd: Command["cmd"]) => toBinary(CommandSchema, create(CommandSchema, { cmd })).join();

/** A word to the staff, as an order. */
const news = (order: StaffOrder["order"]) => toBinary(StaffOrderSchema, create(StaffOrderSchema, { order }));

/** The word that a command of the staff did not go, or was refused. */
const dropped = (cmd: Command["cmd"]) => news({ case: "droppedCommand", value: create(DroppedCommandSchema, { command: { cmd } }) });

/** A line in this very thread, for checks: on a socket of theirs if they like, with the staff they give. */
export const here = (staff: StaffPort, socket?: (url: string) => WebSocket) => (tell: (told: Told) => void) =>
  new Line(staff, tell, socket);

/** What of a telling can be handed to the page rather than copied. */
export function handed(told: Told): ArrayBuffer[] {
  if (told.kind === "message") return [told.message, told.plan].flatMap((b) => (b ? [b.buffer as ArrayBuffer] : []));
  if (told.kind === "ordered" && told.plan) return [told.plan.buffer as ArrayBuffer];
  return [];
}
