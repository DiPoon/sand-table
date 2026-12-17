import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ClientMessageSchema,
  CommandStatus,
  type CommandResult,
  ErrorCode,
  MatchPhase,
  RejectReason,
  ServerMessageSchema,
  type ClientMessage,
} from "./gen/sandtable/v1/sandtable_pb";
import { StaffCommandsSchema, StaffOrderSchema, StaffPlanSchema, Stance, TaskKind } from "./gen/sandtable/v1/staff_pb";
import { PlanMemory, type PlanStorage } from "./memory";
import { loadSession, Session, type SessionStorageLike } from "./net";
import type { ArmyOrder } from "./ops";
import type { Answer, Request } from "./staff-desk";
import type { StaffPort } from "./staff-link";
import { Store } from "./store";

class MemoryStorage implements SessionStorageLike, PlanStorage {
  m = new Map<string, string>();
  get length() {
    return this.m.size;
  }
  key(i: number) {
    return [...this.m.keys()][i] ?? null;
  }
  getItem(k: string) {
    return this.m.get(k) ?? null;
  }
  setItem(k: string, v: string) {
    this.m.set(k, v);
  }
  removeItem(k: string) {
    this.m.delete(k);
  }
}

// Just enough of a WebSocket for Session.
class FakeSocket {
  static all: FakeSocket[] = [];
  readyState = 0;
  binaryType = "blob";
  sent: ClientMessage[] = [];
  closedWith: number | undefined;
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(readonly url: string) {
    FakeSocket.all.push(this);
  }
  send(data: Uint8Array) {
    this.sent.push(fromBinary(ClientMessageSchema, data));
  }
  close(code?: number) {
    this.closedWith = code;
    this.readyState = 3;
  }
  // Test side.
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  deliver(init: Parameters<typeof create<typeof ServerMessageSchema>>[1]) {
    const bytes = toBinary(ServerMessageSchema, create(ServerMessageSchema, init));
    this.onmessage?.({ data: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) });
  }
  drop() {
    this.readyState = 3;
    this.onclose?.();
  }
}

const join = { matchId: "default", faction: "azure", playerName: "alice" };
const staticData = { dataHash: new Uint8Array([1]), provinces: [{ key: "p0" }], factions: [{ key: "azure" }] };

function welcomeAndSnapshot(ws: FakeSocket, token: string, tick: bigint) {
  ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: token, static: staticData } } });
  ws.deliver({ msg: { case: "snapshot", value: { tick, provinces: [{ id: 0, controller: 1, visible: true }] } } });
}

function hello(ws: FakeSocket) {
  const m = ws.sent[0]?.msg;
  if (m?.case !== "hello") throw new Error("first message is not Hello");
  return m.value;
}

describe("Session", () => {
  let storage: MemoryStorage;
  let store: Store;
  let session: Session;
  let fatal: ErrorCode[];
  let states: string[];

  beforeEach(() => {
    vi.useFakeTimers();
    FakeSocket.all = [];
    storage = new MemoryStorage();
    store = new Store();
    fatal = [];
    states = [];
    session = new Session(
      store,
      join,
      { url: "ws://x/ws", storage, retryMs: 2000, socket: (u) => new FakeSocket(u) as unknown as WebSocket },
      { fatal: (e) => fatal.push(e.code), state: (s) => states.push(s) },
    );
    session.start();
  });
  afterEach(() => {
    session.stop();
    vi.useRealTimers();
  });

  it("sends Hello, then saves the session token", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    const h = hello(ws);
    expect(h.protocolVersion).toBe(10);
    expect(h.faction).toBe("azure");
    expect(h.sessionToken).toBe("");
    welcomeAndSnapshot(ws, "tok1", 5n);
    expect(loadSession(storage)).toEqual({ ...join, token: "tok1" });
    expect(store.tick).toBe(5);
    expect(session.state).toBe("open");
  });

  it("rejoins with the saved token after a disconnect, every 2 seconds", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    ws.drop();
    expect(session.state).toBe("closed");
    vi.advanceTimersByTime(1999);
    expect(FakeSocket.all).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(FakeSocket.all).toHaveLength(2);
    // The server is still down.
    FakeSocket.all[1].drop();
    vi.advanceTimersByTime(2000);
    expect(FakeSocket.all).toHaveLength(3);
    const ws3 = FakeSocket.all[2];
    ws3.open();
    expect(hello(ws3).sessionToken).toBe("tok1");
  });

  it("reconnects at once when a delta skips a tick", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    ws.deliver({ msg: { case: "delta", value: { tick: 6n } } });
    expect(store.tick).toBe(6);
    expect(FakeSocket.all).toHaveLength(1);
    ws.deliver({ msg: { case: "delta", value: { tick: 8n } } });
    expect(store.tick).toBe(6);
    expect(ws.closedWith).toBe(1000);
    expect(FakeSocket.all).toHaveLength(2);
    // Messages still in flight on the old socket are ignored.
    ws.deliver({ msg: { case: "delta", value: { tick: 7n } } });
    expect(store.tick).toBe(6);
    const ws2 = FakeSocket.all[1];
    ws2.open();
    expect(hello(ws2).sessionToken).toBe("tok1");
    welcomeAndSnapshot(ws2, "tok1", 8n);
    expect(store.tick).toBe(8);
  });

  it("does not treat a quiet connection as dead", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    vi.advanceTimersByTime(60_000); // paused: no deltas for a minute
    expect(FakeSocket.all).toHaveLength(1);
    expect(session.state).toBe("open");
  });

  it("stops and forgets the session on a fatal error", () => {
    storage.setItem("sandtable.session", JSON.stringify({ ...join, token: "old" }));
    const ws = FakeSocket.all[0];
    ws.open();
    ws.deliver({ msg: { case: "error", value: { code: ErrorCode.FACTION_TAKEN, fatal: true } } });
    ws.drop();
    expect(fatal).toEqual([ErrorCode.FACTION_TAKEN]);
    expect(loadSession(storage)).toBeNull();
    vi.advanceTimersByTime(10_000);
    expect(FakeSocket.all).toHaveLength(1);
  });

  it("rejoins after the server shut down", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    ws.deliver({ msg: { case: "error", value: { code: ErrorCode.SERVER_SHUTDOWN, fatal: true } } });
    ws.drop();
    expect(fatal).toEqual([]);
    vi.advanceTimersByTime(2000);
    expect(FakeSocket.all).toHaveLength(2);
  });

  it("numbers commands", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    expect(session.command({ case: "haltDivision", value: { divisionId: 3 } })).toBe(1);
    expect(session.command({ case: "haltDivision", value: { divisionId: 4 } })).toBe(2);
    const cmds = ws.sent.slice(1).map((m) => (m.msg.case === "command" ? m.msg.value : null));
    expect(cmds.map((c) => c?.clientSeq)).toEqual([1, 2]);
    expect(cmds[1]?.cmd).toEqual({ case: "haltDivision", value: expect.objectContaining({ divisionId: 4 }) });
  });

  it("does not send while disconnected", () => {
    expect(session.send({ case: "setPause", value: { paused: true } })).toBe(false);
  });
});

/** Answers when the test says so. */
class FakeStaff implements StaffPort {
  asked: Request[] = [];
  private waiting: ((answer: Answer) => void)[] = [];
  closed = false;
  ask(request: Request, done: (answer: Answer) => void) {
    this.asked.push(request);
    this.waiting.push(done);
  }
  close() {
    this.closed = true;
  }
  /** Answers the oldest request. */
  answer({ plan, commands, ...rest }: Omit<Answer, "plan" | "commands"> & {
    plan?: MessageInitShape<typeof StaffPlanSchema>;
    commands?: NonNullable<MessageInitShape<typeof StaffCommandsSchema>["commands"]>;
  } = {}) {
    this.waiting.shift()!({
      ...rest,
      plan: plan && toBinary(StaffPlanSchema, create(StaffPlanSchema, plan)),
      commands: commands && toBinary(StaffCommandsSchema, create(StaffCommandsSchema, { commands })),
    });
  }
  get waits() {
    return this.waiting.length;
  }
}

describe("Session with the staff", () => {
  const RUNNING = { phase: MatchPhase.RUNNING, speed: 1 };
  const PAUSED = { ...RUNNING, paused: true };
  const march = (divisionId: number) => ({ cmd: { case: "marchDivision" as const, value: { divisionId, path: [0] } } });
  const corps = (...divisionIds: number[]) => ({ divisionIds, newCorps: true });
  const assign = (...ids: number[]) => ({ cmd: { case: "assignDivisions" as const, value: corps(...ids) } });
  const start = { case: "startOperations", value: { armyId: 1 } } as const;
  let storage: MemoryStorage;
  let store: Store;
  let staff: FakeStaff;
  let session: Session;
  let results: Pick<CommandResult, "clientSeq" | "status" | "reason">[];
  let trouble: string[];

  function connect() {
    store = new Store();
    staff = new FakeStaff();
    results = [];
    trouble = [];
    session = new Session(
      store,
      join,
      {
        url: "ws://x/ws", storage, staff, memory: new PlanMemory(storage),
        socket: (u) => new FakeSocket(u) as unknown as WebSocket,
      },
      { commandResult: ({ clientSeq, status, reason }) => results.push({ clientSeq, status, reason }), staff: (w) => trouble.push(w) },
    );
    session.start();
    return FakeSocket.all.at(-1)!;
  }

  /** Joins a match at tick 5. */
  function enter(ws: FakeSocket, status: object, matchKey = "m1", plan: MessageInitShape<typeof StaffPlanSchema> = {}) {
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status, matchKey } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
    staff.answer();
    staff.answer({ plan });
  }
  const sent = (ws: FakeSocket) => ws.sent.flatMap((m) => (m.msg.case === "command" ? [m.msg.value] : []));
  const delta = (ws: FakeSocket, tick: bigint) => ws.deliver({ msg: { case: "delta", value: { tick } } });

  beforeEach(() => {
    vi.useFakeTimers();
    FakeSocket.all = [];
    storage = new MemoryStorage();
  });
  afterEach(() => {
    session.stop();
    vi.useRealTimers();
  });

  it("shows a view only together with the plan that fits it, and sends what the staff gives for it", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const { message } = staff.asked[1];
    expect(fromBinary(ServerMessageSchema, message!).msg.case).toBe("snapshot");
    delta(ws, 6n);
    delta(ws, 7n);
    expect(store.tick).toBe(5);
    staff.answer({ plan: { divisions: [{ id: 1, path: [0], waypoints: [0] }] }, commands: [march(1)] });
    expect([store.tick, store.division(1)?.waypoints]).toEqual([6, [0]]);
    expect(sent(ws).map((c) => c.cmd.case)).toEqual(["marchDivision"]);
    // Answers that come after the connection was lost belong to the past.
    ws.drop();
    staff.answer({ plan: {}, commands: [march(1)] });
    expect(store.tick).toBe(6);
    expect(sent(ws)).toHaveLength(1);
  });

  it("passes every order on as it was given", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const orderId = 2n ** 63n + 1n;
    const orders: ArmyOrder[] = [
      { case: "queueOrder", value: { armyId: 1, orderId, task: { kind: TaskKind.DESTROY, provinces: [0] } } },
      { case: "queueOrder", value: { armyId: 1, orderId: orderId + 2n, task: { kind: TaskKind.OCCUPY, provinces: [2, 3, 5] } } },
      { case: "replaceOrder", value: { armyId: 1, orderId, task: { kind: TaskKind.FRONT, provinces: [4] } } },
      { case: "stopOperations", value: { armyId: 1 } },
      { case: "moveArmy", value: { armyId: 1, destination: 0 } },
      { case: "createField", value: { armyId: 1 } },
      { case: "attachCorps", value: { armyId: 1, field: 0 } },
      { case: "assignSector", value: { armyId: 2 ** 30, province: 0, corps: 1 } },
      { case: "disbandField", value: { armyId: 2 ** 30 } },
      { case: "cancelOrders", value: { armyId: 1 } },
      { case: "setStance", value: { armyId: 1, stance: Stance.AGGRESSIVE } },
    ];
    for (const order of orders) session.order(order);
    expect(staff.asked.slice(2).map((r) => fromBinary(StaffOrderSchema, r.order!).order)).toMatchObject(orders);
    expect(sent(ws)).toEqual([]); // none of it is the server's business
  });

  it("tells what became of an order before the plan changes, and takes none without a match", () => {
    const ws = connect();
    enter(ws, RUNNING);
    let known = 0;
    store.subscribe((c) => { if (c === "plan") known = results.length; });
    expect([session.order(start), session.move(1, 0)]).toEqual([1, 2]);
    staff.answer({ refusal: 0, plan: {} });
    expect(known).toBe(1);
    staff.answer({ refusal: RejectReason.NO_PATH });
    ws.deliver({ msg: { case: "matchStatus", value: { ...RUNNING, defeats: [{ factionId: 1 }] } } });
    staff.answer();
    session.order(start);
    expect(staff.waits).toBe(0);
    return Promise.resolve().then(() => {
      expect(results).toEqual([
        { clientSeq: 1, status: CommandStatus.ACCEPTED, reason: 0 },
        { clientSeq: 2, status: CommandStatus.REJECTED, reason: RejectReason.NO_PATH },
        { clientSeq: 3, status: CommandStatus.REJECTED, reason: RejectReason.MATCH_OVER },
      ]);
      ws.drop();
      expect(session.order(start)).toBe(0);
    });
  });

  it("leaves everything with the staff while the match is paused, and asks for it once it flows, whoever resumed it", () => {
    const ws = connect();
    enter(ws, PAUSED);
    session.order(start);
    session.move(1, 0);
    expect(staff.asked.map((r) => r.send)).toEqual([false, false, false, false]);
    staff.answer({ refusal: 0, plan: {} });
    staff.answer({ refusal: 0, plan: {} });
    ws.deliver({ msg: { case: "matchStatus", value: RUNNING } });
    expect(staff.asked.at(-1)!.send).toBe(true);
    staff.answer({ commands: [march(1)], plan: {} });
    expect(sent(ws)).toHaveLength(1);
    expect(store.status?.paused).toBe(false);
    ws.deliver({ msg: { case: "matchStatus", value: PAUSED } });
    expect(staff.asked.at(-1)!.send).toBe(false);
  });

  it("keeps the results of marches to itself, and gives those of the player's own orders", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const seq = session.order({ case: "assignDivisions", value: { ...corps(1), armyId: 0 } });
    staff.answer({ refusal: 0, plan: {}, commands: [assign(1), march(1)] });
    expect(results).toEqual([]); // not done before the server has applied it
    const [posting, way] = sent(ws);
    expect(posting).toMatchObject({ clientSeq: seq, cmd: { case: "assignDivisions" } });
    const refuse = (clientSeq: number, reason: RejectReason) =>
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.REJECTED, reason } } });
    refuse(way.clientSeq, RejectReason.DIVISION_RETREATING);
    expect(results).toEqual([]);
    refuse(seq, RejectReason.CORPS_FULL);
    expect(results).toEqual([{ clientSeq: seq, status: CommandStatus.REJECTED, reason: RejectReason.CORPS_FULL }]);
  });

  it("numbers changes of corps left over from before a reload, as it will send them", () => {
    const ws = connect();
    enter(ws, PAUSED, "m1", { unsent: [corps(1)] });
    expect(store.plans.founding()).toBe(1);
    ws.deliver({ msg: { case: "matchStatus", value: RUNNING } });
    staff.answer({ commands: [assign(1)], plan: {} });
    const [{ clientSeq }] = sent(ws);
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.REJECTED } } });
    expect(store.plans.rejected(clientSeq)).toBe(true);
  });

  it("never fills the queue of the server, and goes on with the next tick", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const many = Array.from({ length: 300 }, (_, i) => march(i));
    session.command({ case: "haltDivision", value: { divisionId: 1 } });
    delta(ws, 6n);
    staff.answer({ commands: many, plan: {} });
    session.order(start);
    staff.answer({ refusal: 0, commands: [...many, assign(1)], plan: {} });
    expect(sent(ws)).toHaveLength(1 + 200 + 1); // a change of corps goes all the same
    delta(ws, 7n);
    staff.answer({ commands: many.slice(200), plan: {} });
    expect(sent(ws)).toHaveLength(302);
  });

  it("goes on from what it saved of the same match and faction, and from nothing in another match", () => {
    const memory = new Uint8Array([1, 2, 255]);
    let ws = connect();
    enter(ws, RUNNING);
    expect(staff.asked[0].memory).toBeUndefined();
    delta(ws, 6n);
    staff.answer({ plan: {}, memory });
    session.stop(); // as when the page goes
    expect(staff.closed).toBe(true);

    ws = connect();
    enter(ws, RUNNING);
    expect(staff.asked[0].memory).toEqual(memory);
    expect(staff.asked[1].memory).toBeUndefined();
    // A rematch comes over the same connection.
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, static: staticData, matchKey: "m2" } } });
    expect(staff.asked[2].memory).toBeUndefined();
    staff.answer();
    // The staff itself remembers across a lost connection.
    ws.drop();
    vi.advanceTimersByTime(2000);
    enter(FakeSocket.all.at(-1)!, RUNNING, "m2");
    expect(staff.asked.at(-2)!.memory).toBeUndefined();
  });

  it("goes on showing the match when the staff breaks, and says so once", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    staff.answer({ error: "trap" });
    delta(ws, 7n);
    staff.answer({ error: "trap" });
    const seq = session.order(start);
    staff.answer({ error: "trap" });
    expect(store.tick).toBe(7);
    expect(trouble).toEqual(["broken"]);
    expect(results).toEqual([{ clientSeq: seq, status: CommandStatus.REJECTED, reason: 0 }]);
  });
});
