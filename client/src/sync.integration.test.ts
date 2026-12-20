// Runs against a live server: SANDTABLE_WS=ws://127.0.0.1:8080/ws npm test
// The server should host a fresh match (e.g. --in-memory to disable persistence).
//
// Checks the store against the server's own View::apply: after a few hundred
// ticks of deltas with movement and battle, the view built by the store must
// equal a fresh snapshot of the same tick. The staff leads both sides, so the
// way of an order from the plan to the server and back is under test too.

import { readFileSync } from "node:fs";
import { join as path } from "node:path";
import { describe, expect, it } from "vitest";
import { fromBinary } from "@bufbuild/protobuf";
import { type CommandResult, MatchPhase, ServerMessageSchema } from "./gen/sandtable/v1/sandtable_pb";
import { MissionKind, TaskKind } from "./gen/sandtable/v1/staff_pb";
import { PlanMemory, type PlanStorage } from "./memory";
import { here } from "./line";
import { encodeClient, PROTOCOL_VERSION, Session, type SessionStorageLike } from "./net";
import { Staff } from "./staff";
import { answer } from "./staff-desk";
import { type Division, Store } from "./store";

const url = process.env.SANDTABLE_WS;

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

/** A player as the page has it, with the staff in place instead of in a worker. */
async function play(faction: string, storage: MemoryStorage) {
  const store = new Store();
  const staff = await Staff.load(readFileSync(path(import.meta.dirname, "staff.wasm")));
  const refused: CommandResult[] = [];
  const session = new Session(
    store,
    { matchId: "default", faction, playerName: faction },
    {
      url: url!, storage, memory: new PlanMemory(storage),
      line: here({ ask: (request, done) => done(answer(staff, request)), restart: () => { throw new Error("the staff failed"); }, close: () => {} }),
    },
    { commandResult: (r) => { if (r.reason) refused.push(r); } },
  );
  session.start();
  await until(`${faction} in the match`, () => store.joined && session.state === "open");
  return { faction, store, storage, session, refused };
}

/** What the server reported of a division, without the plan. */
const reported = ({ path: _, waypoints: __, post: ___, progress: ____, halt: _____, ...d }: Division) => d;

function until(what: string, cond: () => boolean, ms = 20_000): Promise<void> {
  return new Promise((resolve, reject) => {
    const t0 = Date.now();
    const iv = setInterval(() => {
      if (cond()) {
        clearInterval(iv);
        resolve();
      } else if (Date.now() - t0 > ms) {
        clearInterval(iv);
        reject(new Error("timed out waiting for " + what));
      }
    }, 10);
  });
}

/** Joins with a token on a raw socket and returns the store after the snapshot. */
async function freshView(faction: string, token: string): Promise<{ store: Store; ws: WebSocket }> {
  const store = new Store();
  const ws = new WebSocket(url!);
  ws.binaryType = "arraybuffer";
  ws.onopen = () =>
    ws.send(
      encodeClient({
        case: "hello",
        value: { protocolVersion: PROTOCOL_VERSION, matchId: "default", faction, playerName: "check", sessionToken: token },
      }),
    );
  ws.onmessage = (ev) => {
    const m = fromBinary(ServerMessageSchema, new Uint8Array(ev.data as ArrayBuffer));
    if (m.msg.case === "welcome") store.welcome(m.msg.value);
    if (m.msg.case === "snapshot") store.snapshot(m.msg.value);
  };
  await until("snapshot", () => store.tick >= 0);
  return { store, ws };
}

describe.skipIf(!url)("sync with a live server", () => {
  it("builds the same view from deltas as from a fresh snapshot", async () => {
    const players = [await play("azure", new MemoryStorage()), await play("crimson", new MemoryStorage())];
    const [a, b] = players;
    const host = players.find((p) => p.store.isHost)!;
    if (host.store.status!.phase === MatchPhase.LOBBY) host.session.send({ case: "startMatch", value: {} });
    host.session.send({ case: "setSpeed", value: { speed: 5 } });
    if (host.store.status!.paused) host.session.send({ case: "setPause", value: { paused: false } });
    await until("running", () => players.every(({ store: { status } }) => status?.phase === MatchPhase.RUNNING && !status.paused));

    const key = (st: Store, k: string) => st.static!.provinces.findIndex((p) => p.key === k);
    a.session.move(2, key(a.store, "p10")); // attack
    b.session.move(8, key(b.store, "p14"));
    // A front and a queued operation must survive a delta stream and a rejoin.
    const armyId = a.store.armies[0].id;
    let lastOrderId = a.store.armies[0].lastOrderId;
    const queue = (kind: TaskKind, ...keys: string[]) => a.session.order({
      case: "queueOrder",
      value: { armyId, orderId: ++lastOrderId, task: { kind, provinces: keys.map((k) => key(a.store, k)) } },
    });
    queue(TaskKind.FRONT, "p05");
    queue(TaskKind.OCCUPY, "p10");
    a.session.order({ case: "startOperations", value: { armyId } });
    let sawQueue = false;
    const start = a.store.tick;
    let sawBattle = false;
    let sawRemoval = false;
    const unsub = a.store.subscribe(() => {
      if (a.store.army(armyId)?.queue.length === 2) sawQueue = true;
      if (a.store.provinces.some((p) => p.inBattle)) sawBattle = true;
      if (a.store.lastRemoved.length > 0) sawRemoval = true;
    });
    await until("200 ticks", () => a.store.tick >= start + 200, 30_000);
    unsub();
    expect(sawQueue).toBe(true);
    expect(a.store.armies[0].queue[0]?.kind).toBe(MissionKind.FRONT);
    expect(a.store.armies[0]).toMatchObject({ lastOrderId, orderIds: [lastOrderId - 1n, lastOrderId] });

    a.session.send({ case: "setPause", value: { paused: true } });
    for (const p of players) {
      await until("paused " + p.faction, () => !!p.store.status?.paused && p.store.tick === p.store.status.tick);
    }
    // Planned while the match stands still: on the screen at once, and walked from the next tick.
    const reserve = a.store.divisions.filter((d) => d.own && !d.retreating).at(-1)!.id;
    const before = a.store.division(reserve)!;
    const goal = key(a.store, "p01") === before.province ? key(a.store, "p02") : key(a.store, "p01");
    a.session.move(reserve, goal);
    expect(a.store.division(reserve)!.path.at(-1)).toBe(goal);
    expect(a.store.division(reserve)!.walk).toEqual(before.walk);
    expect(players.flatMap((p) => p.refused)).toEqual([]);
    const plan = (store: Store) => ({ armies: store.armies, divisions: store.divisions.filter((d) => d.own) });
    for (const p of players) {
      const token = p.store.token;
      const planned = structuredClone(plan(p.store));
      p.session.stop(); // the fresh connection takes the slot over with the token
      const fresh = await freshView(p.faction, token);
      expect(fresh.store.tick).toBe(p.store.tick);
      expect(fresh.store.provinces).toEqual(p.store.provinces);
      expect(fresh.store.divisions.map(reported)).toEqual(p.store.divisions.map(reported));
      expect(fresh.store.corps().map((c) => [c.id, c.name, c.commander])).toEqual(p.store.corps().map((c) => [c.id, c.name, c.commander]));
      fresh.ws.close();
      await new Promise((done) => setTimeout(done, 100)); // until the server has seen it go
      // A reload goes on with the plan as it was, and the match with what was planned.
      const again = await play(p.faction, p.storage);
      expect(plan(again.store)).toEqual(planned);
      if (p !== a) continue;
      again.session.send({ case: "setPause", value: { paused: false } });
      await until("the reserve on its way", () => {
        const d = again.store.division(reserve);
        return !d || d.retreating || d.walk.path.at(-1) === goal || d.province === goal;
      });
      again.session.send({ case: "setPause", value: { paused: true } });
      // The match has moved on: the other player is compared at the tick it stopped at.
      await until("paused again", () => !!again.store.status?.paused && again.store.tick === again.store.status.tick);
      await until(`${b.faction} at the same tick`, () => b.store.tick === again.store.tick);
      again.session.stop();
    }
    expect(sawBattle).toBe(true);
    console.log(`checked at tick ${a.store.tick}; azure saw a removal: ${sawRemoval}`);
  }, 60_000);
});
