// Reads the plan of the staff faster than the library alone. It comes with every tick, whole, with the way of every
// division: late in a match over half a megabyte, of which nineteen divisions in twenty are as they were a tick ago.
// One with the same bytes as in the plan before is not read again, but taken from there.
//
// The library reads all the rest: here only the divisions and their numbers are found among the bytes. Nothing that
// comes from here may be changed by who gets it: the next plan may have the same objects. Nor may the bytes that are
// given to it be written over later: the next plan is compared with them (`Staff.plan` gives a copy each time).
//
// The library reads a field of the type `bytes` as a view into what it reads from. The plan has none. With one outside
// of the divisions, `rest` could not be used for the next plan again.

import { fromBinary } from "@bufbuild/protobuf";
import { type DivisionPlan, DivisionPlanSchema, type StaffPlan, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";

const PLANS = StaffPlanSchema.field.divisions.number;
const PLAN_ID = DivisionPlanSchema.field.id.number;

const BYTES = 2; // the kind of a field that says how long it is

/** One message, to be read from the front. Every number that is read by hand here has 32 bits at most. */
class Reader {
  at = 0;
  private readonly words: DataView;

  constructor(readonly bytes: Uint8Array) {
    this.words = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  varint(): number {
    const { bytes } = this;
    let at = this.at;
    let byte = bytes[at++];
    let value = byte & 127;
    for (let scale = 128; byte > 127; scale *= 128) {
      byte = bytes[at++]; // undefined beyond the end, which ends the loop: `within` says so
      value += (byte & 127) * scale;
    }
    this.at = at;
    return value;
  }

  /** Goes past the content of a field, given its number and kind. Where it starts, for one that says how long it is. */
  pass(tag: number): number {
    const kind = tag & 7;
    if (kind === BYTES) {
      const length = this.varint();
      const start = this.at;
      this.at += length;
      return start;
    }
    if (kind === 0) this.varint();
    else if (kind === 1) this.at += 8;
    else if (kind === 5) this.at += 4;
    else throw new Error("a field of an unknown kind");
    return this.at;
  }

  within(end: number) {
    if (this.at > end) throw new Error("the message ends within a field");
  }

  /** Whether the bytes from `at` to `end` are those of another message. Four at a time: they are half a megabyte in every tick. */
  same(at: number, end: number, other: Reader, from: number, to: number): boolean {
    if (end - at !== to - from) return false;
    const [mine, others] = [this.words, other.words];
    const off = from - at;
    for (; at + 4 <= end; at += 4) if (mine.getInt32(at) !== others.getInt32(at + off)) return false;
    for (; at < end; at++) if (this.bytes[at] !== other.bytes[at + off]) return false;
    return true;
  }
}

/** A division of the plan before, and where it was in it. */
interface Known {
  at: number;
  end: number;
  value: DivisionPlan;
}

export class PlanReader {
  private last = new Reader(new Uint8Array(0));
  private known = new Map<number, Known>();
  /** What is left of a plan without its divisions. */
  private rest = new Uint8Array(0);

  /** The plan, as `fromBinary` reads it. The divisions of which nothing changed are the very same objects. */
  read(bytes: Uint8Array): StaffPlan {
    const { last } = this;
    const reader = new Reader(bytes);
    const { length } = bytes;
    if (this.rest.length < length) this.rest = new Uint8Array(length);
    let left = 0;
    const known = new Map<number, Known>();
    const divisions: DivisionPlan[] = [];
    while (reader.at < length) {
      const from = reader.at;
      const tag = reader.varint();
      const at = reader.pass(tag);
      const end = reader.at;
      reader.within(length);
      if (tag !== PLANS * 8 + BYTES) {
        this.rest.set(bytes.subarray(from, end), left);
        left += end - from;
        continue;
      }
      // Its number is what it starts with. Those of which it is not all count as number 0, so that each is compared with
      // the last of them: read anew more often, never wrong, as the same bytes are the same division.
      reader.at = at;
      const id = at < end && reader.varint() === PLAN_ID * 8 ? reader.varint() : 0;
      reader.at = end;
      const old = this.known.get(id);
      const value = old && reader.same(at, end, last, old.at, old.end) ? old.value : fromBinary(DivisionPlanSchema, bytes.subarray(at, end));
      known.set(id, { at, end, value });
      divisions.push(value);
    }
    const plan = fromBinary(StaffPlanSchema, this.rest.subarray(0, left));
    plan.divisions = divisions;
    this.last = reader;
    this.known = known;
    return plan;
  }
}
