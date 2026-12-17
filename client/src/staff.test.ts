// The staff in WebAssembly against the session that crates/staff-client/tests/session.rs recorded
// with a real room: fed the same bytes, it must give the same bytes as the native build.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fromBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { StaffCommandsSchema } from "./gen/sandtable/v1/staff_pb";
import { Staff } from "./staff";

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
