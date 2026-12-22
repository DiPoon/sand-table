// The staff in WebAssembly against the session that crates/staff-client/tests/session.rs recorded
// with a real room: fed the same bytes, it must give the same bytes as the native build. Then the
// desk that runs it in the thread of the line.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fromBinary } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { StaffCommandsSchema, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { Staff, staffLoader } from "./staff";
import { type Answer, answer, StaffDesk } from "./staff-desk";

const wasm = readFileSync(join(import.meta.dirname, "staff.wasm"));
const tape = readFileSync(join(import.meta.dirname, "../../testdata/reference/staff-client/session.bin"));

const kinds = ["open", "receive", "order", "commands", "plan", "save", "restore"] as const;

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
        case "restore":
          staff.restore(call.bytes);
          break;
        default: {
          const given = staff[call.kind]();
          expect(Buffer.compare(given, call.bytes), where).toBe(0);
          if (call.kind === "commands") {
            const { commands } = fromBinary(StaffCommandsSchema, given);
            marches += commands.filter((c) => c.cmd.case === "marchDivision").length;
          }
        }
      }
    }
    expect([...seen.keys()].sort()).toEqual([...kinds].sort());
    expect(marches).toBeGreaterThan(10);
  });

  it("says why it cannot read something, and goes on", async () => {
    const staff = await Staff.load(wasm);
    expect(() => staff.receive(new Uint8Array([0xff, 0xff]))).toThrow("not a message");
    expect(() => staff.restore(new Uint8Array())).toThrow("no welcome yet");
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

it("says that a saved plan was of no use, empty or damaged", async () => {
  const welcome = calls().find((c) => c.kind === "receive")!;
  // The page hands on what is no base64 as nothing at all (memory.ts).
  for (const memory of [new Uint8Array(), new Uint8Array([1, 2, 3])]) {
    expect(answer(await Staff.load(wasm), { message: welcome.bytes, memory }).forgotten).toBeTruthy();
  }
  expect(answer(await Staff.load(wasm), { message: welcome.bytes }).forgotten).toBeUndefined();
});

it("switches the production list on for a plan that starts empty, and leaves a saved one as it is", async () => {
  const { bytes: message } = calls().find((c) => c.kind === "receive")!;
  const asked = async (memory?: Uint8Array, producing = true) => {
    const staff = await Staff.load(wasm);
    answer(staff, { message, memory, producing });
    return { staff, list: fromBinary(StaffPlanSchema, staff.plan()).production!.list! };
  };
  const off = await asked(undefined, false);
  expect(off.list.lines.filter((line) => !line.on)).toHaveLength(6);
  // Only that: the order of the lines and their goals are the standard ones.
  const on = { ...off.list, lines: off.list.lines.map((line) => ({ ...line, on: true })) };
  expect((await asked()).list).toEqual(on);
  expect((await asked(off.staff.save())).list).toEqual(off.list);
  expect((await asked(new Uint8Array([1, 2, 3]))).list).toEqual(on);
});
