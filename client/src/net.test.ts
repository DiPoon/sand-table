import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ClientMessageSchema,
  CommandStatus,
  type CommandResult,
  ErrorCode,
  Facility,
  MatchPhase,
  RejectReason,
  ServerMessageSchema,
  type ClientMessage,
} from "./gen/sandtable/v1/sandtable_pb";
import { CancelStage, StaffCommandsSchema, StaffOrderSchema, StaffPlanSchema, TaskKind } from "./gen/sandtable/v1/staff_pb";
import { MOST_KEPT, here, Line, LINE_SEQ, type Told } from "./line";
import { BEHIND_MS, deltaTick, loadSession, saveSession, RETRY_MS, Session, type SessionStorageLike, STOP_MS } from "./net";
import type { ArmyOrder } from "./ops";
import type { Answer, Request } from "./staff-desk";
import { NO_STAFF, type StaffPort } from "./staff-link";
import { Store } from "./store";

class MemoryStorage implements SessionStorageLike {
  m = new Map<string, string>();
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
  /** The server says once a second that it is there. */
  silent = false;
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
    setInterval(() => { if (!this.silent && this.readyState === 1) this.deliver({ msg: { case: "alive", value: {} } }); }, 1000);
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

describe("deltaTick", () => {
  const bytes = (msg: MessageInitShape<typeof ServerMessageSchema>["msg"]) => toBinary(ServerMessageSchema, create(ServerMessageSchema, { msg }));

  it("reads the tick of a delta, whatever else is in it", () => {
    for (const tick of [1n, 127n, 128n, 13_407n, 2n ** 40n]) {
      expect(deltaTick(bytes({ case: "delta", value: { tick } }))).toBe(Number(tick));
      expect(deltaTick(bytes({ case: "delta", value: { tick, provinces: [{ id: 3 }], divisions: Array.from({ length: 300 }, (_, id) => ({ id })) } }))).toBe(Number(tick));
    }
  });

  it("leaves the rest to be decoded", () => {
    expect(deltaTick(bytes({ case: "snapshot", value: { tick: 7n } }))).toBeNull();
    expect(deltaTick(bytes({ case: "matchStatus", value: { tick: 7n } }))).toBeNull();
    expect(deltaTick(bytes({ case: "alive", value: {} }))).toBeNull();
    expect(deltaTick(bytes({ case: "delta", value: { provinces: [{ id: 3 }] } }))).toBeNull(); // no tick
    const whole = bytes({ case: "delta", value: { tick: 300n, divisions: [{ id: 1 }] } });
    for (let n = 0; n < whole.length; n++) expect(deltaTick(whole.subarray(0, n))).toBeNull();
  });
});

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
      { url: "ws://x/ws", storage, retryMs: 2000, line: here(NO_STAFF, (u) => new FakeSocket(u) as unknown as WebSocket) },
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
    expect(h.protocolVersion).toBe(26);
    expect(h.faction).toBe("azure");
    expect(h.sessionToken).toBe("");
    welcomeAndSnapshot(ws, "tok1", 5n);
    expect(loadSession(storage)).toEqual({ ...join, token: "tok1" });
    expect(store.tick).toBe(5);
    expect(session.state).toBe("open");
  });

  it("looks for an opponent with a token of its own, the same one until it is in, and comes back as anybody else", () => {
    session.stop();
    FakeSocket.all = [];
    saveSession(storage, { ...join, token: "of another match" });
    const seek = { matchId: "default", faction: "", playerName: "alice", versus: true };
    session = new Session(store, seek, { url: "ws://x/ws", storage, retryMs: 2000, line: here(NO_STAFF, (u) => new FakeSocket(u) as unknown as WebSocket) });
    session.start();
    FakeSocket.all[0].open();
    const first = hello(FakeSocket.all[0]);
    expect(first).toMatchObject({ versus: true, faction: "" });
    expect(first.sessionToken).toMatch(/^[0-9a-f]{32}$/);
    FakeSocket.all[0].drop(); // before there was an answer
    vi.advanceTimersByTime(2000);
    FakeSocket.all[1].open();
    expect(hello(FakeSocket.all[1]), "or it would be its own opponent").toMatchObject({ versus: true, sessionToken: first.sessionToken });
    welcomeAndSnapshot(FakeSocket.all[1], "tok1", 5n);
    FakeSocket.all[1].drop();
    vi.advanceTimersByTime(2000);
    FakeSocket.all[2].open();
    expect(hello(FakeSocket.all[2])).toMatchObject({ versus: false, faction: "azure", sessionToken: "tok1" });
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

  it("joins again when the server falls silent, though the socket says nothing", () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const ws = FakeSocket.all[0];
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "tok1", static: staticData } } });
    ws.silent = true;
    vi.advanceTimersByTime(60_000); // the first snapshot may be long in coming
    expect(FakeSocket.all).toHaveLength(1);
    ws.silent = false;
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    vi.advanceTimersByTime(60_000); // paused: no deltas for a minute
    expect([FakeSocket.all.length, session.state, store.tick]).toEqual([1, "open", 5]);
    ws.silent = true;
    vi.advanceTimersByTime(4000);
    expect(FakeSocket.all).toHaveLength(1);
    vi.advanceTimersByTime(1000);
    expect([FakeSocket.all.length, ws.closedWith, session.state]).toEqual([2, 1000, "connecting"]);
    const next = FakeSocket.all[1];
    next.open();
    expect(hello(next).sessionToken).toBe("tok1");
  });

  it("does not blame the server when the page itself was frozen", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    ws.silent = true;
    vi.setSystemTime(Date.now() + 60_000); // no timer ran meanwhile
    vi.advanceTimersByTime(4000);
    expect(FakeSocket.all).toHaveLength(1);
    ws.deliver({ msg: { case: "delta", value: { tick: 6n } } }); // what had come meanwhile
    vi.advanceTimersByTime(4000);
    expect([FakeSocket.all.length, store.tick]).toEqual([1, 6]);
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

  it("keeps the token for the nation a partner was moved to while it was away", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    ws.drop();
    vi.advanceTimersByTime(2000);
    const back = FakeSocket.all[1];
    back.open();
    back.deliver({ msg: { case: "error", value: { code: ErrorCode.UNKNOWN_FACTION, fatal: true } } });
    back.drop();
    expect(fatal).toEqual([ErrorCode.UNKNOWN_FACTION]);
    const again = new Session(new Store(), { ...join, faction: "moved", beside: true }, { url: "ws://x/ws", storage, line: here(NO_STAFF, (u) => new FakeSocket(u) as unknown as WebSocket) });
    again.start();
    const there = FakeSocket.all.at(-1)!;
    there.open();
    expect(hello(there)).toMatchObject({ faction: "moved", sessionToken: "tok1", beside: true });
    void again.stop();
  });

  it("forgets the seat of a search for an opponent that was given up", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "tok1", static: staticData, status: { searchLeftMs: 5000 } } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1, visible: true }] } } });
    expect(loadSession(storage)).toMatchObject({ sought: true });
    ws.drop();
    vi.advanceTimersByTime(2000);
    const back = FakeSocket.all[1];
    back.open();
    back.deliver({ msg: { case: "error", value: { code: ErrorCode.UNKNOWN_FACTION, fatal: true } } });
    back.drop();
    expect(fatal).toEqual([ErrorCode.UNKNOWN_FACTION]);
    expect(loadSession(storage)).toBeNull(); // or a reload would say again that it was given up
  });

  const taken = (ws: FakeSocket) => {
    ws.open();
    ws.deliver({ msg: { case: "error", value: { code: ErrorCode.FACTION_TAKEN, fatal: true } } });
    ws.drop();
  };

  it("goes on trying a first join whose welcome was lost, until the server lets the lost connection go", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    ws.drop(); // the server may have seated us
    for (let i = 1; i <= 25; i++) {
      vi.advanceTimersByTime(2000);
      taken(FakeSocket.all[i]);
    }
    expect(fatal).toEqual([]);
    vi.advanceTimersByTime(2000);
    const back = FakeSocket.all[26];
    back.open();
    expect(hello(back).sessionToken).toBe("");
    welcomeAndSnapshot(back, "tok1", 5n);
    expect(session.state).toBe("open");
    // Let in, there is no doubt any more: who has the faction now is another, or another window of ours.
    back.deliver({ msg: { case: "error", value: { code: ErrorCode.FACTION_TAKEN, fatal: true } } });
    back.drop();
    vi.advanceTimersByTime(2000);
    taken(FakeSocket.all[27]);
    expect(fatal).toEqual([ErrorCode.FACTION_TAKEN]);
  });

  it("does not take its place back from another window, and gets in again once that one is gone", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    ws.deliver({ msg: { case: "error", value: { code: ErrorCode.FACTION_TAKEN, fatal: true } } });
    ws.drop();
    expect(fatal).toEqual([]);
    vi.advanceTimersByTime(2000);
    const next = FakeSocket.all[1];
    next.open();
    expect(hello(next).sessionToken).toBe("");
    welcomeAndSnapshot(next, "tok2", 9n);
    expect([session.state, store.tick, loadSession(storage)?.token]).toEqual(["open", 9, "tok2"]);
    // The other window is still there this time.
    next.deliver({ msg: { case: "error", value: { code: ErrorCode.FACTION_TAKEN, fatal: true } } });
    next.drop();
    vi.advanceTimersByTime(2000);
    taken(FakeSocket.all[2]);
    expect(fatal).toEqual([ErrorCode.FACTION_TAKEN]);
  });

  it("says that the faction is taken when it still is a minute after the lost welcome", () => {
    FakeSocket.all[0].open();
    FakeSocket.all[0].drop();
    for (let i = 1; i <= 40 && !fatal.length; i++) {
      vi.advanceTimersByTime(2000);
      taken(FakeSocket.all[i]);
    }
    expect(fatal).toEqual([ErrorCode.FACTION_TAKEN]);
    expect(FakeSocket.all.length).toBe(32);
    vi.advanceTimersByTime(10_000);
    expect(FakeSocket.all.length).toBe(32);
  });

  it("does not mind being told on the connection it gave up that its place was taken over: that was itself", () => {
    const old = FakeSocket.all[0];
    old.open();
    welcomeAndSnapshot(old, "tok1", 5n);
    old.silent = true;
    vi.advanceTimersByTime(5000); // the network was only slow: the server still has the old connection
    const next = FakeSocket.all[1];
    next.open();
    welcomeAndSnapshot(next, "tok2", 6n);
    old.deliver({ msg: { case: "error", value: { code: ErrorCode.FACTION_TAKEN, fatal: true } } });
    old.drop();
    vi.advanceTimersByTime(4000);
    expect([fatal, session.state, FakeSocket.all.length]).toEqual([[], "open", 2]);
    expect(loadSession(storage)?.token).toBe("tok2");
    // Nor is the new one ended by that error when it goes later.
    next.drop();
    vi.advanceTimersByTime(2000);
    expect([fatal, FakeSocket.all.length]).toEqual([[], 3]);
  });

  it("does not doubt who has the faction when no Hello of ours went out", () => {
    FakeSocket.all[0].drop(); // never opened
    vi.advanceTimersByTime(2000);
    taken(FakeSocket.all[1]);
    expect(fatal).toEqual([ErrorCode.FACTION_TAKEN]);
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

  it("does not ask to lead a nation together once its player has moved to another", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    const seats = ["alice", "bob"].map((name, i) => ({ seat: i + 1, name, present: true }));
    ws.deliver({ msg: { case: "charges", value: { tick: 5n, seats, commander: 1, actingCommander: 1, actingPersonnel: 1, works: 1 } } });
    const factions = [{ id: 1, key: "other" }];
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, seat: 1, sessionToken: "tok1", matchKey: "m1", static: { factions } } } });
    ws.drop();
    vi.advanceTimersByTime(2000);
    const back = FakeSocket.all[1];
    back.open();
    expect(hello(back)).toMatchObject({ faction: "other", beside: false });
  });

  it("says that it waits to be let in, once a server that was started again holds it for the other", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "tok1", 5n);
    vi.advanceTimersByTime(1000);
    expect(session.asking, "the match is joined").toBe(false);
    const seats = ["alice", "bob"].map((name, i) => ({ seat: i + 1, name, present: true }));
    ws.deliver({ msg: { case: "charges", value: { tick: 5n, seats, commander: 1, actingCommander: 1, actingPersonnel: 1, works: 1 } } });
    ws.drop();
    vi.advanceTimersByTime(2000);
    const back = FakeSocket.all[1];
    back.open();
    expect(hello(back).beside).toBe(true);
    expect(session.asking).toBe(false);
    vi.advanceTimersByTime(1000);
    expect([session.asking, states.at(-1)]).toEqual([true, "connecting"]);
    back.drop();
    expect(session.asking, "the server is gone").toBe(false);
    vi.advanceTimersByTime(2000);
    const again = FakeSocket.all[2];
    again.open();
    vi.advanceTimersByTime(1000);
    expect(session.asking).toBe(true);
    welcomeAndSnapshot(again, "tok2", 5n);
    expect([session.asking, session.letIn, session.state]).toEqual([false, false, "open"]);
  });

  it("numbers commands", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    expect(session.command({ case: "haltDivision", value: { divisionId: 3 } }), "there is nothing to command yet").toBe(0);
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    expect(session.command({ case: "haltDivision", value: { divisionId: 3 } })).toBe(2);
    expect(session.command({ case: "haltDivision", value: { divisionId: 4 } })).toBe(3);
    const cmds = ws.sent.slice(1).map((m) => (m.msg.case === "command" ? m.msg.value : null));
    expect(cmds.map((c) => c?.clientSeq)).toEqual([2, 3]);
    expect(cmds[1]?.cmd).toEqual({ case: "haltDivision", value: expect.objectContaining({ divisionId: 4 }) });
  });

  it("says when the corps of a command was founded", () => {
    const ws = FakeSocket.all[0];
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }], armies: [{ id: 2, place: 2, founded: 4n }] } } });
    const at = (cmd: { value?: unknown } | undefined) => (cmd?.value as { armyFounded: bigint }).armyFounded;
    session.command({ case: "setCommander", value: { armyId: 2, commander: 1 } });
    session.command({ case: "raise", value: { province: 0, unitType: 0, armyId: 2, count: 1 } });
    session.command({ case: "raise", value: { province: 0, unitType: 0, armyId: 0, count: 1 } });
    const cmds = ws.sent.slice(1).map((m) => (m.msg.case === "command" ? m.msg.value.cmd : undefined));
    expect(cmds.map(at)).toEqual([4n, 4n, 0n]);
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
  restarts = 0;
  ask(request: Request, done: (answer: Answer) => void) {
    this.asked.push(request);
    this.waiting.push(done);
  }
  restart() {
    this.restarts++;
    this.waiting = [];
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
  const dissolve = (armyId: number) => ({ cmd: { case: "dissolveCorps" as const, value: { armyId } } });
  const start = { case: "startOperations", value: { armyId: 1 } } as const;
  let storage: MemoryStorage;
  let store: Store;
  let staff: FakeStaff;
  let session: Session;
  let results: Pick<CommandResult, "clientSeq" | "status" | "reason">[];
  let trouble: string[];

  function connect(beside = false) {
    store = new Store();
    staff = new FakeStaff();
    results = [];
    trouble = [];
    session = new Session(
      store,
      { ...join, beside },
      {
        url: "ws://x/ws", storage,
        line: here(staff, (u) => new FakeSocket(u) as unknown as WebSocket),
      },
      { commandResult: ({ clientSeq, status, reason }) => results.push({ clientSeq, status, reason }), staff: (w, n) => trouble.push(n ? `${w} ${n}` : w) },
    );
    session.start();
    return FakeSocket.all.at(-1)!;
  }

  /** Joins a match at tick 5. */
  function enter(ws: FakeSocket, status: object, matchKey = "m1", plan: MessageInitShape<typeof StaffPlanSchema> = {}, serial = 0) {
    ws.open();
    const keptPlans = serial ? { serial, plans: new Uint8Array([9]) } : undefined;
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status, matchKey, keptPlans } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
    staff.answer();
    staff.answer({ plan });
  }
  /** The works and sends that the staff was told do not come. */
  const dropped = () => staff.asked.flatMap((r) => (r.dropped ?? []).flatMap((bytes) => {
    const { order } = fromBinary(StaffOrderSchema, bytes);
    return order.case === "droppedCommand" ? [order.value.command?.cmd.case] : [];
  }));
  const begun = () => staff.asked.map((r) => !!r.begins);
  const sent = (ws: FakeSocket) => ws.sent.flatMap((m) => (m.msg.case === "command" ? [m.msg.value] : []));
  const delta = (ws: FakeSocket, tick: bigint) => ws.deliver({ msg: { case: "delta", value: { tick } } });
  const kept = (n: number, decided = true) => ({ plans: new Uint8Array([n]), decided });
  /** What went to the server to keep: the number of the last decision, and the plans. */
  const keeps = (ws: FakeSocket) => ws.sent.flatMap((m) => (m.msg.case === "keepPlans" ? [[m.msg.value.serial, ...m.msg.value.plans]] : []));

  beforeEach(() => {
    vi.useFakeTimers();
    FakeSocket.all = [];
    storage = new MemoryStorage();
  });
  afterEach(() => {
    session.stop();
    vi.useRealTimers();
  });

  it("begins the plans with the first snapshot of a match that the server keeps none of, and has them kept at once", () => {
    let ws = connect();
    ws.open();
    const welcome = (matchKey: string, keptPlans?: { serial: number; plans: Uint8Array<ArrayBuffer> }) =>
      ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: PAUSED, matchKey, keptPlans } } });
    const snapshot = () => ws.deliver({ msg: { case: "snapshot", value: { tick: 5n } } });
    const again = () => {
      ws.drop();
      vi.advanceTimersByTime(2000);
      ws = FakeSocket.all.at(-1)!;
      ws.open();
      staff.asked = [];
    };
    welcome("m1");
    snapshot();
    delta(ws, 6n);
    expect(begun()).toEqual([false, true, false]);
    staff.answer();
    staff.answer({ plan: {}, keep: kept(1) });
    staff.answer();
    expect(keeps(ws)).toEqual([[0, 1]]);

    // Lost on the way: there is nothing yet to come back to.
    again();
    welcome("m1");
    snapshot();
    expect(begun()).toEqual([false, true]);
    // There is, or was: emptied ones, too, are no beginning.
    for (const plans of [[1], []]) {
      again();
      welcome("m1", { serial: 0, plans: new Uint8Array(plans) });
      snapshot();
      expect(begun(), `${plans}`).toEqual([false, false]);
    }
    // The next match in the same connection.
    staff.asked = [];
    welcome("m2");
    snapshot();
    expect(begun()).toEqual([false, true]);
    // Everybody gets another snapshot when the host picks a time limit: only the first one begins the plans.
    snapshot();
    expect(begun()).toEqual([false, true, false]);
    expect(trouble).toEqual([]);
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

  it("keeps the whole map from the staff, and sends nothing more that it gives, until the next match", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const whole = (tick: bigint) =>
      ws.deliver({ msg: { case: "snapshot", value: { tick, whole: true, provinces: [{ id: 0, controller: 2 }], divisions: [{ id: 7, faction: 2 }] } } });
    /** What the staff was told since. */
    const heard = () => staff.asked.map(({ message, order }) => order ? "order" : message && fromBinary(ServerMessageSchema, message).msg.case);
    delta(ws, 6n);
    staff.answer({ plan: {}, keep: kept(1, false) });
    delta(ws, 7n);
    staff.answer({ plan: {}, keep: kept(2, false) }); // waits for its second
    delta(ws, 8n);
    const before = ws.sent.length;
    const told = staff.asked.length;
    whole(8n);
    delta(ws, 9n);
    ws.deliver({ msg: { case: "matchStatus", value: { ...PAUSED, tick: 9n } } });
    expect(heard().slice(told)).toEqual([undefined, undefined, undefined]);
    // The page is told in turn: what came before the whole map is still being answered.
    expect([store.tick, store.whole]).toEqual([7, false]);
    staff.answer({ plan: {}, commands: [march(1)], keep: kept(3) });
    expect([store.tick, store.whole]).toEqual([8, false]);
    staff.answer({ plan: {}, commands: [march(1)], keep: kept(4) });
    expect([store.tick, store.whole, store.divisions.map((d) => d.id)]).toEqual([8, true, [7]]);
    staff.answer({ error: "it stopped" }); // nobody needs it
    staff.answer();
    expect([store.tick, store.status?.paused, trouble]).toEqual([9, true, []]);
    vi.advanceTimersByTime(5000);
    session.leave();
    expect([FakeSocket.all.length, ws.sent.length]).toEqual([1, before]);

    // The next match has its fog and its staff again.
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m2" } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 0n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
    expect(heard().slice(-2)).toEqual(["welcome", "snapshot"]);
    staff.answer();
    staff.answer({ plan: {}, commands: [march(1)] });
    expect([store.whole, sent(ws).length]).toEqual([false, 1]);
  });

  it("leaves to the player what the player builds, until the staff has seen it", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const build = (level: number, ...provinces: number[]) => ({ cmd: { case: "build" as const, value: { facility: Facility.FACTORY, provinces, level } } });
    const rail = (level: number, ...route: number[]) => ({ cmd: { case: "buildRail" as const, value: { route, level } } });
    session.command(build(3, 7).cmd);
    session.command(rail(3, 1, 2).cmd);
    delta(ws, 6n);
    // The staff did not know yet. Its own would bring the goal of the player down to 1.
    staff.answer({ plan: {}, commands: [build(1, 7), build(1, 8), rail(1, 2, 1)] });
    const levels = () => sent(ws).map(({ cmd }) => (cmd.case === "build" || cmd.case === "buildRail") && cmd.value.level);
    expect(levels()).toEqual([3, 3, 1]);
    // However long the server takes: until a view has it.
    for (const tick of [7n, 8n, 9n]) {
      delta(ws, tick);
      // It is told with the next view, so that it does not take the player's work for its own.
      if (tick === 7n) expect(dropped()).toEqual(["build", "buildRail"]);
      staff.answer({ plan: {}, commands: [build(1, 7)] });
    }
    expect(levels()).toEqual([3, 3, 1]);
    const [{ clientSeq }] = sent(ws);
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.ACCEPTED, applyTick: 11n } } });
    delta(ws, 10n);
    staff.answer({ plan: {}, commands: [build(1, 7)] });
    delta(ws, 11n);
    staff.answer({ plan: {}, commands: [build(2, 7)] });
    expect(levels()).toEqual([3, 3, 1, 2]);
    // What the server refuses is told as well.
    const told = dropped().length;
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: sent(ws).at(-1)!.clientSeq, status: CommandStatus.REJECTED, reason: RejectReason.INVALID_SITE } } });
    delta(ws, 12n);
    expect(dropped()).toHaveLength(told + 1);
    // So is a send, which it would wait for: in the lobby the server takes none.
    staff.answer({ plan: {}, commands: [{ cmd: { case: "send", value: { path: [1, 2], amount: 5n } } }] });
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: sent(ws).at(-1)!.clientSeq, status: CommandStatus.REJECTED, reason: RejectReason.MATCH_NOT_STARTED } } });
    delta(ws, 13n);
    expect(dropped().at(-1)).toBe("send");
  });

  it("tells the staff of all that was refused at once, with the next view: it writes its whole plan for each request", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const send = (amount: bigint) => ({ cmd: { case: "send" as const, value: { path: [1, 2], amount } } });
    delta(ws, 6n);
    staff.answer({ plan: {}, commands: [send(1n), send(2n), send(3n)] });
    const asked = staff.asked.length;
    const [first, ...rest] = sent(ws).map(({ clientSeq }) => ({ msg: { case: "commandResult" as const, value: { clientSeq, status: CommandStatus.REJECTED, reason: RejectReason.SENDS_FULL } } }));
    ws.deliver(first);
    rest.forEach((r) => ws.deliver(r));
    expect(staff.asked).toHaveLength(asked);
    delta(ws, 7n);
    expect(staff.asked).toHaveLength(asked + 1);
    expect(dropped()).toEqual(["send", "send", "send"]);
    staff.answer({});
    delta(ws, 8n);
    expect(dropped()).toHaveLength(3); // once each
  });

  it("does not tell a staff that starts over what the one before it ordered in vain", () => {
    let ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    staff.answer({ plan: {}, commands: [{ cmd: { case: "send", value: { path: [1, 2], amount: 5n } } }] });
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: sent(ws)[0].clientSeq, status: CommandStatus.REJECTED, reason: RejectReason.SENDS_FULL } } });
    ws.drop();
    vi.advanceTimersByTime(2000);
    ws = FakeSocket.all.at(-1)!;
    enter(ws, RUNNING);
    delta(ws, 6n);
    expect(dropped()).toEqual([]);
  });

  it("sends no products on their way before the match starts, and tells the staff so", () => {
    const ws = connect();
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: { phase: MatchPhase.LOBBY }, matchKey: "m1" } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    staff.answer();
    const send = { cmd: { case: "send" as const, value: { path: [1, 2], amount: 5n } } };
    staff.answer({ plan: {}, commands: [send] });
    expect(sent(ws)).toEqual([]);
    ws.deliver({ msg: { case: "matchStatus", value: { ...RUNNING } } });
    expect(dropped()).toEqual(["send"]);
    staff.answer({});
    delta(ws, 6n);
    staff.answer({ plan: {}, commands: [send] });
    expect(sent(ws).map((c) => c.cmd.case)).toEqual(["send"]);
    expect(dropped()).toHaveLength(1);
  });

  it("leaves to the player what the player built before it joined again, too, until a view has it", () => {
    const ws = connect();
    ws.open();
    const build = (level: number, ...provinces: number[]) => ({ cmd: { case: "build" as const, value: { facility: Facility.FACTORY, provinces, level } } });
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1", pendingCommands: [build(3, 7)] } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    staff.answer();
    staff.answer({ plan: {}, commands: [build(1, 7), build(1, 8)] });
    const sites = () => sent(ws).map(({ cmd }) => cmd.case === "build" && cmd.value.provinces[0]);
    expect(sites()).toEqual([8]);
    delta(ws, 6n);
    staff.answer({ plan: {}, commands: [build(4, 7)] });
    expect(sites()).toEqual([8, 7]);
  });

  it("does not take what the list ordered before it joined again for the player's", () => {
    const ws = connect();
    ws.open();
    const build = (level: number, byList?: { mark: number }) => ({ cmd: { case: "build" as const, value: { facility: Facility.FACTORY, provinces: [7], level, byList } } });
    const rail = (byList?: { mark: number }) => ({ cmd: { case: "buildRail" as const, value: { route: [1, 2], level: 1, byList } } });
    const pendingCommands = [build(1, { mark: 7 }), rail({ mark: 5 })];
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1", pendingCommands } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    staff.answer();
    staff.answer({ plan: {}, commands: [build(2, { mark: 7 }), rail({ mark: 5 })] });
    expect(sent(ws)).toHaveLength(2);
  });

  it("keeps to what the player built while the staff is behind: it is seen when the staff saw it, not when it came in", () => {
    const build = (level: number, ...provinces: number[]) => ({ cmd: { case: "build" as const, value: { facility: Facility.FACTORY, provinces, level } } });
    const ws = connect();
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1", pendingCommands: [build(2, 7)] } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    delta(ws, 6n); // the staff is still loading
    staff.answer();
    staff.answer({ plan: {}, commands: [build(1, 7), build(1, 8)] });
    const sites = () => sent(ws).map(({ cmd }) => cmd.case === "build" && cmd.value.provinces[0]);
    expect(sites()).toEqual([8]);
    staff.answer({ plan: {}, commands: [build(3, 7)] }); // the view that shows it
    expect(sites()).toEqual([8, 7]);
    // The same with what is built on this very page.
    session.command(build(2, 9).cmd);
    const { clientSeq } = sent(ws).at(-1)!;
    delta(ws, 7n);
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.ACCEPTED, applyTick: 8n } } });
    delta(ws, 8n);
    staff.answer({ plan: {}, commands: [build(1, 9)] });
    expect(sites()).toEqual([8, 7, 9]); // the player's alone
    staff.answer({ plan: {}, commands: [build(3, 9)] });
    expect(sites()).toEqual([8, 7, 9, 9]);
  });

  it("knows the results of the staff's orders however far behind the staff is", () => {
    const raise = { cmd: { case: "raise" as const, value: { province: 1, unitType: 1, armyId: 1, count: 1 } } };
    const ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    delta(ws, 7n);
    staff.answer({ plan: {}, commands: [raise, raise] });
    const [taken, refused] = sent(ws).map((c) => c.clientSeq);
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: taken, status: CommandStatus.ACCEPTED, applyTick: 8n } } });
    delta(ws, 8n);
    staff.answer({ plan: {} }); // that of tick 7
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: refused, status: CommandStatus.REJECTED, reason: RejectReason.NO_HUB } } });
    expect(results, "nothing the player asked for").toEqual([]);
    delta(ws, 9n);
    expect(dropped()).toEqual(["raise"]);
  });

  describe("a corps that the server does not dissolve", () => {
    const refusal = { status: CommandStatus.REJECTED, reason: RejectReason.QUEUE_FULL };
    const stays: MessageInitShape<typeof StaffPlanSchema> = { armies: [{ id: 3, field: true, name: "as it was" }] };
    /** The player has it dissolved. */
    const told = (ws: FakeSocket) => {
      const seq = session.order({ case: "dissolveCorps", value: { armyId: 1 } });
      staff.answer({ refusal: 0, plan: { armies: [{ id: 3, field: true, name: "without it" }] }, commands: [dissolve(1)] });
      expect(sent(ws).at(-1)!.clientSeq).toBe(seq);
      staff.asked = [];
      return seq;
    };
    const asked = () => staff.asked.filter((r) => r.order).map((r) => fromBinary(StaffOrderSchema, r.order!).order);

    it.each(["at once", "in its tick"])("has its plan back with the word that it was refused, %s", (when) => {
      const ws = connect();
      enter(ws, PAUSED);
      const seq = told(ws);
      if (when !== "at once") ws.deliver({ msg: { case: "commandResult", value: { clientSeq: seq, status: CommandStatus.ACCEPTED, applyTick: 6n } } });
      results.length = 0;
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq: seq, ...refusal } } });
      expect(asked()).toMatchObject([{ case: "droppedCommand", value: { command: dissolve(1) } }]);
      expect(results).toEqual([]);
      const before = sent(ws).length;
      staff.answer({ plan: stays, commands: [march(1)], keep: kept(5) });
      expect(store.army(3)?.name).toBe("as it was");
      expect(results).toEqual([{ clientSeq: seq, ...refusal }]);
      expect(sent(ws).slice(before).map((c) => c.cmd.case)).toEqual(["marchDivision"]);
      expect(keeps(ws).at(-1)![1]).toBe(5);
    });

    it("is of no concern to the staff once it is dissolved, nor is another command that was refused", () => {
      const ws = connect();
      enter(ws, RUNNING);
      const seq = told(ws);
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq: seq, status: CommandStatus.ACCEPTED, applyTick: 6n } } });
      const other = session.order({ case: "assignDivisions", value: { ...corps(1), armyId: 0 } });
      staff.answer({ refusal: 0, plan: {}, commands: [assign(1)] });
      staff.asked = [];
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq: other, ...refusal } } });
      expect(asked()).toEqual([]);
    });

    it("is one of the commands nobody heard of, if the connection goes before the staff has answered", () => {
      const ws = connect();
      enter(ws, RUNNING);
      const seq = told(ws);
      results.length = 0;
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq: seq, ...refusal } } });
      ws.drop();
      staff.answer({ plan: stays });
      expect(results).toEqual([]);
      vi.advanceTimersByTime(3000);
      enter(FakeSocket.all.at(-1)!, RUNNING, "m1", stays, 1);
      expect(trouble).toContain("unheard 1");
    });
  });

  it("sends nothing into the next match that the staff gave for the last one", () => {
    const ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    session.order(start);
    session.order({ case: "dissolveCorps", value: { armyId: 1 } });
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m2" } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 1n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
    staff.answer({ plan: {}, commands: [march(1)], keep: kept(1) });
    staff.answer({ refusal: 0, plan: {}, commands: [march(1)] });
    staff.answer({ refusal: 0, plan: {}, commands: [march(1)] });
    expect(sent(ws)).toEqual([]);
    staff.answer();
    staff.answer({ plan: {}, commands: [march(1)] });
    expect(sent(ws)).toHaveLength(1);
    expect(store.tick).toBe(1);
  });

  it("sends nothing with the next connection that the staff gave when it was told something on the last one", () => {
    const ws = connect();
    enter(ws, RUNNING);
    session.command({ case: "cancelWorks", value: { workIds: [4] } }); // the staff is told
    ws.drop();
    vi.advanceTimersByTime(2000);
    const next = FakeSocket.all.at(-1)!;
    next.open();
    staff.answer({ commands: [march(1)] });
    expect(sent(next)).toEqual([]);
  });

  it("tells the staff what the player cancels, with the order and with its answer, before the view that shows it gone", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const told = () => staff.asked.map((r) => {
      const order = r.order && fromBinary(StaffOrderSchema, r.order).order;
      return order?.case === "cancelledWorks" ? [order.value.workIds, order.value.stage, Number(order.value.applyTick)] : r.order ? "another order" : "message";
    });
    const before = told().length;
    for (const workIds of [[4, 9], [5]]) session.command({ case: "cancelWorks", value: { workIds } });
    // Before the server hears of it: a work that is gone, and nobody knows was cancelled, would pass for done.
    expect(sent(ws)).toEqual([]);
    staff.answer({ refusal: 0, plan: {}, keep: kept(1) });
    staff.answer({ refusal: 0, plan: {}, keep: kept(2) });
    expect(ws.sent.slice(1).map((m) => m.msg.case)).toEqual(["keepPlans", "command", "keepPlans", "command"]);
    const { SENT, ACCEPTED, REFUSED } = CancelStage;
    expect(told().slice(before)).toEqual([[[4, 9], SENT, 0], [[5], SENT, 0]]);
    const [taken, refused] = sent(ws).slice(-2);
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: taken.clientSeq, status: CommandStatus.ACCEPTED, applyTick: 6n } } });
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq: refused.clientSeq, status: CommandStatus.REJECTED, reason: RejectReason.UNKNOWN_WORK } } });
    delta(ws, 6n);
    while (told().length < before + 5) staff.answer({});
    expect(told().slice(before + 2)).toEqual([[[4, 9], ACCEPTED, 6], [[5], REFUSED, 0], "message"]);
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

  it("sends what the staff gives while the match is paused as well, for the next tick", () => {
    const ws = connect();
    enter(ws, PAUSED);
    for (let i = 0; i < 300; i++) {
      session.move(1, 0);
      staff.answer({ refusal: 0, plan: {}, commands: [march(1)] });
    }
    expect(sent(ws)).toHaveLength(300); // the server keeps the last one of each division
  });

  it("keeps the results of marches to itself, and gives those of the player's own orders", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const seq = session.order({ case: "assignDivisions", value: { ...corps(1), armyId: 0 } });
    staff.answer({ refusal: 0, plan: {}, commands: [assign(1), march(1)] });
    expect(results).toEqual([]); // not done before the server has applied it
    const [posting, way] = sent(ws);
    expect(posting).toMatchObject({ clientSeq: seq, cmd: { case: "assignDivisions" } });
    expect(way.clientSeq, "numbered apart from the player's").toBeGreaterThan(LINE_SEQ);
    const refuse = (clientSeq: number, reason: RejectReason) =>
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.REJECTED, reason } } });
    refuse(way.clientSeq, RejectReason.DIVISION_RETREATING);
    expect(results).toEqual([]);
    refuse(seq, RejectReason.CORPS_FULL);
    expect(results).toEqual([{ clientSeq: seq, status: CommandStatus.REJECTED, reason: RejectReason.CORPS_FULL }]);
  });

  describe("what the server refuses late", () => {
    const { REJECTED, ACCEPTED } = CommandStatus;
    // Every command that goes by the numbers of the line.
    const ofStaff = [
      march(1).cmd,
      { case: "haltDivision", value: { divisionId: 1 } },
      { case: "send", value: { path: [0, 1], amount: 1n } },
      { case: "cancelSends", value: { sendIds: [1] } },
      { case: "build", value: { facility: Facility.FACTORY, provinces: [3], level: 1, byList: {} } },
      { case: "buildRail", value: { route: [3, 4], level: 1, byList: {} } },
      { case: "raise", value: { province: 0, count: 1 } },
      { case: "demolish", value: { facility: Facility.HUB, provinces: [5], level: 0 } },
      { case: "pauseWorks", value: { workIds: [1], paused: true } },
      { case: "cancelWorks", value: { workIds: [2] } },
    ].map((cmd) => ({ cmd: cmd as ReturnType<typeof march>["cmd"] }));
    const welcome = (ws: FakeSocket, status: object, matchKey: string) => {
      ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status, matchKey } } });
      ws.deliver({ msg: { case: "snapshot", value: { tick: 1n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
      while (staff.waits) staff.answer({ plan: {} });
    };
    const again = () => {
      vi.advanceTimersByTime(3000);
      const ws = FakeSocket.all.at(-1)!;
      ws.open();
      welcome(ws, RUNNING, "m1");
      return ws;
    };
    // What happens between the commands and their results, and the connection that brings those.
    const moments: [string, (ws: FakeSocket) => FakeSocket | void][] = [
      ["in the same match", () => {}],
      ["in a match that ended", (ws) => ws.deliver({ msg: { case: "matchStatus", value: { phase: MatchPhase.ENDED } } })],
      ["in the lobby of the next match", (ws) => welcome(ws, { phase: MatchPhase.LOBBY }, "m2")],
      ["in the next match once it runs", (ws) => welcome(ws, RUNNING, "m2")],
      ["after joining again", (ws) => { ws.drop(); return again(); }],
      ["after the staff started over", (ws) => { delta(ws, 7n); staff.answer({ error: "boom" }); return again(); }],
    ];
    it.each(moments)("tells only of what the player ordered, once each: %s", (_, meanwhile) => {
      vi.spyOn(console, "error").mockImplementation(() => {});
      const warned = vi.spyOn(console, "warn").mockImplementation(() => {});
      let ws = connect();
      enter(ws, RUNNING);
      delta(ws, 6n);
      staff.answer({ plan: {}, commands: ofStaff });
      const quiet = sent(ws).map((c) => c.clientSeq);
      expect(quiet).toHaveLength(ofStaff.length);
      // The first was taken, and is refused in its tick.
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq: quiet[0], status: ACCEPTED, applyTick: 7n } } });
      const own = [
        session.order({ case: "assignDivisions", value: { ...corps(1), armyId: 0 } }),
        session.order({ case: "dissolveCorps", value: { armyId: 1 } }),
        session.command({ case: "build", value: { facility: Facility.FACTORY, provinces: [0], level: 1 } } as Parameters<Session["command"]>[0]),
        session.command({ case: "surrender", value: {} } as Parameters<Session["command"]>[0]),
      ];
      staff.answer({ refusal: 0, plan: {}, commands: [assign(1)] });
      staff.answer({ refusal: 0, plan: {}, commands: [dissolve(1)] });
      expect(sent(ws).slice(quiet.length).map((c) => c.clientSeq).sort()).toEqual([...own].sort());
      results.length = 0;
      ws = meanwhile(ws) ?? ws;
      warned.mockClear();
      for (const clientSeq of [...quiet, ...own]) {
        ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: REJECTED, reason: RejectReason.STALE } } });
        while (staff.waits) staff.answer({ plan: {} }); // of a corps that stays the staff hears first
      }
      expect(results.map((r) => r.clientSeq)).toEqual(own);
    });
  });

  it("has the server keep the plans before the marches go, but after a change of corps", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const said = () => ws.sent.splice(0).map((m) => (m.msg.case === "command" ? m.msg.value.cmd.case : m.msg.case));
    said();
    session.move(1, 0);
    staff.answer({ refusal: 0, plan: {}, commands: [march(1)], keep: kept(1, false) });
    expect(said()).toEqual(["keepPlans", "marchDivision"]);
    session.order({ case: "dissolveCorps", value: { armyId: 1 } });
    staff.answer({ refusal: 0, plan: {}, commands: [dissolve(1), march(1)], keep: kept(2) });
    expect(said()).toEqual(["dissolveCorps", "marchDivision", "keepPlans"]);
  });

  it("keeps the ground at once in a match that stands still, and when the page goes", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const ground = (tick: number) => {
      delta(ws, BigInt(tick));
      staff.answer({ plan: {}, keep: kept(tick, false) });
    };
    const status = (value: object) => {
      ws.deliver({ msg: { case: "matchStatus", value } });
      staff.answer({});
    };
    const last = () => keeps(ws).map(([, plans]) => plans);
    ground(6);
    ground(7);
    expect(last()).toEqual([6]);
    // The page is told that the match is paused, and the player reloads in the same moment.
    ws.deliver({ msg: { case: "matchStatus", value: PAUSED } });
    expect(last()).toEqual([6, 7]);
    staff.answer({});
    // The staff may answer the last view only after that.
    status(RUNNING);
    ground(8);
    delta(ws, 9n);
    ws.deliver({ msg: { case: "matchStatus", value: PAUSED } });
    expect(last()).toEqual([6, 7, 8]);
    staff.answer({ plan: {}, keep: kept(9, false) });
    expect(last()).toEqual([6, 7, 8, 9]);
    staff.answer({});
    // A match that is over stands still, too.
    status(RUNNING);
    ground(10);
    status({ phase: MatchPhase.ENDED });
    expect(last()).toEqual([6, 7, 8, 9, 10]);
    status(RUNNING);
    ground(11);
    session.leave();
    expect(last()).toEqual([6, 7, 8, 9, 10, 11]);
    session.leave();
    vi.advanceTimersByTime(3000);
    expect(last(), "once each").toEqual([6, 7, 8, 9, 10, 11]);
  });

  it("sends the marches the staff holds back when the page goes, after the plans that tell of them", () => {
    const ws = connect();
    enter(ws, RUNNING);
    for (const tick of [6, 7]) {
      delta(ws, BigInt(tick));
      staff.answer({ plan: {}, keep: kept(tick, false) });
    }
    const before = ws.sent.length;
    session.leave();
    expect(staff.asked.at(-1)).toEqual({ leaving: true });
    staff.answer({ commands: [march(1), march(2)] });
    expect(ws.sent.slice(before).map((m) => m.msg.case)).toEqual(["keepPlans", "command", "command"]);
    // Somebody else may resume a paused match. In one that is over nobody walks.
    ws.deliver({ msg: { case: "matchStatus", value: PAUSED } });
    staff.answer({});
    session.leave();
    staff.answer({ commands: [march(3)] });
    expect(sent(ws).length).toBe(3);
    ws.deliver({ msg: { case: "matchStatus", value: { ...PAUSED, phase: MatchPhase.ENDED } } });
    staff.answer({});
    const asked = staff.asked.length;
    session.leave();
    expect(staff.asked.length).toBe(asked);
  });

  it("sends them as well when the player leaves the match, before the connection is closed", () => {
    const ws = connect();
    enter(ws, RUNNING);
    for (const tick of [6, 7]) {
      delta(ws, BigInt(tick));
      staff.answer({ plan: {}, keep: kept(tick, false) });
    }
    const before = ws.sent.length;
    // As the staff in the thread of the line does: it answers while it is asked.
    const ask = staff.ask.bind(staff);
    let open = false;
    staff.ask = (request, done) => {
      open = ws.closedWith === undefined;
      ask(request, done);
      staff.answer({ commands: [march(1), march(2)] });
    };
    void session.stop();
    expect(staff.asked.at(-1)).toEqual({ leaving: true });
    expect(open).toBe(true);
    expect(ws.sent.slice(before).map((m) => m.msg.case)).toEqual(["keepPlans", "command", "command", "leaveMatch"]);
    expect(ws.closedWith).toBe(1000);
    vi.advanceTimersByTime(3000);
    expect(ws.sent.length, "once each").toBe(before + 4);
  });

  it("comes back to the faction of the last welcome, not to the one it first joined", () => {
    const ws = connect();
    enter(ws, { phase: MatchPhase.LOBBY });
    const other = { dataHash: new Uint8Array([2]), provinces: [{ key: "q0" }], factions: [{ key: "azure" }, { key: "crimson" }] };
    ws.deliver({ msg: { case: "welcome", value: { factionId: 2, sessionToken: "t2", static: other, status: { phase: MatchPhase.LOBBY }, matchKey: "m2" } } });
    staff.answer({});
    expect(loadSession(storage)).toMatchObject({ faction: "crimson", token: "t2" });
    ws.drop();
    vi.advanceTimersByTime(60_000);
    const back = FakeSocket.all.at(-1)!;
    expect(back).not.toBe(ws);
    back.open();
    expect(back.sent[0].msg).toMatchObject({ case: "hello", value: { faction: "crimson", sessionToken: "t2" } });
  });

  it("takes the last of several welcomes, as they come to one who is slow while the host tries the maps", () => {
    const ws = connect();
    enter(ws, { phase: MatchPhase.LOBBY });
    for (const matchKey of ["m2", "m3"]) {
      ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: matchKey, static: { ...staticData, dataHash: new TextEncoder().encode(matchKey) }, status: { phase: MatchPhase.LOBBY }, matchKey } } });
    }
    ws.deliver({ msg: { case: "snapshot", value: { tick: 0n } } });
    for (let i = 0; i < 3; i++) staff.answer({ plan: {} });
    expect([session.state, store.matchKey, store.tick, store.joined]).toEqual(["open", "m3", 0, true]);
    expect(loadSession(storage)?.token).toBe("m3");
    expect(FakeSocket.all.at(-1), "on the same connection").toBe(ws);
  });

  it("does not give a new match what waited in the one before it", () => {
    const ws = connect();
    enter(ws, RUNNING);
    for (const tick of [6, 7]) {
      delta(ws, BigInt(tick));
      staff.answer({ plan: {}, keep: kept(tick, false) });
    }
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: { phase: MatchPhase.LOBBY }, matchKey: "m2" } } });
    vi.advanceTimersByTime(3000);
    expect(keeps(ws)).toEqual([[0, 6]]);
  });

  it("tells the server what came over from a partner is read once the plans that have it went", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const said = () => ws.sent.flatMap((m) => (m.msg.case === "keepPlans" ? [`kept ${m.msg.value.plans[0]}`] : m.msg.case === "readHandedOver" ? [`read ${m.msg.value.number}`] : []));
    delta(ws, 6n);
    staff.answer({ plan: {}, keep: kept(1, false) });
    delta(ws, 7n);
    staff.answer({ plan: {}, keep: kept(2, false) }); // the ground waits for its second
    ws.deliver({ msg: { case: "handedOver", value: { number: 3 } } });
    expect(said(), "the staff has not come to it yet").toEqual(["kept 1"]);
    staff.answer({ read: 3 });
    expect(said()).toEqual(["kept 1", "kept 2", "read 3"]);
  });

  it("has the server keep what was decided at once, and the ground alone once a second", () => {
    const ws = connect();
    enter(ws, RUNNING);
    for (let i = 1; i <= 5; i++) {
      delta(ws, 5n + BigInt(i));
      staff.answer({ plan: {}, keep: kept(i, false) });
      vi.advanceTimersByTime(100);
    }
    expect(keeps(ws)).toEqual([[0, 1]]);
    vi.advanceTimersByTime(500);
    expect(keeps(ws), "the last of them").toEqual([[0, 1], [0, 5]]);
    delta(ws, 11n);
    staff.answer({ plan: {}, keep: kept(6, false) });
    session.order(start);
    staff.answer({ refusal: 0, plan: {}, keep: kept(7) });
    delta(ws, 12n);
    staff.answer({ plan: {}, keep: kept(8) }); // an operation ended
    vi.advanceTimersByTime(5000);
    expect(keeps(ws), "what waited is in the later ones").toEqual([[0, 1], [0, 5], [1, 7], [1, 8]]);
    session.order(start);
    staff.answer({ refusal: 0, plan: {}, keep: kept(7) });
    session.move(1, 0);
    staff.answer({ refusal: 0, plan: {}, keep: kept(8, false) });
    expect(keeps(ws).at(-1), "a division sent somewhere is a decision too").toEqual([3, 8]);
    vi.advanceTimersByTime(5000);
    // Nothing goes with a connection that is not the one it was given on: here a view is missing, and it joins again at once.
    vi.spyOn(console, "warn").mockImplementation(() => {});
    delta(ws, 13n);
    staff.answer({ plan: {}, keep: kept(9, false) });
    delta(ws, 14n);
    staff.answer({ plan: {}, keep: kept(10, false) });
    delta(ws, 16n);
    const hasty = FakeSocket.all.at(-1)!;
    expect(hasty).not.toBe(ws);
    hasty.open();
    vi.advanceTimersByTime(1500);
    expect(keeps(hasty)).toEqual([]);
    enter(hasty, RUNNING, "m1", {}, 3);
    expect(keeps(hasty)).toEqual([]);
    delta(hasty, 6n);
    staff.answer({ plan: {}, keep: kept(9, false) });
    delta(hasty, 7n);
    staff.answer({ plan: {}, keep: kept(10, false) });
    hasty.drop();
    vi.advanceTimersByTime(2000);
    const next = FakeSocket.all.at(-1)!;
    enter(next, RUNNING, "m1", {}, 3);
    vi.advanceTimersByTime(5000);
    expect([keeps(hasty).at(-1), keeps(next), trouble]).toEqual([[3, 9], [], []]);
    // Nor into the next match, which opens on the same connection.
    for (const [tick, n] of [[6n, 11], [7n, 12]] as const) {
      delta(next, tick);
      staff.answer({ plan: {}, keep: kept(n, false) });
    }
    enter(next, RUNNING, "m2");
    vi.advanceTimersByTime(4000);
    expect(keeps(next)).toEqual([[3, 11]]);
  });

  it("says when the last decisions never got to the server, after a lost connection and after a reload", () => {
    const rejoin = (reload: boolean, serial: number, matchKey = "m1") => {
      const before = trouble.length;
      if (reload) {
        session.stop();
        connect();
        enter(FakeSocket.all.at(-1)!, RUNNING, matchKey, {}, serial);
        return trouble;
      }
      FakeSocket.all.at(-1)!.drop();
      while (staff.waits) staff.answer({ refusal: 0, plan: {}, keep: kept(99) }); // too late
      vi.advanceTimersByTime(2000);
      enter(FakeSocket.all.at(-1)!, RUNNING, matchKey, {}, serial);
      return trouble.slice(before);
    };
    for (const reload of [false, true]) {
      storage = new MemoryStorage();
      enter(connect(), RUNNING);
      session.order(start);
      staff.answer({ refusal: 0, plan: {}, keep: kept(1) });
      expect(rejoin(reload, 1), "it got there").toEqual([]);
      session.order(start); // the staff has not answered yet
      expect(rejoin(reload, 1)).toEqual(["undone"]);
      expect(rejoin(reload, 1), "it is told once").toEqual([]);
      session.order(start);
      staff.answer({ refusal: 0, plan: {}, keep: kept(2) }); // on its way
      expect(rejoin(reload, 1)).toEqual(["undone"]);
      session.command({ case: "cancelWorks", value: { workIds: [4] } });
      expect(rejoin(reload, 1), "a work cancelled").toEqual(["undone"]);
      session.order({ case: "dissolveCorps", value: { armyId: 1 } });
      expect(rejoin(reload, 1), "a corps dissolved").toEqual(["undone"]);
      session.order(start);
      session.command({ case: "cancelWorks", value: { workIds: [4] } });
      expect(rejoin(reload, 1), "and a decision before it").toEqual(["undone"]);
      // What came to nothing is not missed.
      session.order(start);
      session.order(start);
      staff.answer({ refusal: RejectReason.NO_PATH });
      staff.answer({ refusal: 0, plan: {} }); // it was so already
      expect(rejoin(reload, 1)).toEqual([]);
      // Nor is what was decided in another match.
      session.order(start);
      expect(rejoin(reload, 0, "m2")).toEqual([]);
      session.stop();
    }
  });

  it("says how many commands got no answer before the connection went, unless the server has them waiting", () => {
    const pause = (id: number) => ({ case: "pauseWorks" as const, value: { workIds: [id], paused: true } });
    const rejoin = (pendingCommands: { cmd: ReturnType<typeof pause> }[] = [], matchKey = "m1") => {
      const before = trouble.length;
      FakeSocket.all.at(-1)!.drop();
      vi.advanceTimersByTime(2000);
      const ws = FakeSocket.all.at(-1)!;
      ws.open();
      ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey, pendingCommands } } });
      staff.answer();
      ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
      staff.answer({ plan: {} });
      return trouble.slice(before);
    };
    const ws = connect();
    enter(ws, RUNNING);
    const accept = (ws: FakeSocket, applyTick: bigint) => {
      const clientSeq = session.command(pause(1));
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.ACCEPTED, applyTick } } });
      return clientSeq;
    };
    accept(ws, 5n);
    expect(rejoin(), "taken, and its tick has passed").toEqual([]);
    accept(FakeSocket.all.at(-1)!, 6n);
    expect(rejoin(), "taken, but the server lost it before its tick").toEqual(["unheard 1"]);
    accept(FakeSocket.all.at(-1)!, 6n);
    delta(FakeSocket.all.at(-1)!, 6n);
    staff.answer({ plan: {} });
    expect(rejoin(), "a view had it").toEqual([]);
    const seq = accept(FakeSocket.all.at(-1)!, 6n);
    FakeSocket.all.at(-1)!.deliver({ msg: { case: "commandResult", value: { clientSeq: seq, status: CommandStatus.REJECTED, applyTick: 6n } } });
    expect(rejoin(), "refused").toEqual([]);
    session.command(pause(1));
    session.command(pause(2));
    // A change of corps that leaves the plan as it is: the staff has nothing to keep for it.
    session.order({ case: "assignDivisions", value: { ...corps(1), armyId: 0 } });
    staff.answer({ refusal: 0, plan: {}, commands: [assign(1)] });
    expect(rejoin([{ cmd: pause(2) }])).toEqual(["unheard 2"]);
    expect(rejoin(), "told once").toEqual([]);
    session.command(pause(1));
    session.command({ case: "cancelWorks", value: { workIds: [4] } });
    staff.answer({ refusal: 0, plan: {}, keep: kept(1) });
    expect(rejoin(), "one word for one loss").toEqual(["unheard 2"]);
    session.order({ case: "dissolveCorps", value: { armyId: 1 } });
    staff.answer({ refusal: 0, plan: {}, commands: [dissolve(1)], keep: kept(1) });
    expect(rejoin(), "a corps dissolved").toEqual(["unheard 1"]);
    session.order({ case: "dissolveCorps", value: { armyId: 1 } });
    staff.answer({ refusal: 0, plan: {}, commands: [dissolve(1)], keep: kept(1) });
    session.order(start);
    staff.answer({ refusal: 0, plan: {}, keep: kept(2) });
    expect(rejoin(), "two losses").toEqual(["undone", "unheard 1"]);
    session.command(pause(1));
    expect(rejoin([], "m2"), "another match").toEqual([]);
    // The connection goes again before the snapshot.
    for (const [matchKey, told] of [["m2", ["unheard 1"]], ["m3", []]] as const) {
      session.command(pause(1));
      FakeSocket.all.at(-1)!.drop();
      vi.advanceTimersByTime(2000);
      FakeSocket.all.at(-1)!.open();
      FakeSocket.all.at(-1)!.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m2" } } });
      staff.answer();
      expect(rejoin([], matchKey), matchKey).toEqual(told);
    }
  });

  it("does not wait for ever for a match that does not come", () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const ws = connect();
    enter(ws, RUNNING);
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.all.length, "it is joined").toBe(1);
    ws.drop();
    vi.advanceTimersByTime(2000);
    for (const wait of [20_000, 40_000, 80_000, 160_000, 160_000]) {
      const count = FakeSocket.all.length;
      vi.advanceTimersByTime(wait - 1);
      expect(FakeSocket.all.length, `${wait}`).toBe(count);
      vi.advanceTimersByTime(1);
      expect(FakeSocket.all.length, `${wait}`).toBe(count + 1);
    }
    // It answers, but its snapshot does not come. The wait for an answer starts over.
    const slow = FakeSocket.all.at(-1)!;
    const count = FakeSocket.all.length;
    slow.open();
    slow.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
    staff.answer();
    vi.advanceTimersByTime(179_999);
    expect(FakeSocket.all.length).toBe(count);
    vi.advanceTimersByTime(1);
    expect(FakeSocket.all.length).toBe(count + 1);
    vi.advanceTimersByTime(40_000);
    expect(FakeSocket.all.length).toBe(count + 2);
    enter(FakeSocket.all.at(-1)!, RUNNING);
    const joined = FakeSocket.all.length;
    vi.advanceTimersByTime(400_000);
    expect(FakeSocket.all.length).toBe(joined);
    session.stop();
    vi.advanceTimersByTime(400_000);
    expect(FakeSocket.all.length, "nothing is left running").toBe(joined);
  });

  it("does not count what the staff failed on as undone: the page was told", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    connect();
    for (let i = 0; i < 2; i++) {
      const ws = FakeSocket.all.at(-1)!;
      enter(ws, RUNNING);
      session.order(start);
      staff.answer({ error: "trap" });
    }
    session.command({ case: "cancelWorks", value: { workIds: [4] } }); // still possible
    staff.answer({ error: "trap" });
    const [ws] = FakeSocket.all.slice(-1);
    const { clientSeq } = sent(ws).at(-1)!;
    ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.ACCEPTED, applyTick: 6n } } });
    expect(trouble).toEqual(["broken"]);
    session.stop();
    connect();
    enter(FakeSocket.all.at(-1)!, RUNNING);
    expect(trouble).not.toContain("undone");
  });

  it("does not count a refused decision away together with one before it that is still open", () => {
    enter(connect(), RUNNING);
    session.order(start);
    session.order(start);
    staff.answer({ refusal: 0, plan: {}, keep: kept(1) });
    session.order(start);
    staff.answer({ refusal: RejectReason.NO_PATH }); // the second; the third is open
    FakeSocket.all.at(-1)!.drop();
    staff.answer({ refusal: 0, plan: {}, keep: kept(3) });
    vi.advanceTimersByTime(2000);
    enter(FakeSocket.all.at(-1)!, RUNNING, "m1", {}, 1);
    expect(trouble).toEqual(["undone"]);
  });

  it("does not send plans too large for the server, and says so once", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const large = { plans: new Uint8Array(MOST_KEPT + 1), decided: true };
    for (let i = 0; i < 2; i++) {
      session.order(start);
      staff.answer({ refusal: 0, plan: {}, keep: large });
    }
    expect([keeps(ws), trouble]).toEqual([[], ["oversized"]]);
    session.order(start);
    staff.answer({ refusal: 0, plan: {}, keep: { ...large, plans: large.plans.subarray(1) } });
    expect(keeps(ws).map((k) => [k[0], k.length])).toEqual([[3, MOST_KEPT + 1]]);
    session.order(start);
    staff.answer({ refusal: 0, plan: {}, keep: large });
    expect(trouble, "too large again").toEqual(["oversized", "oversized"]);
  });

  it("passes on what the staff says on joining again", () => {
    const ws = connect();
    ws.open();
    vi.spyOn(console, "warn").mockImplementation(() => {});
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }] } } });
    staff.answer({ forgotten: "damaged" });
    staff.answer({ plan: {}, short: 3 });
    expect(trouble).toEqual(["forgotten", "short 3"]);
  });

  it("tells the staff which of its marches the server has answered, with the next message", () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const ws = connect();
    enter(ws, RUNNING);
    const result = (clientSeq: number, status: CommandStatus) =>
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status, reason: RejectReason.INVALID_ROUTE, applyTick: 7n } } });
    delta(ws, 6n);
    const halt = { cmd: { case: "haltDivision" as const, value: { divisionId: 3 } } };
    const send = { cmd: { case: "send" as const, value: { path: [0, 1], amount: 1n } } };
    staff.answer({ plan: {}, commands: [march(1), send, march(2), halt] });
    const [a, s, b, c] = sent(ws).map((x) => x.clientSeq);
    delta(ws, 7n); // nothing is answered yet
    result(a, CommandStatus.ACCEPTED);
    result(s, CommandStatus.ACCEPTED); // no march: it has no number
    result(b, CommandStatus.REJECTED);
    delta(ws, 8n);
    result(c, CommandStatus.ACCEPTED);
    delta(ws, 9n);
    delta(ws, 10n);
    expect(staff.asked.slice(-4).map((r) => r.heard)).toEqual([undefined, [1, 2], [3], undefined]);
    // Another connection has another staff, which counts from 1 again.
    result(c, CommandStatus.REJECTED);
    ws.drop();
    vi.advanceTimersByTime(RETRY_MS);
    const next = FakeSocket.all.at(-1)!;
    expect(next).not.toBe(ws);
    while (staff.waits) staff.answer();
    enter(next, RUNNING);
    delta(next, 6n);
    staff.answer({ plan: {}, commands: [march(1)] });
    next.deliver({ msg: { case: "commandResult", value: { clientSeq: sent(next)[0].clientSeq, status: CommandStatus.ACCEPTED, applyTick: 7n } } });
    delta(next, 7n);
    expect(staff.asked.slice(-3).map((r) => r.heard)).toEqual([undefined, undefined, [1]]);
    // So has the next match on the same one.
    while (staff.waits) staff.answer();
    enter(next, RUNNING, "m2");
    delta(next, 6n);
    staff.answer({ plan: {}, commands: [march(2)] });
    next.deliver({ msg: { case: "commandResult", value: { clientSeq: sent(next).at(-1)!.clientSeq, status: CommandStatus.ACCEPTED, applyTick: 7n } } });
    delta(next, 7n);
    expect(staff.asked.at(-1)!.heard).toEqual([1]);
  });

  it.each([
    ["divisions join a new corps", assign(1), { case: "assignDivisions", value: { ...corps(1), armyId: 0 } }],
    ["a corps is dissolved", { cmd: { case: "dissolveCorps" as const, value: { armyId: 1 } } }, { case: "dissolveCorps", value: { armyId: 1 } }],
  ] as const)("counts the player's changes of corps among them, as the staff does: %s", (_, given, order) => {
    const ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    while (staff.waits) staff.answer();
    const seq = session.order(order);
    staff.answer({ refusal: 0, plan: {}, commands: [given, march(1)] });
    const result = (clientSeq: number) =>
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status: CommandStatus.ACCEPTED, applyTick: 7n } } });
    result(seq);
    delta(ws, 7n);
    result(sent(ws).at(-1)!.clientSeq);
    delta(ws, 8n);
    while (staff.waits) staff.answer();
    expect(staff.asked.filter((r) => r.message).slice(-2).map((r) => r.heard)).toEqual([[1], [2]]);
  });

  it("keeps quiet about marches the server refuses when applying them too, and tells the console when it is odd", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    staff.answer({ plan: {}, commands: [march(1), march(2)] });
    const [a, b] = sent(ws).map((c) => c.clientSeq);
    const result = (clientSeq: number, status: CommandStatus, reason = RejectReason.UNSPECIFIED) =>
      ws.deliver({ msg: { case: "commandResult", value: { clientSeq, status, reason, applyTick: 7n } } });
    result(a, CommandStatus.ACCEPTED);
    result(b, CommandStatus.ACCEPTED);
    result(a, CommandStatus.REJECTED, RejectReason.DIVISION_RETREATING);
    result(b, CommandStatus.REJECTED, RejectReason.UNKNOWN_PROVINCE);
    expect(results).toEqual([]);
    expect(warn.mock.calls).toEqual([["an order of the staff was refused: marchDivision, UNKNOWN_PROVINCE"]]);
    // Once the tick has passed, the line has forgotten the number, and a word on it goes nowhere. It is still not the player's.
    delta(ws, 7n);
    staff.answer({ plan: {}, commands: [march(3)] });
    const [c] = sent(ws).map((x) => x.clientSeq).slice(2);
    result(c, CommandStatus.ACCEPTED);
    delta(ws, 8n);
    staff.answer({ plan: {} });
    result(c, CommandStatus.REJECTED, RejectReason.UNKNOWN_PROVINCE);
    expect(results).toEqual([]);
    expect(warn).toHaveBeenCalledTimes(1);
  });

  it("does not send a change of corps the staff gave while the connection went, and tells of it", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const seq = session.order({ case: "assignDivisions", value: { ...corps(1), armyId: 0 } });
    const other = session.order({ case: "dissolveCorps", value: { armyId: 1 } });
    ws.drop();
    staff.answer({ refusal: 0, plan: {}, commands: [assign(1)], keep: kept(3) });
    staff.answer({ refusal: 0, plan: {}, commands: [dissolve(1)], keep: kept(4) });
    expect(results).toEqual([seq, other].map((clientSeq) => ({ clientSeq, status: CommandStatus.REJECTED, reason: 0 })));
    expect([seq, other].map((s) => session.unsent(s))).toEqual([true, true]);
    vi.advanceTimersByTime(2000);
    const next = FakeSocket.all.at(-1)!;
    enter(next, RUNNING);
    expect([sent(ws), sent(next), keeps(ws), keeps(next)]).toEqual([[], [], [], []]);
  });

  it("takes nothing between a welcome and its snapshot, while the old view is still drawn", () => {
    const ws = connect();
    enter(ws, RUNNING);
    const surrender = { case: "surrender", value: {} } as const;
    const rejoined = () => ({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } }) as const;
    for (const again of ["a new connection", "a new match"]) {
      if (again === "a new connection") {
        ws.drop();
        vi.advanceTimersByTime(2000);
        FakeSocket.all.at(-1)!.open();
      }
      const now = FakeSocket.all.at(-1)!;
      now.deliver(rejoined());
      staff.answer();
      const before = sent(now).length;
      expect(session.ready, again).toBe(false);
      expect([session.order(start), session.order({ case: "dissolveCorps", value: { armyId: 1 } }), session.move(1, 0), session.command(surrender)], again).toEqual([0, 0, 0, 0]);
      const raw = now.sent.length;
      const controls = [{ case: "setPause", value: { paused: false } }, { case: "setSpeed", value: { speed: 3 } }, { case: "startMatch", value: {} }] as const;
      expect(controls.map((msg) => session.send(msg)), again).toEqual([false, false, false]);
      expect([staff.waits, sent(now).length, now.sent.length], again).toEqual([0, before, raw]);
      // All but the map, which is about no match in particular: the one picked last is to stand.
      expect(session.send({ case: "setScenario", value: { scenario: "duel" } }), again).toBe(true);
      expect(now.sent.at(-1), again).toMatchObject({ msg: { case: "setScenario" }, matchKey: "" });
      now.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
      staff.answer();
      expect(session.ready, again).toBe(true);
      expect(session.command(surrender), again).toBeGreaterThan(0);
      expect(session.order(start), again).toBeGreaterThan(0);
      staff.answer({ refusal: 0, plan: {} });
      expect(sent(now).length, again).toBe(before + 1);
      expect(controls.map((msg) => session.send(msg)), again).toEqual([true, true, true]);
      expect(now.sent.slice(-3).map((m) => m.msg.case), again).toEqual(["setPause", "setSpeed", "startMatch"]);
    }
  });

  it("starts over from a snapshot when the staff missed a view, and goes on without it if that does not help", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    let ws = connect();
    enter(ws, RUNNING);
    delta(ws, 6n);
    staff.answer({ plan: {}, keep: kept(8) });
    delta(ws, 7n);
    delta(ws, 8n);
    staff.answer({ error: "the delta is of another map" });
    expect([staff.restarts, store.tick, ws.closedWith, trouble]).toEqual([1, 6, 1000, []]);
    ws = FakeSocket.all.at(-1)!;
    enter(ws, RUNNING);
    expect(store.tick).toBe(5);
    // Again at once: no use trying. The order asked meanwhile is refused.
    delta(ws, 6n);
    const seq = session.order(start);
    staff.answer({ error: "trap" });
    staff.answer({ error: "trap" });
    delta(ws, 7n);
    staff.answer({ error: "trap" });
    expect([staff.restarts, store.tick, trouble]).toEqual([1, 7, ["broken"]]);
    // From then on the plan cannot change, and nothing is asked of the staff.
    expect(results).toEqual([{ clientSeq: seq, status: CommandStatus.REJECTED, reason: 0 }]);
    expect(session.staffDown).toBe(true);
    const asked = staff.asked.length;
    expect(session.order(start)).toBe(0);
    expect(staff.asked.length).toBe(asked);
    // What the server kept may be what makes it fail: it is emptied, for a reload to start over.
    expect(keeps(ws)).toEqual([[0]]);
  });

  it("leaves alone what the server keeps when the staff could not start, and says so", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    let ws = connect();
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
    staff.answer({ error: "no wasm", unstarted: true });
    ws = FakeSocket.all.at(-1)!;
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
    staff.answer({ error: "no wasm", unstarted: true });
    expect([staff.restarts, trouble, session.staffDown]).toEqual([1, ["unstarted"], true]);
    expect(FakeSocket.all.flatMap(keeps)).toEqual([]);
  });

  it("says so after two tries too when each takes long to fail, as on a slow connection", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    for (const tries of [1, 2]) {
      const ws = tries === 1 ? connect() : FakeSocket.all.at(-1)!;
      ws.open();
      ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
      for (let s = 0; s < 40; s++) {
        vi.advanceTimersByTime(1000);
        ws.deliver({ msg: { case: "alive", value: {} } });
      }
      staff.answer({ error: "no wasm", unstarted: true });
      expect(trouble).toEqual(tries === 1 ? [] : ["unstarted"]);
    }
  });

  it("says that they were let in while the staff is still to come, to one who had to ask only", () => {
    const welcome = (ws: FakeSocket) => ws.deliver({ msg: { case: "welcome", value: { factionId: 1, seat: 2, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
    const shown = () => [session.asking, session.letIn, session.state];
    const ws = connect(true);
    ws.open();
    ws.deliver({ msg: { case: "alive", value: {} } });
    expect(shown()).toEqual([true, false, "connecting"]);
    welcome(ws);
    expect(shown()).toEqual([false, true, "connecting"]);
    ws.drop();
    expect(shown()).toEqual([false, false, "closed"]);
    vi.advanceTimersByTime(2000);
    const back = FakeSocket.all.at(-1)!;
    back.open();
    welcome(back); // with the token: nobody was asked
    expect(shown()).toEqual([false, false, "connecting"]);
  });
});

describe("the line, as the page is told of it late", () => {
  const RUNNING = { phase: MatchPhase.RUNNING, speed: 1 };
  const march = (divisionId: number) => ({ cmd: { case: "marchDivision" as const, value: { divisionId, path: [0] } } });
  const assign = (...divisionIds: number[]) => ({ cmd: { case: "assignDivisions" as const, value: { divisionIds, newCorps: true } } });
  const order = toBinary(StaffOrderSchema, create(StaffOrderSchema, { order: { case: "startOperations", value: { armyId: 1 } } }));
  let staff: FakeStaff;
  let told: Told[];
  let line: Line;

  beforeEach(() => {
    vi.useFakeTimers();
    FakeSocket.all = [];
    staff = new FakeStaff();
    told = [];
    line = new Line(staff, (t) => told.push(t), (u) => new FakeSocket(u) as unknown as WebSocket);
    line.start({ url: "ws://x/ws", join, token: "", decided: null, retryMs: 2000 });
  });
  afterEach(() => {
    line.stop();
    vi.useRealTimers();
  });

  function enter(ws: FakeSocket) {
    ws.open();
    ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey: "m1" } } });
    ws.deliver({ msg: { case: "snapshot", value: { tick: 5n, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
    staff.answer();
    staff.answer();
  }
  const sent = (ws: FakeSocket) => ws.sent.flatMap((m) => (m.msg.case === "command" ? [m.msg.value] : []));

  it("hands a delta to the staff without decoding more of it than the tick", () => {
    const [ws] = FakeSocket.all;
    enter(ws);
    const asked = staff.asked.length;
    // Tick 6, then a division that ends in the middle: whoever decodes it all finds it broken.
    const delta = new Uint8Array([0x1a, 5, 0x08, 6, 0x1a, 1, 0x08]);
    expect(() => fromBinary(ServerMessageSchema, delta)).toThrow();
    ws.onmessage?.({ data: delta.buffer });
    expect(staff.asked.slice(asked).map((r) => r.message)).toEqual([delta]);
    expect(FakeSocket.all).toHaveLength(1); // it did not join again
  });
  const unsent = () => told.flatMap((t) => (t.kind === "unsent" ? [t.seq] : []));
  const at = (generation: number) => ({ generation, match: "m1" });
  const encodeCommand = (clientSeq: number) =>
    toBinary(ClientMessageSchema, create(ClientMessageSchema, { msg: { case: "command", value: { clientSeq, cmd: { case: "surrender", value: {} } } } }));

  it("takes no order, and sends no command, once its connection went, and says so", () => {
    const ws = FakeSocket.all[0];
    enter(ws);
    ws.drop(); // the page does not know yet
    line.order(7, order, false, at(1));
    expect(staff.waits, "the staff is not asked").toBe(0);
    line.send(new Uint8Array([1]) as Uint8Array<ArrayBuffer>, 8, at(1));
    expect(unsent()).toEqual([7, 8]);
    expect(told.some((t) => t.kind === "ordered")).toBe(false);
    // Joined again, but not yet in the match: still nothing is taken.
    vi.advanceTimersByTime(2000);
    FakeSocket.all[1].open();
    line.order(9, order, false, at(1));
    expect(unsent()).toEqual([7, 8, 9]);
  });

  it("sends no change of corps with the next connection when the socket closes before it can go, and says so", () => {
    const ws = FakeSocket.all[0];
    enter(ws);
    line.order(7, order, true, at(1));
    ws.readyState = 2; // closing: the close is still to come
    staff.answer({ refusal: 0, plan: {}, commands: [assign(1), march(1)] });
    expect(sent(ws)).toEqual([]);
    expect(unsent()).toEqual([7]);
    expect(told.some((t) => t.kind === "ordered"), "it is not taken for done").toBe(false);
    ws.drop();
    vi.advanceTimersByTime(2000);
    const next = FakeSocket.all[1];
    enter(next);
    expect(sent(next)).toEqual([]);
    const counted = told.flatMap((t) => (t.kind === "message" ? [t.marches] : []));
    expect(counted.at(-1), "the march that never went is not counted as sent").toBe(0);
  });

  it("does not ask the staff for a change of corps when the socket is closing already", () => {
    const ws = FakeSocket.all[0];
    enter(ws);
    ws.readyState = 2;
    line.order(7, order, true, at(1));
    expect([staff.waits, unsent()]).toEqual([0, [7]]);
    line.order(8, order, false, at(1)); // a change of the plan alone is the staff's, as ever
    expect([staff.waits, unsent()]).toEqual([1, [7]]);
  });

  it("has the staff take the orders of one click at one go, and tells what became of each with the one plan", () => {
    const ws = FakeSocket.all[0];
    enter(ws);
    line.orders([[7, order], [8, order], [9, order]], at(1));
    expect([staff.waits, staff.asked.at(-1)]).toEqual([1, { orders: [order, order, order] }]);
    staff.answer({ refusals: [0, RejectReason.NO_PATH, 0], plan: {}, commands: [march(1)], keep: { plans: new Uint8Array([3]), decided: false } });
    const ordered = () => told.flatMap((t) => (t.kind === "ordered" ? [t] : []));
    expect(ordered()).toMatchObject([{ orders: [{ seq: 7 }, { seq: 8, refusal: RejectReason.NO_PATH }, { seq: 9 }], posts: false, plan: expect.any(Uint8Array) }]);
    expect(ordered()[0].orders.map((o) => o.refusal)).toEqual([undefined, RejectReason.NO_PATH, undefined]);
    expect(sent(ws)).toHaveLength(1);
    // They are one decision, kept at once.
    expect(ws.sent.flatMap((m) => (m.msg.case === "keepPlans" ? [m.msg.value.serial] : []))).toEqual([1]);
    line.orders([[10, order], [11, order]], at(1));
    vi.spyOn(console, "error").mockImplementation(() => {});
    staff.answer({ error: "it stopped" });
    expect(ordered().at(-1)!.orders, "the staff failed on them all").toEqual([{ seq: 10, refusal: 0 }, { seq: 11, refusal: 0 }]);
    line.orders([[12, order], [13, order]], at(1)); // its connection is gone
    expect([staff.waits, unsent()]).toEqual([0, [12, 13]]);
  });

  it("has one socket at a time when asked to join again while it waits to retry, and none for a connection gone", () => {
    enter(FakeSocket.all[0]);
    FakeSocket.all[0].drop();
    line.reconnect(1);
    expect(FakeSocket.all).toHaveLength(2);
    vi.advanceTimersByTime(10_000);
    expect(FakeSocket.all, "the retry that was due is dropped").toHaveLength(2);
    line.reconnect(1); // the page was behind on connection 1, which is gone
    expect(FakeSocket.all).toHaveLength(2);
  });

  it("tells of a change of corps answered for a connection gone, but not of one the staff refused, nor of a change of the plan", () => {
    enter(FakeSocket.all[0]);
    line.order(7, order, true, at(1));
    line.order(8, order, true, at(1));
    line.order(9, order, false, at(1));
    FakeSocket.all[0].drop();
    staff.answer({ refusal: 0, plan: {}, commands: [assign(1)] });
    staff.answer({ refusal: RejectReason.CORPS_FULL });
    staff.answer({ refusal: 0, plan: {} }); // the plan stands, and what was saved
    expect(unsent()).toEqual([7]);
    vi.advanceTimersByTime(2000);
    enter(FakeSocket.all[1]);
    expect(sent(FakeSocket.all[1])).toEqual([]);
  });

  it("takes nothing that the player ordered on the view of a connection gone", () => {
    enter(FakeSocket.all[0]);
    FakeSocket.all[0].drop();
    vi.advanceTimersByTime(2000);
    const next = FakeSocket.all[1];
    enter(next);
    // The page got to these before it was told of anything since.
    line.order(7, order, true, at(1));
    line.order(8, order, false, at(1));
    line.send(encodeCommand(9), 9, at(1));
    const unpause = toBinary(ClientMessageSchema, create(ClientMessageSchema, { msg: { case: "setPause", value: { paused: false } } }));
    line.send(unpause, 12, at(1));
    expect([staff.waits, next.sent.length, unsent()]).toEqual([0, 1, [7, 8, 9, 12]]); // the Hello alone
    line.send(encodeCommand(10), 10, at(2));
    line.order(11, order, true, at(2));
    expect([staff.waits, sent(next).map((c) => c.clientSeq), unsent()]).toEqual([1, [10], [7, 8, 9, 12]]);
  });

  it("numbers the messages of each connection apart", () => {
    enter(FakeSocket.all[0]);
    FakeSocket.all[0].drop();
    vi.advanceTimersByTime(2000);
    enter(FakeSocket.all[1]);
    const generations = told.flatMap((t) => (t.kind === "message" ? [t.generation] : []));
    expect(generations).toEqual([1, 1, 2, 2]);
  });
});

describe("a page that falls behind the views", () => {
  let store: Store;
  let session: Session;
  let page: (t: Told) => void;
  /** Told as across threads: in turn, when the page gets to it. */
  let queue: Told[];
  let results: number[];
  let told: number;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => {});
    FakeSocket.all = [];
    store = new Store();
    queue = [];
    results = [];
    told = 0;
    session = new Session(store, join, {
      url: "ws://x/ws", storage: new MemoryStorage(),
      line: (tell) => {
        page = tell;
        return new Line(NO_STAFF, (t) => queue.push(t), (u) => new FakeSocket(u) as unknown as WebSocket);
      },
    }, { commandResult: (r) => results.push(r.clientSeq), behind: () => told++ });
    session.start();
    enter(5);
  });
  afterEach(() => {
    void session.stop();
    vi.useRealTimers();
  });

  const socket = () => FakeSocket.all.at(-1)!;
  /** The page gets to the next `n` of what it was told, or to all of it. */
  const work = (n = queue.length) => { for (const t of queue.splice(0, n)) page(t); };
  const ticks = (from: number, to: number) => {
    for (let tick = from; tick <= to; tick++) socket().deliver({ msg: { case: "delta", value: { tick: BigInt(tick) } } });
  };
  function enter(tick: number) {
    socket().open();
    welcomeAndSnapshot(socket(), "t", BigInt(tick));
    work();
    expect([store.tick, session.state]).toEqual([tick, "open"]);
  }

  it("goes on when it only stood still for a while, however long, and catches up", () => {
    for (const ms of [BEHIND_MS + 1500, 4 * BEHIND_MS]) {
      const at = store.tick;
      ticks(at + 1, at + 20);
      vi.advanceTimersByTime(ms);
      ticks(at + 21, at + 30); // came as it worked off the others
      work();
      expect(store.tick).toBe(at + 30);
    }
    expect([FakeSocket.all.length, told]).toEqual([1, 0]);
  });

  it("goes on when it stands still again after a pause, though no view came in time between", () => {
    for (let i = 0; i < 3; i++) {
      ticks(store.tick + 1, store.tick + 5);
      vi.advanceTimersByTime(BEHIND_MS + 1000);
      work(); // all of it late, and then the match is paused
      vi.advanceTimersByTime(600_000);
    }
    expect([store.tick, FakeSocket.all.length, told]).toEqual([20, 1, 0]);
  });

  it("joins again when it is as far behind once more after all that was waiting, says so, and passes over the old views", () => {
    ticks(6, 8);
    vi.advanceTimersByTime(BEHIND_MS + 1000);
    work(1);
    ticks(9, 10);
    vi.advanceTimersByTime(BEHIND_MS + 1000); // the three that waited took it as long again
    work(2);
    expect([store.tick, FakeSocket.all.length], "not before they are done").toEqual([8, 1]);
    work(1);
    expect([store.tick, FakeSocket.all.length, told]).toEqual([9, 2, 1]);
    // A refusal that was on its way is told all the same: only views are of no use.
    const refusal = toBinary(ServerMessageSchema, create(ServerMessageSchema, {
      msg: { case: "commandResult", value: { clientSeq: 4, status: CommandStatus.REJECTED, reason: RejectReason.CORPS_FULL } },
    }));
    queue.splice(1, 0, { kind: "message", generation: 1, view: false, message: refusal, at: 0, posted: 0, marches: 0, refused: {} });
    work();
    expect(store.tick, "tick 10 of the old connection is passed over").toBe(9);
    expect(results).toEqual([4]);
    enter(12);
    // The next time, it bears twice as much.
    const slow = (ms: number) => {
      const at = store.tick;
      ticks(at + 1, at + 1);
      vi.advanceTimersByTime(ms);
      work();
      ticks(at + 2, at + 2);
      vi.advanceTimersByTime(ms);
      work();
    };
    slow(BEHIND_MS + 1000);
    expect([FakeSocket.all.length, told]).toEqual([2, 1]);
    slow(2 * BEHIND_MS + 1000);
    expect([FakeSocket.all.length, told]).toEqual([3, 2]);
  });
});

describe("a page behind when the next match opens on the same connection", () => {
  const RUNNING = { phase: MatchPhase.RUNNING, speed: 1 };
  it("sends nothing of what it does to the last match, and all of it once it shows the next", () => {
    vi.useFakeTimers();
    vi.spyOn(console, "error").mockImplementation(() => {});
    FakeSocket.all = [];
    const staff = new FakeStaff();
    const store = new Store();
    const queue: Told[] = [];
    let page: (t: Told) => void = () => {};
    const deliver = (n = queue.length) => { for (const t of queue.splice(0, n)) page(t); };
    const refused: number[] = [];
    const session = new Session(store, join, {
      url: "ws://x/ws", storage: new MemoryStorage(),
      line: (tell) => {
        page = tell;
        return new Line(staff, (t) => queue.push(t), (u) => new FakeSocket(u) as unknown as WebSocket);
      },
    }, { commandResult: (r) => { if (r.status === CommandStatus.REJECTED) refused.push(r.clientSeq); } });
    session.start();
    const ws = FakeSocket.all[0];
    ws.open();
    const open = (matchKey: string, tick: bigint) => {
      ws.deliver({ msg: { case: "welcome", value: { factionId: 1, sessionToken: "t", static: staticData, status: RUNNING, matchKey } } });
      ws.deliver({ msg: { case: "snapshot", value: { tick, provinces: [{ id: 0, controller: 1 }], divisions: [{ id: 1, own: true }] } } });
      staff.answer();
      staff.answer();
    };
    // Every way from the page to the line, but for the start and the stop.
    const orders = [
      { case: "assignDivisions", value: { divisionIds: [4], armyId: 2, newCorps: false } },
      { case: "dissolveCorps", value: { armyId: 2 } },
      { case: "receiveDivisions", value: { armyId: 2, on: true } },
      { case: "setProduction", value: {} },
      { case: "rallyStock", value: { province: 0, on: true } },
      { case: "startOperations", value: { armyId: 1 } },
      { case: "moveDivision", value: { divisionId: 1, destination: 0 } },
    ] as const;
    const commands = [
      { case: "surrender", value: {} },
      { case: "setCommander", value: { armyId: 1, commander: 1 } },
      { case: "build", value: { facility: Facility.FACTORY, provinces: [0], level: 1 } },
      { case: "raise", value: { province: 0, count: 1 } },
      { case: "cancelWorks", value: { workIds: [1] } },
    ] as const;
    const controls = [
      { case: "setPause", value: { paused: true } }, { case: "setSpeed", value: { speed: 2 } },
      { case: "startMatch", value: {} }, { case: "rematch", value: {} },
    ] as const;
    const all = () => {
      const seqs = [...orders.map((o) => session.order(o as ArmyOrder)), ...commands.map((c) => session.command(c as Parameters<Session["command"]>[0]))];
      for (const msg of controls) session.send(msg);
      return seqs;
    };
    open("m1", 5n);
    deliver();
    ws.deliver({ msg: { case: "delta", value: { tick: 6n } } });
    staff.answer();
    const late = queue.length;
    open("m2", 1n);
    deliver(late); // the page has only got to the last view of the first match
    expect([store.matchKey, store.tick]).toEqual(["m1", 6]);
    const before = ws.sent.length;
    const seqs = all();
    expect([ws.sent.length - before, staff.waits], "neither to the server nor to the staff").toEqual([0, 0]);
    session.send({ case: "setScenario", value: { scenario: "duel" } });
    expect(ws.sent.pop(), "but for the map, which is about no match").toMatchObject({ msg: { case: "setScenario" }, matchKey: "" });
    deliver();
    expect(refused).toEqual(expect.arrayContaining(seqs));
    expect(refused).toHaveLength(seqs.length + controls.length);

    expect([store.matchKey, store.tick]).toEqual(["m2", 1]);
    all();
    expect(staff.waits).toBe(orders.length + 1); // and that of the cancel
    expect(ws.sent.slice(before).map((m) => m.msg.case)).toEqual([...commands.slice(1).map(() => "command"), ...controls.map((c) => c.case)]);
    // Each says of which match it is: the next may open before it gets to the server.
    expect(new Set(ws.sent.slice(before).map((m) => m.matchKey))).toEqual(new Set(["m2"]));
    staff.answer({ plan: {}, commands: [{ cmd: { case: "marchDivision", value: { divisionId: 1, path: [1] } } }] });
    expect(ws.sent.at(-1)).toMatchObject({ msg: { case: "command" }, matchKey: "m2" });
    while (staff.waits) staff.answer({ refusal: 0, plan: {} });
    expect(ws.sent.at(-1)).toMatchObject({ msg: { case: "command", value: { cmd: { case: "cancelWorks" } } }, matchKey: "m2" }); // once the staff knows of it
    deliver();
    expect(refused).toHaveLength(seqs.length + controls.length);
    void session.stop();
    vi.useRealTimers();
  });
});

describe("orders answered at one go", () => {
  it("tells the page what became of each of them, not of the first alone", () => {
    let page: (t: Told) => void = () => {};
    const results: [number, CommandStatus, RejectReason][] = [];
    const session = new Session(new Store(), join, {
      url: "ws://x/ws", storage: new MemoryStorage(),
      line: (tell) => {
        page = tell;
        return new Line(new FakeStaff(), tell, (u) => new FakeSocket(u) as unknown as WebSocket);
      },
    }, { commandResult: (r) => results.push([r.clientSeq, r.status, r.reason]) });
    page({ kind: "ordered", orders: [{ seq: 7 }, { seq: 8, refusal: RejectReason.NO_PATH }, { seq: 9 }, { seq: 10, refusal: 0 }], posts: false });
    expect(results).toEqual([
      [7, CommandStatus.ACCEPTED, 0], [8, CommandStatus.REJECTED, RejectReason.NO_PATH],
      [9, CommandStatus.ACCEPTED, 0], [10, CommandStatus.REJECTED, 0],
    ]);
    void session.stop();
  });
});

describe("leaving a match", () => {
  it("is done when the connection is closed, not when it is asked to, or after a while if that is not heard", async () => {
    vi.useFakeTimers();
    for (const answers of [true, false]) {
      FakeSocket.all = [];
      const queue: Told[] = [];
      let page: (t: Told) => void = () => {};
      const session = new Session(new Store(), join, {
        url: "ws://x/ws", storage: new MemoryStorage(),
        line: (tell) => {
          page = tell;
          return new Line(NO_STAFF, (t) => queue.push(t), (u) => new FakeSocket(u) as unknown as WebSocket);
        },
      });
      session.start();
      FakeSocket.all[0].open();
      welcomeAndSnapshot(FakeSocket.all[0], "t", 5n);
      for (const t of queue.splice(0)) page(t);
      let left = false;
      void session.stop().then(() => (left = true));
      await vi.advanceTimersByTimeAsync(100);
      expect([session.state, FakeSocket.all[0].closedWith, left]).toEqual(["closed", 1000, false]);
      // The screen that goes stops the session again: that changes nothing.
      void session.stop();
      for (const t of queue.splice(0)) page(t);
      await vi.advanceTimersByTimeAsync(0);
      expect(left, "the server has not closed its end").toBe(false);
      if (answers) FakeSocket.all[0].drop();
      expect(queue).toEqual(answers ? [{ kind: "stopped" }] : []);
      for (const t of queue.splice(0)) page(t);
      await vi.advanceTimersByTimeAsync(answers ? 0 : STOP_MS);
      expect(left).toBe(true);
    }
    vi.useRealTimers();
  });
});

describe("an order the page gives as the connection goes", () => {
  it("is refused as unsent, and the page can tell why", () => {
    vi.useFakeTimers();
    FakeSocket.all = [];
    const store = new Store();
    const queue: Told[] = [];
    let page: (t: Told) => void = () => {};
    const deliver = () => { for (const t of queue.splice(0)) page(t); };
    const results: Pick<CommandResult, "clientSeq" | "status">[] = [];
    const session = new Session(store, join, {
      url: "ws://x/ws", storage: new MemoryStorage(),
      line: (tell) => { page = tell; return new Line(NO_STAFF, (t) => queue.push(t), (u) => new FakeSocket(u) as unknown as WebSocket); },
    }, { commandResult: ({ clientSeq, status }) => results.push({ clientSeq, status }) });
    session.start();
    const ws = FakeSocket.all[0];
    ws.open();
    welcomeAndSnapshot(ws, "t", 5n);
    ws.deliver({ msg: { case: "matchStatus", value: { phase: MatchPhase.RUNNING, speed: 1 } } });
    deliver();
    expect(session.state).toBe("open");
    ws.drop(); // the page hears of it later
    const seq = session.order({ case: "startOperations", value: { armyId: 1 } });
    const built = session.command({ case: "haltDivision", value: { divisionId: 1 } });
    expect([seq, built]).toEqual([1, 2]);
    deliver();
    expect(results).toEqual([{ clientSeq: 1, status: CommandStatus.REJECTED }, { clientSeq: 2, status: CommandStatus.REJECTED }]);
    expect([session.unsent(1), session.unsent(2), session.unsent(3)]).toEqual([true, true, false]);
    session.stop();
    vi.useRealTimers();
  });
});
