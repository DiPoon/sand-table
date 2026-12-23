// The connection to the server together with the staff that answers it (docs/operations.md
// section 8). In the browser it runs in the thread of the staff (staff-worker.ts): a view comes in,
// the staff answers it, and its marches go out, without waiting for the page however long the page
// takes to draw. The page (net.ts) is told every message to show, with the plan that fits it.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  MatchPhase,
  ClientMessageSchema,
  type Command,
  type CommandResult,
  CommandStatus,
  ErrorCode,
  type Error as ServerError,
  RejectReason,
  type ServerMessage,
} from "./gen/sandtable/v1/sandtable_pb";
import { CancelledWorksSchema, CancelStage, DroppedCommandSchema, StaffCommandsSchema, type StaffOrder, StaffOrderSchema } from "./gen/sandtable/v1/staff_pb";
import {
  type ClientMsg, clock, type CommandCmd, type ConnState, decodeServer, encodeClient, type JoinInfo, PROTOCOL_VERSION, RETRY_MS,
} from "./net";
import { PlanMemory } from "./memory";
import { reshapes } from "./ops";
import type { Answer } from "./staff-desk";
import type { StaffPort } from "./staff-link";

/** How the page starts a line. */
export interface Begin {
  url: string;
  join: JoinInfo;
  /** The session token to rejoin with, "" for none. */
  token: string;
  /** What the browser keeps of the plans of matches, by key (memory.ts). */
  kept: [string, Uint8Array][];
  retryMs?: number;
}

/**
 * What the page shows: the match of its last snapshot, and the connection that brought it. The next match opens on the same
 * connection, and a page that is behind still shows the last one then.
 */
export interface Seen {
  generation: number;
  match: string;
}

/** What the page asks of a line. */
export interface LinePort {
  start(begin: Begin): void;
  /**
   * A StaffOrder of the player, numbered by the page. `posts`: a change of corps, done when the server has applied it.
   * `seen` is what the player saw. For another connection or another match it is not taken: much may have changed.
   */
  order(seq: number, order: Uint8Array, posts: boolean, seen: Seen): void;
  /**
   * A ClientMessage of the player to send as it is, numbered by the page like an order. If it cannot go, or the connection
   * or the match that the player saw is gone, the page is told.
   */
  send(message: Uint8Array<ArrayBuffer>, seq: number, seen: Seen): void;
  /** The page could not follow the views of connection `generation`: join again, unless that one is gone already. */
  reconnect(generation: number): void;
  /** Closes the connection for good. The page is told "stopped" once it is closed. */
  stop(): void;
}

/** What a line tells the page, in the order it happened. */
export type Told =
  /**
   * The state of the connection: "open" once the match is joined. Only the socket decides it, not
   * how long the server is quiet. `wired`: the socket is open, and a command can go.
   */
  | { kind: "state"; state: ConnState; wired: boolean; generation: number }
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
   * What became of an order of the player: refused (`refusal`, 0 when the staff failed on it) or
   * taken, and the plan. A change of corps that was taken (`posts`) went to the server by the same number.
   */
  | { kind: "ordered"; seq: number; refusal?: number; posts: boolean; plan?: Uint8Array }
  /**
   * An order of the player that came when no match was joined, or a command or the like that came when
   * the socket was not open, or either for the view of a connection or a match gone: nothing of it went out.
   */
  | { kind: "unsent"; seq: number }
  /** The staff stopped for good, or could not read what was saved of the match. */
  | { kind: "staff"; what: "broken" | "unstarted" | "forgotten" }
  /** What to keep of the match of `key`, or that nothing is to be kept of it any more. */
  | { kind: "save"; key: string; memory: Uint8Array }
  | { kind: "forget"; key: string }
  /** The server refused us for good: the error it sent last says why. The line has stopped. */
  | { kind: "fatal" }
  /**
   * The page stopped the line, and its connection is closed: the server has let the player go. The last thing told.
   * A server that does not answer keeps it back until the browser gives the connection up.
   */
  | { kind: "stopped" };

/** Why a march of the staff may be refused in the normal run of things: its division broke, died, walked on, or the match ended. */
const EXPECTED = new Set([
  RejectReason.DIVISION_RETREATING, RejectReason.NOT_YOUR_DIVISION, RejectReason.MATCH_OVER,
  RejectReason.INVALID_ROUTE, // it came late and the division had walked on: the staff gives it again from where it is
  // Works of the production list: the province or the hub was lost, the work was done or cancelled, or
  // the player ordered the same or filled the list of works meanwhile. The staff looks again.
  RejectReason.INVALID_SITE, RejectReason.NO_HUB, RejectReason.UNKNOWN_WORK, RejectReason.MAX_LEVEL, RejectReason.WORKS_FULL,
  RejectReason.UNKNOWN_SEND, // all of it had gone already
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

/** A staff that fails again so soon after a new start will not do better the next time. */
const STAFF_TRIAL_MS = 10_000;

/** The line numbers its own commands from here: the page numbers those of the player from 1. */
export const LINE_SEQ = 2 ** 31;

/**
 * One player's connection: keeps it open, rejoins with the session token after any disconnect, and
 * reconnects when a delta skips a tick. Every message passes the staff first, and what the staff
 * gives for it goes to the server at once.
 */
export class Line implements LinePort {
  private ws: WebSocket | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = true;
  private fatalError: ServerError | null = null;
  private begin: Begin | null = null;
  private token = "";
  private seq = LINE_SEQ;
  /** When the staff last failed. */
  private staffFailed = -Infinity;
  private staffBroken = false;
  /**
   * Marches and halts of the staff whose results are still to come, with the tick they were to be
   * applied in, -1 until accepted, and what they are. Nobody asked for them one by one.
   */
  private readonly quiet = new Map<number, { applied: number; what: string }>();
  /** The tick of the last view handed to the staff, -1 before a snapshot. */
  private fed = -1;
  /** The match has not started: the server takes no sends. */
  private lobby = false;
  /** The match being played, as the last welcome named it. */
  private match = "";
  /** Where the plan of it is kept. */
  private planKey = "";
  /** What the browser keeps of each match, as the page had it at the start and as saved since. */
  private readonly kept = new Map<string, Uint8Array>();
  /** The match whose memory the staff has: what is saved is of this one only. "" when it has none. */
  private given = "";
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
    for (const [key, memory] of begin.kept) this.kept.set(key, memory);
    this.stopped = false;
    this.connect();
  }

  stop() {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const ws = this.ws;
    this.ws = null;
    this.staff.close();
    const stopped = () => this.tell({ kind: "stopped" });
    if (!ws || ws.readyState === WebSocket.CLOSED) return stopped();
    // The server closes its end after it has freed the faction. Only then is it true to ask who holds what.
    ws.onclose = stopped;
    ws.close(1000);
  }

  send(message: Uint8Array<ArrayBuffer>, seq: number, seen: Seen) {
    if (this.ws?.readyState !== WebSocket.OPEN || !this.current(seen)) return this.tell({ kind: "unsent", seq });
    this.heed(message, seq);
    this.ws.send(message);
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
    const { ws } = this;
    const key = this.planKey;
    this.staff.ask({ order: bytes }, (answer) => {
      const refused = answer.refusal || answer.error;
      if (this.past(ws, key)) {
        this.keep(answer, key);
        if (posts && !refused) this.tell({ kind: "unsent", seq });
        return;
      }
      const { plan, unsent } = this.take(answer, key, posts && !refused ? seq : undefined);
      // The plan has it, but the server never will: the view of the next connection puts that right.
      if (unsent) return this.tell({ kind: "unsent", seq });
      this.tell({ kind: "ordered", seq, refusal: refused ? (answer.refusal ?? 0) : undefined, posts, plan });
    });
  }

  /** Builds, raises and sends of the staff whose results are still to come: the staff is told of those refused. */
  private readonly works = new Map<number, Command["cmd"]>();
  /** What the player builds that the staff has not seen yet: by command, the sites and the tick that applies it, -1 until accepted. */
  private readonly byHand = new Map<number, { sites: string[]; applied: number }>();

  /** The works the player cancels, by command, until the server has answered. */
  private readonly cancels = new Map<number, number[]>();

  /** Remembers what the player builds, so that the production list does not order it as well, and lower; and what the player cancels. */
  private heed(message: Uint8Array, seq: number) {
    const { msg } = fromBinary(ClientMessageSchema, message);
    const built = msg.case === "command" ? sites(msg.value.cmd) : [];
    if (built.length) this.byHand.set(seq, { sites: built, applied: -1 });
    if (msg.case !== "command" || msg.value.cmd.case !== "cancelWorks") return;
    const { workIds } = msg.value.cmd.value;
    this.cancels.set(seq, workIds);
    // Before the answer: it may come too late to be kept, if the page goes in between.
    this.inform({ case: "cancelledWorks", value: create(CancelledWorksSchema, { workIds, stage: CancelStage.SENT }) });
  }

  /** Tells the staff what it cannot see in a view. Nobody waits for its word. */
  private inform(order: StaffOrder["order"]) {
    const { ws } = this;
    const key = this.planKey;
    this.staff.ask({ order: toBinary(StaffOrderSchema, create(StaffOrderSchema, { order })) }, (answer) => {
      if (this.past(ws, key)) this.keep(answer, key);
      else this.take(answer, key);
    });
  }

  /**
   * Whether the connection or the match that the staff was asked in is over. It may answer late: while it loads, or on a
   * large map. What it gives then is about what was, and goes nowhere.
   */
  private past(ws: WebSocket | null, key: string): boolean {
    return ws !== this.ws || key !== this.planKey;
  }

  /** Tells the staff that something it ordered does not come: it would take the player's own for it later. */
  private drop(cmd: Command["cmd"]) {
    this.inform({ case: "droppedCommand", value: create(DroppedCommandSchema, { command: { cmd } }) });
  }

  /** Sends one command with the line's next number. Returns the number, or 0 if not sent. */
  private command(cmd: CommandCmd, seq = ++this.seq): number {
    return this.sendMsg({ case: "command", value: { clientSeq: seq, cmd } }) ? seq : 0;
  }

  private sendMsg(msg: ClientMsg): boolean {
    if (this.ws?.readyState !== WebSocket.OPEN) return false;
    this.ws.send(encodeClient(msg));
    return true;
  }

  /**
   * Sends and saves what the staff gave, and returns the plan. `key` is that of the match it was
   * asked in. `posting` is the number of the player's order that changed a corps: its command goes
   * by the same number, and is `unsent` if the socket was closing. It does not go with the next
   * connection: much may have happened that nobody here saw.
   */
  private take(answer: Answer, key: string, posting?: number): { plan?: Uint8Array; unsent: boolean } {
    let unsent = false;
    if (answer.error) this.staffFails(answer.error, !answer.unstarted);
    if (answer.forgotten) {
      console.warn("the saved plan is of no use:", answer.forgotten);
      this.tell({ kind: "staff", what: "forgotten" });
    }
    if (answer.commands) {
      for (const { cmd } of fromBinary(StaffCommandsSchema, answer.commands).commands) {
        if (reshapes(cmd.case)) unsent = !this.command(cmd, posting) || unsent;
        // The server would take the goal of the list for that of the player, who was first.
        else if (sites(cmd).some((at) => [...this.byHand.values()].some((b) => b.sites.includes(at)))) this.drop(cmd);
        // Nothing moves before the match starts. The staff gives it again when it next looks, within six ticks of the start.
        else if (cmd.case === "send" && this.lobby) this.drop(cmd);
        else if (cmd.case) {
          const seq = this.command(cmd);
          if (!seq) continue; // the socket is closing
          if (cmd.case === "build" || cmd.case === "buildRail" || cmd.case === "raise" || cmd.case === "send") this.works.set(seq, cmd);
          this.quiet.set(seq, { applied: -1, what: cmd.case });
          if (cmd.case === "marchDivision" || cmd.case === "haltDivision") this.marches++;
        }
      }
    }
    if (answer.memory) this.save(key, answer.memory);
    return { plan: answer.plan, unsent };
  }

  /**
   * An answer that came for a connection or a match that is gone. The staff took it as said: what it saved
   * stands. A change of corps it gave out is not sent any more. The marches of corps it gives again
   * with the next view; a direct order goes as far as the server had it (docs/operations.md §8).
   */
  private keep(answer: Answer, key: string) {
    if (answer.memory) this.save(key, answer.memory);
  }

  /** Keeps what the staff saved, if it is of the match it has. What comes late for another match is dropped. */
  private save(key: string, memory: Uint8Array) {
    if (key !== this.given) return;
    this.kept.set(key, memory);
    this.tell({ kind: "save", key, memory });
  }

  /**
   * The staff missed a view, or stopped altogether. It must not go on from there: a new one starts
   * from what was saved and a snapshot. If that does not help the match goes on without a staff.
   */
  private staffFails(error: string, ran: boolean) {
    if (this.staffBroken) return;
    console.error("the staff stopped:", error);
    const now = Date.now();
    if (now - this.staffFailed < STAFF_TRIAL_MS) {
      this.staffBroken = true;
      // What it saved may be what makes it fail: a reload starts over with an empty plan. A staff
      // that never started has not read it.
      if (ran && this.given) {
        this.kept.delete(this.given);
        this.tell({ kind: "forget", key: this.given });
      }
      this.tell({ kind: "staff", what: ran ? "broken" : "unstarted" });
      return;
    }
    this.staffFailed = now;
    this.staff.restart();
    this.given = ""; // the new one has nothing yet
    this.reconnectNow();
  }

  private setState(s: ConnState) {
    if (this.state === s) return;
    this.state = s;
    this.tell({ kind: "state", state: s, wired: this.ws?.readyState === WebSocket.OPEN, generation: this.generation });
  }

  private connect() {
    const begin = this.begin;
    if (this.stopped || !begin) return;
    // Joined again before the retry was due: one socket at a time.
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.fatalError = null;
    this.generation++;
    this.setState("connecting");
    const ws = this.socket(begin.url);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      if (ws !== this.ws) return;
      this.tell({ kind: "state", state: this.state, wired: true, generation: this.generation });
      const { matchId, faction, playerName } = begin.join;
      this.sendMsg({
        case: "hello",
        value: { protocolVersion: PROTOCOL_VERSION, matchId, faction, playerName, sessionToken: this.token },
      });
    };
    ws.onmessage = (ev) => {
      if (ws !== this.ws || !(ev.data instanceof ArrayBuffer)) return;
      const at = clock();
      let m: ServerMessage;
      try {
        m = decodeServer(ev.data);
      } catch (err) {
        console.warn("undecodable message, reconnecting", err);
        this.reconnectNow();
        return;
      }
      this.receive(m, new Uint8Array(ev.data), at);
    };
    ws.onclose = () => {
      if (ws !== this.ws) return;
      this.ws = null;
      this.closed();
    };
    // onerror is always followed by onclose.
  }

  /** Hands a message to the staff, sends what it gives, and tells the page the message with the plan that fits it. */
  private receive(m: ServerMessage, bytes: Uint8Array, at: number) {
    const { ws } = this;
    const { msg } = m;
    // These two are no news to the staff. The last error must be known before the connection closes.
    if (msg.case === "error") {
      if (msg.value.fatal) this.fatalError = msg.value; // the server closes the connection next
      return this.show(bytes, at);
    }
    if (msg.case === "commandResult") return this.result(msg.value, bytes, at);
    if (msg.case === "matchStatus") this.lobby = msg.value.phase === MatchPhase.LOBBY;
    if (msg.case === "welcome") {
      this.lobby = msg.value.status?.phase === MatchPhase.LOBBY;
      this.match = msg.value.matchKey;
      this.planKey = PlanMemory.key(msg.value.matchKey, msg.value.factionId);
      this.token = msg.value.sessionToken;
      this.quiet.clear();
      this.works.clear();
      this.byHand.clear();
      // What the server took and has yet to apply: the next view does not show it either. It has no number any more.
      msg.value.pendingArmyCommands.forEach(({ cmd }, i) => {
        const built = sites(cmd);
        if (built.length) this.byHand.set(-1 - i, { sites: built, applied: -1 });
      });
      this.cancels.clear(); // what the server still has to apply comes with the welcome, and the staff reads that
    }
    // A view that skips one is not handed on: the staff would follow a view that went wrong.
    if (msg.case === "snapshot") {
      this.fed = Number(msg.value.tick);
      for (const [seq, built] of this.byHand) if (seq < 0) built.applied = this.fed + 1;
    }
    if (msg.case === "delta") {
      if (Number(msg.value.tick) !== this.fed + 1) {
        console.warn(`delta for tick ${msg.value.tick} after tick ${this.fed}: reconnecting`);
        return this.reconnectNow();
      }
      this.fed++;
    }
    const key = this.planKey;
    let memory: Uint8Array | undefined;
    if (msg.case === "welcome" && key !== this.given) {
      this.given = key;
      memory = this.kept.get(key);
    }
    this.staff.ask({ message: bytes, memory }, (answer) => {
      if (ws !== this.ws) return this.keep(answer, key);
      if (this.past(ws, key)) {
        // The next match is open already. The page is still to be told how this one went.
        this.keep(answer, key);
        return this.show(bytes, at, msg.case !== "matchStatus", answer.plan, clock() - at);
      }
      // From the view on that has it the staff knows what the player built. Views that came in since are still to be answered.
      if (msg.case === "snapshot" || msg.case === "delta") {
        for (const [seq, { applied }] of this.byHand) if (applied >= 0 && Number(msg.value.tick) >= applied) this.byHand.delete(seq);
      }
      const { plan } = this.take(answer, key);
      if (ws !== this.ws) return; // the staff failed, and all of it comes again
      if (msg.case === "delta") {
        const tick = Number(msg.value.tick);
        for (const [seq, { applied }] of this.quiet) {
          if (applied < 0 || tick < applied) continue;
          this.quiet.delete(seq);
          this.works.delete(seq);
        }
      }
      this.show(bytes, at, msg.case !== "matchStatus", plan, clock() - at);
      if (msg.case === "welcome") this.setState("open");
    });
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
    const built = this.byHand.get(r.clientSeq);
    if (built && r.status === CommandStatus.ACCEPTED) built.applied = Number(r.applyTick);
    else this.byHand.delete(r.clientSeq);
    // Gone with the next view, as a work is that was done. The staff has to hear of it before that view.
    const workIds = this.cancels.get(r.clientSeq);
    this.cancels.delete(r.clientSeq);
    if (workIds) {
      const stage = r.status === CommandStatus.ACCEPTED ? CancelStage.ACCEPTED : CancelStage.REFUSED;
      this.inform({ case: "cancelledWorks", value: create(CancelledWorksSchema, { workIds, stage, applyTick: r.applyTick }) });
    }
    const asked = this.quiet.get(r.clientSeq);
    if (!asked) return this.show(bytes, at);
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
    if (f && !RETRYABLE.has(f.code)) {
      this.stopped = true;
      this.tell({ kind: "fatal" });
      return;
    }
    if (this.stopped) return;
    this.timer = setTimeout(() => this.connect(), this.begin?.retryMs ?? RETRY_MS);
  }
}


/** A line in this very thread, for checks: on a socket of theirs if they like, with the staff they give. */
export const here = (staff: StaffPort, socket?: (url: string) => WebSocket) => (tell: (told: Told) => void) =>
  new Line(staff, tell, socket);

/**
 * What of a telling can be handed to the page rather than copied. What is saved is copied: the line
 * keeps it too, to start a new staff from.
 */
export function handed(told: Told): ArrayBuffer[] {
  if (told.kind === "message") return [told.message, told.plan].flatMap((b) => (b ? [b.buffer as ArrayBuffer] : []));
  if (told.kind === "ordered" && told.plan) return [told.plan.buffer as ArrayBuffer];
  return [];
}
