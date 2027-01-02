// The staff in WebAssembly against the session that crates/staff-client/tests/session.rs recorded
// with a real room: fed the same bytes, it must give the same bytes as the native build. Then the
// desk that runs it in the thread of the line.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { KeepPlansSchema, ServerMessageSchema } from "./gen/sandtable/v1/sandtable_pb";
import { StaffCommandsSchema, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { Staff, staffLoader } from "./staff";
import { type Answer, answer, type Request, StaffDesk } from "./staff-desk";

const wasm = readFileSync(join(import.meta.dirname, "staff.wasm"));
const tape = readFileSync(join(import.meta.dirname, "../../testdata/reference/staff-client/session.bin"));

const kinds = ["open", "receive", "order", "commands", "plan", "keep"] as const;

interface Call {
  kind: (typeof kinds)[number];
  result: number;
  bytes: Uint8Array;
}

function calls(): Call[] {
  const out: Call[] = [];
  let at = 4;
  for (let n = tape.readUInt32LE(0); n > 0; n--) {
    const length = tape.readUInt32LE(at + 5);
    const bytes = new Uint8Array(tape.subarray(at + 9, at + 9 + length));
    out.push({ kind: kinds[tape.readUInt8(at)], result: tape.readInt32LE(at + 1), bytes });
    at += 9 + length;
  }
  expect(at).toBe(tape.length);
  return out;
}

describe("the staff in WebAssembly", () => {
  it("answers like the native build, over a reload too", async () => {
    let staff: Staff | undefined;
    let marches = 0;
    const seen = new Map<string, number>();
    const plans: [given: Uint8Array, recorded: Uint8Array][] = [];
    for (const [n, call] of calls().entries()) {
      const where = `call ${n}, ${call.kind}`;
      seen.set(call.kind, (seen.get(call.kind) ?? 0) + 1);
      if (call.kind === "open") {
        staff = await Staff.load(wasm);
        continue;
      }
      if (!staff) throw new Error("the tape starts without an instance");
      switch (call.kind) {
        case "receive":
          expect(staff.receive(call.bytes), where).toBe(call.result === 1);
          break;
        case "order":
          expect(staff.order(call.bytes), where).toBe(call.result);
          break;
        case "keep": {
          const given = staff.keep();
          expect(given ? (given.decided ? 2 : 1) : 0, where).toBe(call.result);
          expect(Buffer.compare(given?.plans ?? new Uint8Array(), call.bytes), where).toBe(0);
          break;
        }
        default: {
          const given = staff[call.kind]();
          expect(Buffer.compare(given, call.bytes), where).toBe(0);
          if (call.kind === "plan") plans.push([given, call.bytes]);
          if (call.kind === "commands") {
            const { commands } = fromBinary(StaffCommandsSchema, given);
            marches += commands.filter((c) => c.cmd.case === "marchDivision").length;
          }
        }
      }
    }
    expect([...seen.keys()].sort()).toEqual([...kinds].sort());
    expect(marches).toBeGreaterThan(10);
    // Each is a copy that no later call writes over: the page compares a plan with the one before (plan-reader.ts).
    expect(plans.length).toBeGreaterThan(10);
    expect(plans.filter(([given, recorded]) => Buffer.compare(given, recorded))).toEqual([]);
  });

  it("says why it cannot read something, and goes on", async () => {
    const staff = await Staff.load(wasm);
    expect(() => staff.receive(new Uint8Array([0xff, 0xff]))).toThrow("not a message");
    expect([staff.keep(), staff.forgotten(), staff.short()]).toEqual([undefined, "", 0]);
    expect(staff.commands().length).toBe(0);
    const welcome = calls().find((call) => call.kind === "receive");
    expect(staff.receive(welcome!.bytes)).toBe(false);
  });
});

describe("the staff in the thread of the line", () => {
  const welcome = () => calls().find((call) => call.kind === "receive")!.bytes;

  it("answers in turn once it is loaded, and after a restart only what is asked of the new one", async () => {
    let loaded!: (staff: Staff) => void;
    const desk = new StaffDesk(() => new Promise((resolve) => (loaded = resolve)));
    const answers: string[] = [];
    desk.ask({ message: welcome() }, (a) => answers.push(`first ${a.error ?? "ok"}`));
    desk.ask({}, () => answers.push("second"));
    expect(answers).toEqual([]);
    loaded(await Staff.load(wasm));
    await vi.waitFor(() => expect(answers).toEqual(["first ok", "second"]));
    desk.ask({}, () => answers.push("at once"));
    expect(answers.at(-1)).toBe("at once");
    desk.restart();
    const old = loaded;
    desk.ask({}, () => answers.push("never")); // waits for a staff that is given up next
    desk.restart();
    desk.ask({}, () => answers.push("new"));
    loaded(await Staff.load(wasm));
    old(await Staff.load(wasm));
    await vi.waitFor(() => expect(answers.at(-1)).toBe("new"));
    expect(answers).not.toContain("never");
  });

  it("gives a march again only when the server has answered it and the next view does not show it", async () => {
    const desk = new StaffDesk(() => Staff.load(wasm));
    const ask = (request: Request) => new Promise<Answer>((done) => desk.ask(request, done));
    const marches = ({ commands }: Answer) => {
      const given = commands ? fromBinary(StaffCommandsSchema, commands).commands : [];
      return given.filter(({ cmd }) => cmd.case === "marchDivision" || cmd.case === "haltDivision").length;
    };
    // The recorded match up to the first marches.
    let tick = 0n;
    let given = 0;
    for (const { kind, bytes } of calls()) {
      if (kind !== "receive" && kind !== "order") continue;
      if (kind === "receive") {
        const { msg } = fromBinary(ServerMessageSchema, bytes);
        if (msg.case === "snapshot" || msg.case === "delta") tick = msg.value.tick;
      }
      given = marches(await ask(kind === "receive" ? { message: bytes } : { order: bytes }));
      if (given) break;
    }
    expect(given).toBeGreaterThan(0);
    // From here on nothing that was given is applied.
    const next = () => toBinary(ServerMessageSchema, create(ServerMessageSchema, { msg: { case: "delta", value: { tick: ++tick } } }));
    for (let i = 0; i < 5; i++) expect(marches(await ask({ message: next() })), "on the way").toBe(0);
    const heard = Array.from({ length: given }, (_, i) => i + 1);
    expect(marches(await ask({ message: next(), heard })), "lost").toBe(given);
    expect(marches(await ask({ message: next() })), "on the way again").toBe(0);
  });

  it("takes or refuses each of the orders given at one go in turn, and thinks once about all", () => {
    const calls: string[] = [];
    const nothing = new Uint8Array();
    const staff = {
      order: ([refusal]: Uint8Array) => (calls.push("order"), refusal),
      commands: () => (calls.push("commands"), nothing),
      plan: () => (calls.push("plan"), nothing),
      keep: () => void calls.push("keep"),
    } as unknown as Staff;
    const orders = (...refusals: number[]) => answer(staff, { orders: refusals.map((r) => new Uint8Array([r])) });
    expect(orders(0, 7, 0)).toMatchObject({ refusals: [0, 7, 0], plan: nothing });
    expect(calls.splice(0)).toEqual(["order", "order", "order", "commands", "plan", "keep"]);
    expect(orders(7, 7).plan, "nothing changed").toBeUndefined();
  });

  it("hears of what does not come before the view that comes with it, and writes one plan for all", () => {
    const calls: string[] = [];
    const nothing = new Uint8Array();
    const staff = {
      hear: (n: number) => void calls.push(`hear ${n}`),
      order: ([n]: Uint8Array) => (calls.push(`order ${n}`), 0),
      receive: () => (calls.push("receive"), true),
      forgotten: () => "",
      short: () => 0,
      commands: () => (calls.push("commands"), nothing),
      plan: () => (calls.push("plan"), nothing),
      keep: () => void calls.push("keep"),
      readHandedOver: () => (calls.push("read"), 3),
    } as unknown as Staff;
    const { read } = answer(staff, { message: nothing, heard: [4], dropped: [new Uint8Array([1]), new Uint8Array([2])] });
    expect(calls).toEqual(["hear 4", "order 1", "order 2", "receive", "commands", "plan", "keep", "read"]);
    expect(read).toBe(3);
  });

  it("answers every request with the error once it failed, or never loaded", async () => {
    const desk = new StaffDesk(() => Staff.load(wasm));
    const got: Answer[] = [];
    desk.ask({ message: new Uint8Array([0xff, 0xff]) }, (a) => got.push(a));
    desk.ask({ message: welcome() }, (a) => got.push(a));
    await vi.waitFor(() => expect(got).toHaveLength(2));
    expect(got.map((a) => [a.error?.includes("not a message"), a.unstarted])).toEqual([[true, false], [true, false]]);
    const none = new StaffDesk(() => Promise.reject(new Error("404")));
    none.ask({}, (a) => got.push(a));
    await vi.waitFor(() => expect(got).toHaveLength(3));
    expect(got[2]).toEqual({ error: "Error: 404", unstarted: true });
  });

  it("fetches its file again after it failed to come", async () => {
    const fetches = vi.fn()
      .mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValue(new Response(wasm));
    vi.stubGlobal("fetch", fetches);
    try {
      const load = staffLoader();
      await expect(load()).rejects.toThrow("503");
      expect(await load()).toBeInstanceOf(Staff);
      expect(await load()).toBeInstanceOf(Staff);
      expect(fetches).toHaveBeenCalledTimes(2);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

it("says that the plans the server kept were of no use, but not of a match without any, or with none on purpose", async () => {
  const message = fromBinary(ServerMessageSchema, calls().find((c) => c.kind === "receive")!.bytes);
  if (message.msg.case !== "welcome") throw new Error("the first message is no welcome");
  for (const [plans, useless] of [[undefined, false], [[], false], [[1, 2, 3], true]] as const) {
    message.msg.value.keptPlans = plans && create(KeepPlansSchema, { serial: 1, plans: new Uint8Array(plans) });
    const { forgotten } = answer(await Staff.load(wasm), { message: toBinary(ServerMessageSchema, message) });
    expect(forgotten !== undefined, `${plans}`).toBe(useless);
  }
});

it("switches on every line of the production list where the plans begin, nothing else, and gives that to keep", async () => {
  const [welcome, snapshot] = calls().filter((c) => c.kind === "receive").map((c) => c.bytes);
  const joined = async (begins: boolean) => {
    const staff = await Staff.load(wasm);
    answer(staff, { message: welcome });
    const given = answer(staff, { message: snapshot, begins });
    return { given, plan: fromBinary(StaffPlanSchema, given.plan!) };
  };
  const [plain, begun] = [await joined(false), await joined(true)];
  const off = plain.plan.production!.list!;
  expect(off.lines.filter((line) => !line.on)).toHaveLength(6);
  // The order of the lines and their goals are the standard ones.
  expect(begun.plan.production!.list).toEqual({ ...off, lines: off.lines.map((line) => ({ ...line, on: true })) });
  expect(begun.given.commands).toEqual(plain.given.commands);
  expect([plain.given.keep, begun.given.keep?.decided]).toEqual([undefined, true]);
});

it("leaves the list off where what the server kept cannot be read, as after an update that changed its form", async () => {
  const [welcome, snapshot] = calls().filter((c) => c.kind === "receive").map((c) => c.bytes);
  const first = await Staff.load(wasm);
  answer(first, { message: welcome });
  const { plans } = answer(first, { message: snapshot, begins: true }).keep!;
  const back = async (plans: Uint8Array<ArrayBuffer>) => {
    const message = fromBinary(ServerMessageSchema, welcome);
    if (message.msg.case !== "welcome") throw new Error("the first message is no welcome");
    message.msg.value.keptPlans = create(KeepPlansSchema, { serial: 1, plans });
    const staff = await Staff.load(wasm);
    const { forgotten } = answer(staff, { message: toBinary(ServerMessageSchema, message) });
    const { plan } = answer(staff, { message: snapshot, begins: false });
    return { forgotten, on: fromBinary(StaffPlanSchema, plan!).production!.list!.lines.filter((line) => line.on).length };
  };
  expect(await back(new Uint8Array(plans))).toEqual({ forgotten: undefined, on: 9 });
  // The number of the form comes after four bytes of a mark.
  const older = new Uint8Array(plans);
  // The one right before is still read (ALONE in crates/staff/src/codec.rs).
  new DataView(older.buffer).setUint32(4, new DataView(older.buffer).getUint32(4, true) - 2, true);
  expect(await back(older)).toEqual({ forgotten: expect.stringContaining("format"), on: 3 });
});
