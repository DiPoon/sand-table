// WebSocket connection to the server: Protobuf encoding, the join handshake,
// and reconnection. Every message passes the staff (docs/operations.md), which
// turns the player's plan into marches; then it is applied to a Store together
// with the plan that fits it. The rest goes to events. See docs/protocol.md.

import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import {
  ClientMessageSchema,
  type CommandResult,
  CommandSchema,
  ErrorCode,
  type Error as ServerError,
  ServerMessageSchema,
  type ServerMessage,
  CommandResultSchema,
  CommandStatus,
  MatchPhase,
  type MatchStatus,
  RejectReason,
} from "./gen/sandtable/v1/sandtable_pb";
import { StaffCommandsSchema, StaffOrderSchema, type StaffPlan, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import type { PlanMemory } from "./memory";
import type { Answer } from "./staff-desk";
import { NO_STAFF, type StaffPort } from "./staff-link";
import type { Store } from "./store";

export const PROTOCOL_VERSION = 10;
export const RETRY_MS = 2000;

/** The oneof of ClientMessage, e.g. {case: "setPause", value: {paused: true}}. */
export type ClientMsg = NonNullable<MessageInitShape<typeof ClientMessageSchema>["msg"]>;

/** The oneof of Command, e.g. {case: "haltDivision", value: {divisionId: 1}}. */
export type CommandCmd = NonNullable<MessageInitShape<typeof CommandSchema>["cmd"]>;

/** The oneof of StaffOrder, e.g. {case: "startOperations", value: {armyId: 1}}. */
export type StaffCmd = NonNullable<MessageInitShape<typeof StaffOrderSchema>["order"]>;

/**
 * How many commands of a player the staff fills the next tick up to. The server takes 256
 * (docs/tick.md section 4); the rest is for what the player orders without the staff. What is left
 * over comes again with the next view: the staff gives whatever the server does not know yet.
 */
const STAFF_SHARE = 200;

export function encodeClient(msg: ClientMsg): Uint8Array<ArrayBuffer> {
  // toBinary always allocates a fresh ArrayBuffer.
  return toBinary(ClientMessageSchema, create(ClientMessageSchema, { msg })) as Uint8Array<ArrayBuffer>;
}

export function decodeServer(data: ArrayBuffer | Uint8Array): ServerMessage {
  return fromBinary(ServerMessageSchema, data instanceof Uint8Array ? data : new Uint8Array(data));
}

/** URL of the WebSocket endpoint on the server that served the page. */
export function defaultURL(loc: { protocol: string; host: string } = location): string {
  return `${loc.protocol === "https:" ? "wss" : "ws"}://${loc.host}/ws`;
}

export interface JoinInfo {
  matchId: string;
  faction: string; // faction key
  playerName: string;
}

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
    return { matchId: s.matchId, faction: s.faction, playerName: s.playerName, token: s.token ?? "" };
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

export type ConnState = "connecting" | "open" | "closed";

export interface SessionEvents {
  /** Connection state changed. Only WebSocket events decide this: no deltas arrive while paused. */
  state?(s: ConnState): void;
  commandResult?(r: CommandResult): void;
  /** A non-fatal error; the connection stays open. */
  error?(e: ServerError): void;
  /** The staff stopped for good, or could not read what was saved of the match. */
  staff?(what: "broken" | "forgotten"): void;
  /** The server refused us for good (faction taken, unknown match, ...). The session has stopped. */
  fatal?(e: ServerError): void;
  /** Every decoded message, after the store applied it. */
  message?(m: ServerMessage): void;
}

function flowing(s: MatchStatus | undefined): boolean {
  return s?.phase === MatchPhase.RUNNING && !s.paused;
}

// Fatal errors after which joining again with the same Hello makes sense.
const RETRYABLE = new Set([ErrorCode.SLOW_CONSUMER, ErrorCode.SERVER_SHUTDOWN]);

/**
 * One player's session: keeps a connection open, rejoins with the session
 * token after any disconnect, and reconnects when a delta skips a tick.
 */
export class Session {
  private ws: WebSocket | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = false;
  private fatalError: ServerError | null = null;
  private seq = 0;
  private readonly staff: StaffPort;
  private staffBroken = false;
  /** The match flows, as the last status to arrive says. While it is paused the staff keeps what it has to send. */
  private flows = false;
  /** Commands sent since the last tick to arrive. */
  private sinceTick = 0;
  /** Marches and halts of the staff whose result is still to come. Nobody asked for them one by one. */
  private readonly quiet = new Set<number>();
  /** Changes of corps the staff has taken but not given to send yet. They keep the number the player's order got. */
  private assigned: number[] = [];
  state: ConnState = "closed";

  constructor(
    private readonly store: Store,
    private readonly join: JoinInfo,
    private readonly opts: {
      url: string;
      storage: SessionStorageLike;
      retryMs?: number;
      staff?: StaffPort;
      memory?: PlanMemory;
      socket?: (url: string) => WebSocket;
    },
    private readonly events: SessionEvents = {},
  ) {
    this.staff = opts.staff ?? NO_STAFF;
  }

  start() {
    this.stopped = false;
    this.connect();
  }

  /** Closes the connection and stops reconnecting. */
  stop() {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const ws = this.ws;
    this.ws = null;
    ws?.close(1000);
    this.staff.close();
    this.opts.memory?.flush();
    this.setState("closed");
  }

  /** Sends a message if connected. Returns false when it could not be sent. */
  send(msg: ClientMsg): boolean {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return false;
    this.ws.send(encodeClient(msg));
    return true;
  }

  /** Gives the staff an order to a division. Returns its number, or 0 without a connection. */
  move(division: number, destination: number, append = false): number {
    return this.order({ case: "moveDivision", value: { divisionId: division, destination, append } });
  }

  /**
   * Gives the staff an order of the player, a change of the plan. Returns its number, or 0 without
   * a connection. What became of it comes as a commandResult, like that of a command.
   */
  order(order: StaffCmd): number {
    if (this.state !== "open") return 0;
    const seq = ++this.seq;
    const { ws } = this;
    const given = (status: CommandStatus, reason = RejectReason.UNSPECIFIED) =>
      this.events.commandResult?.(create(CommandResultSchema, { clientSeq: seq, status, reason }));
    const closed = this.orderless();
    if (closed) {
      queueMicrotask(() => given(CommandStatus.REJECTED, closed));
      return seq;
    }
    const bytes = toBinary(StaffOrderSchema, create(StaffOrderSchema, { order }));
    this.staff.ask({ order: bytes, send: this.flows }, (answer) => {
      if (ws !== this.ws) return;
      if (answer.refusal || answer.error) given(CommandStatus.REJECTED, answer.refusal);
      // A change of corps is done when the server has applied it. The rest is done with the plan.
      else if (order.case === "assignDivisions") this.assigned.push(seq);
      else given(CommandStatus.ACCEPTED);
      const plan = this.take(answer);
      if (plan) this.store.planned(plan);
    });
    return seq;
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
    if (!this.send({ case: "command", value: { clientSeq: seq, cmd } })) return 0;
    this.sinceTick++;
    return seq;
  }

  /** Sends and saves what the staff gave, and returns the plan to draw. */
  private take(answer: Answer): StaffPlan | undefined {
    if (answer.error && !this.staffBroken) {
      this.staffBroken = true;
      console.error("the staff stopped:", answer.error);
      this.events.staff?.("broken");
    }
    if (answer.forgotten) {
      console.warn("the saved plan is of no use:", answer.forgotten);
      this.events.staff?.("forgotten");
    }
    if (answer.commands) this.give(answer.commands);
    if (answer.memory) this.opts.memory?.save(answer.memory);
    return answer.plan && fromBinary(StaffPlanSchema, answer.plan);
  }

  private give(bytes: Uint8Array) {
    for (const { cmd } of fromBinary(StaffCommandsSchema, bytes).commands) {
      if (cmd.case === undefined) continue;
      // The player's own doing: it goes first, and is sent whatever the count.
      if (cmd.case === "assignDivisions") this.command(cmd, this.assigned.shift());
      else if (this.sinceTick < STAFF_SHARE) this.quiet.add(this.command(cmd));
    }
  }

  private setState(s: ConnState) {
    if (this.state === s) return;
    this.state = s;
    this.events.state?.(s);
  }

  private token(): string {
    const saved = loadSession(this.opts.storage);
    if (saved && saved.matchId === this.join.matchId && saved.faction === this.join.faction) return saved.token;
    return "";
  }

  private connect() {
    if (this.stopped) return;
    this.timer = null;
    this.fatalError = null;
    this.setState("connecting");
    const ws = this.opts.socket ? this.opts.socket(this.opts.url) : new WebSocket(this.opts.url);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      if (ws !== this.ws) return;
      ws.send(
        encodeClient({
          case: "hello",
          value: {
            protocolVersion: PROTOCOL_VERSION,
            matchId: this.join.matchId,
            faction: this.join.faction,
            playerName: this.join.playerName,
            sessionToken: this.token(),
          },
        }),
      );
    };
    ws.onmessage = (ev) => {
      if (ws !== this.ws || !(ev.data instanceof ArrayBuffer)) return;
      let m: ServerMessage;
      try {
        m = decodeServer(ev.data);
      } catch (err) {
        console.warn("undecodable message, reconnecting", err);
        this.reconnectNow();
        return;
      }
      this.receive(m, new Uint8Array(ev.data));
    };
    ws.onclose = () => {
      if (ws !== this.ws) return;
      this.ws = null;
      this.closed();
    };
    // onerror is always followed by onclose.
  }

  /** Hands a message to the staff, and then to the store together with the plan that fits it. */
  private receive(m: ServerMessage, bytes: Uint8Array) {
    const { ws } = this;
    const { msg } = m;
    // These two are no news to the staff. The last error must be known before the connection closes.
    if (msg.case === "error" || msg.case === "commandResult") return this.handle(m);
    if (msg.case === "matchStatus") this.flows = flowing(msg.value);
    let memory: Uint8Array | undefined;
    if (msg.case === "welcome") {
      this.flows = flowing(msg.value.status);
      memory = this.opts.memory?.open(msg.value.matchKey, msg.value.factionId);
    }
    this.staff.ask({ message: bytes, memory, send: this.flows }, (answer) => {
      if (ws !== this.ws) return;
      if (msg.case === "snapshot" || msg.case === "delta") this.sinceTick = 0;
      if (msg.case === "snapshot") this.assigned = [];
      this.handle(m, this.take(answer));
    });
  }

  private handle(m: ServerMessage, plan?: StaffPlan) {
    const s = this.store;
    switch (m.msg.case) {
      case "welcome":
        this.quiet.clear();
        s.welcome(m.msg.value);
        this.setState("open");
        saveSession(this.opts.storage, { ...this.join, token: m.msg.value.sessionToken });
        break;
      case "snapshot":
        // Those ordered before a reload, or before the connection broke, while the match was paused.
        this.assigned = (plan?.unsent ?? []).map(() => ++this.seq);
        s.snapshot(m.msg.value, plan, this.assigned);
        break;
      case "delta":
        if (!s.delta(m.msg.value, plan)) {
          console.warn(`delta for tick ${m.msg.value.tick} after tick ${s.tick}: reconnecting`);
          this.reconnectNow();
          return;
        }
        break;
      case "matchStatus":
        s.setStatus(m.msg.value);
        break;
      case "commandResult":
        // A march can come too late, when its division has just broken. The staff sees that in the
        // next view and goes on from there: nothing the player has to know.
        if (!this.quiet.delete(m.msg.value.clientSeq)) this.events.commandResult?.(m.msg.value);
        break;
      case "error":
        if (m.msg.value.fatal) this.fatalError = m.msg.value; // the server closes the connection next
        else this.events.error?.(m.msg.value);
        break;
    }
    this.events.message?.(m);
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
      clearSession(this.opts.storage);
      this.events.fatal?.(f);
      return;
    }
    if (this.stopped) return;
    this.timer = setTimeout(() => this.connect(), this.opts.retryMs ?? RETRY_MS);
  }
}
