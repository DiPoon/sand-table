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
  RejectReason,
} from "./gen/sandtable/v1/sandtable_pb";
import { StaffCommandsSchema, StaffOrderSchema, type StaffPlan, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { PlanMemory } from "./memory";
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

/** Why a march of the staff may be refused in the normal run of things: its division broke, died, walked on, or the match ended. */
const EXPECTED = new Set([
  RejectReason.DIVISION_RETREATING, RejectReason.NOT_YOUR_DIVISION, RejectReason.MATCH_OVER,
  RejectReason.INVALID_ROUTE, // it came late and the division had walked on: the staff gives it again from where it is
]);

/**
 * What a measurement reads from outside, as `window.sandtable.measured`: how long the staff took
 * to answer each view, from handing it on to having the answer on the page; how long each drawing
 * of the map kept the page busy, painting included; and how many marches and halts the staff sent and how many of them were
 * refused, by reason. Only the last `MEASURED` times are kept.
 */
export interface Measured {
  answers: number[];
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

/** A staff that fails again so soon after a new start will not do better the next time. */
const STAFF_TRIAL_MS = 10_000;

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
  staff?(what: "broken" | "unstarted" | "forgotten"): void;
  /** The server refused us for good (faction taken, unknown match, ...). The session has stopped. */
  fatal?(e: ServerError): void;
  /** Every decoded message, after the store applied it. */
  message?(m: ServerMessage): void;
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
  /** When the staff last failed. */
  private staffFailed = -Infinity;
  private staffBroken = false;
  /**
   * Marches and halts of the staff whose results are still to come, with the tick they were to be
   * applied in, -1 until accepted. Nobody asked for them one by one.
   */
  private readonly quiet = new Map<number, number>();
  /** Changes of corps the staff gave while the connection was being replaced, with the match: they go with the next connection to it. */
  private held: { key: string; cmd: CommandCmd }[] = [];
  /** The tick of the last view handed to the staff, -1 before a snapshot. */
  private fed = -1;
  /** Where the plan of the match being played is kept. */
  private planKey = "";
  readonly measured: Measured = { answers: [], draws: [], marches: 0, refused: {} };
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

  /** Whether the match goes on without a staff: the plan cannot change until the page is reloaded. */
  get staffDown(): boolean {
    return this.staffBroken;
  }

  /**
   * Gives the staff an order of the player, a change of the plan. Returns its number, or 0 without
   * a connection or a staff. What became of it comes as a commandResult, like that of a command.
   */
  order(order: StaffCmd): number {
    if (this.state !== "open" || this.staffBroken) return 0;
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
    const key = this.planKey;
    this.staff.ask({ order: bytes }, (answer) => {
      if (ws !== this.ws) return this.keep(answer, key);
      // A change of corps is done when the server has applied it. The rest is done with the plan.
      const posting = order.case === "assignDivisions" && !answer.refusal && !answer.error;
      if (answer.refusal || answer.error) given(CommandStatus.REJECTED, answer.refusal);
      else if (!posting) given(CommandStatus.ACCEPTED);
      const plan = this.take(answer, key, posting ? seq : undefined);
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
    return this.send({ case: "command", value: { clientSeq: seq, cmd } }) ? seq : 0;
  }

  /**
   * Sends and saves what the staff gave, and returns the plan to draw. `key` is that of the match
   * it was asked in. `posting` is the number of the player's order that changed a corps: its command
   * goes by the same number.
   */
  private take(answer: Answer, key: string, posting?: number): StaffPlan | undefined {
    if (answer.error) this.staffFails(answer.error, !answer.unstarted);
    if (answer.forgotten) {
      console.warn("the saved plan is of no use:", answer.forgotten);
      this.events.staff?.("forgotten");
    }
    if (answer.commands) {
      for (const { cmd } of fromBinary(StaffCommandsSchema, answer.commands).commands) {
        if (cmd.case === "assignDivisions") this.command(cmd, posting);
        else if (cmd.case) {
          this.quiet.set(this.command(cmd), -1);
          this.measured.marches++;
        }
      }
    }
    if (answer.memory) this.opts.memory?.save(key, answer.memory);
    return answer.plan && fromBinary(StaffPlanSchema, answer.plan);
  }

  /**
   * An answer that came for a connection that is gone. The staff took it as said: what it saved
   * stands, and the changes of corps it gave out would be lost. The marches of corps it gives again
   * with the next view; a direct order goes as far as the server had it (docs/operations.md §8).
   */
  private keep(answer: Answer, key: string) {
    if (answer.memory) this.opts.memory?.save(key, answer.memory);
    if (!answer.commands) return;
    for (const { cmd } of fromBinary(StaffCommandsSchema, answer.commands).commands) {
      if (cmd.case === "assignDivisions") this.held.push({ key, cmd });
    }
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
      if (ran) this.opts.memory?.forget();
      this.events.staff?.(ran ? "broken" : "unstarted");
      return;
    }
    this.staffFailed = now;
    this.staff.restart();
    this.opts.memory?.reopen();
    this.reconnectNow();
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
    if (msg.case === "welcome") this.planKey = PlanMemory.key(msg.value.matchKey, msg.value.factionId);
    // A view that skips one is not handed on: the staff would follow a view that went wrong.
    if (msg.case === "snapshot") this.fed = Number(msg.value.tick);
    if (msg.case === "delta") {
      if (Number(msg.value.tick) !== this.fed + 1) {
        console.warn(`delta for tick ${msg.value.tick} after tick ${this.fed}: reconnecting`);
        return this.reconnectNow();
      }
      this.fed++;
    }
    const key = this.planKey;
    const memory = msg.case === "welcome" ? this.opts.memory?.open(key) : undefined;
    const asked = performance.now();
    this.staff.ask({ message: bytes, memory }, (answer) => {
      note(this.measured.answers, performance.now() - asked);
      if (ws !== this.ws) return this.keep(answer, key);
      const plan = this.take(answer, key);
      if (ws === this.ws) this.handle(m, plan); // else the staff failed, and all of it comes again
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
        s.snapshot(m.msg.value, plan);
        for (const { key, cmd } of this.held.splice(0)) if (key === this.planKey) this.command(cmd);
        break;
      case "delta":
        if (!s.delta(m.msg.value, plan)) {
          console.warn(`delta for tick ${m.msg.value.tick} after tick ${s.tick}: reconnecting`);
          this.reconnectNow();
          return;
        }
        for (const [seq, tick] of this.quiet) if (tick >= 0 && s.tick >= tick) this.quiet.delete(seq);
        break;
      case "matchStatus":
        s.setStatus(m.msg.value);
        break;
      case "commandResult": {
        // A march can come too late, when its division has just broken. The staff sees that in the
        // next view and goes on from there: nothing the player has to know.
        const r = m.msg.value;
        if (!this.quiet.has(r.clientSeq)) this.events.commandResult?.(r);
        else if (r.status === CommandStatus.ACCEPTED) this.quiet.set(r.clientSeq, Number(r.applyTick));
        else {
          this.quiet.delete(r.clientSeq);
          const why = RejectReason[r.reason] ?? String(r.reason);
          this.measured.refused[why] = (this.measured.refused[why] ?? 0) + 1;
          if (!EXPECTED.has(r.reason)) console.warn(`a march of the staff was refused: ${RejectReason[r.reason]}`);
        }
        break;
      }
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
