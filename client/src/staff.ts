// The staff (docs/operations.md) as the browser runs it: crates/staff-client, built to
// WebAssembly by `make staff-wasm`. It is fed the messages of the server as they came and answers
// in messages of staff.proto. One instance follows one connection, in a thread of its own. Another
// one on the page follows nothing and only says what an order would take on (area.ts).

import url from "./staff.wasm?url";

/** What crates/staff-client/src/exports.rs exports. */
interface Exports {
  memory: WebAssembly.Memory;
  input(len: number): number;
  output(): number;
  output_len(): number;
  receive(): number;
  order(): number;
  commands(): number;
  plan(): number;
  save(): number;
  restore(): number;
  chart(): number;
  designate(): number;
}

export class Staff {
  private constructor(private readonly wasm: Exports) {}

  static async load(bytes: BufferSource): Promise<Staff> {
    const { instance } = await WebAssembly.instantiate(bytes);
    return new Staff(instance.exports as unknown as Exports);
  }

  /** Takes a ServerMessage. True if there is a new view: then it is time for commands(). */
  receive(message: Uint8Array): boolean {
    this.put(message);
    return this.check(this.wasm.receive()) === 1;
  }

  /** Takes a StaffOrder, a change of the plan. Returns 0 or the RejectReason. */
  order(message: Uint8Array): number {
    this.put(message);
    return this.wasm.order();
  }

  /** The StaffCommands to send to the server now. */
  commands(): Uint8Array {
    return this.take(this.wasm.commands());
  }

  /** The StaffPlan to draw. */
  plan(): Uint8Array {
    return this.take(this.wasm.plan());
  }

  /** The plan and what the staff remembers, to be kept for each match and faction. */
  save(): Uint8Array {
    return this.take(this.wasm.save());
  }

  /** Goes on from what save() gave. Call it after the Welcome and before the Snapshot. */
  restore(memory: Uint8Array) {
    this.put(memory);
    this.check(this.wasm.restore());
  }

  /** Takes the map (StaticData) that designate() is about. It needs no connection. */
  chart(data: Uint8Array) {
    this.put(data);
    this.check(this.wasm.chart());
  }

  /**
   * The Mission that an order given now would take on, or nothing where it cannot be given. The
   * question: the player's faction, who holds each province and the level of its factory, a byte
   * each, and then the Task.
   */
  designate(question: Uint8Array): Uint8Array {
    this.put(question);
    return this.take(this.check(this.wasm.designate()));
  }

  private put(bytes: Uint8Array) {
    const at = this.wasm.input(bytes.length);
    // A call can grow the memory, which detaches its old buffer: look it up each time.
    new Uint8Array(this.wasm.memory.buffer, at, bytes.length).set(bytes);
  }

  private take(length: number): Uint8Array {
    return new Uint8Array(this.wasm.memory.buffer, this.wasm.output(), length).slice();
  }

  private check(result: number): number {
    if (result < 0) throw new Error(new TextDecoder().decode(this.take(this.wasm.output_len())));
    return result;
  }
}

/** Loads a new staff from the file built into the client each time it is called. The file is fetched until it comes once. */
export function staffLoader(): () => Promise<Staff> {
  let bytes: Promise<ArrayBuffer> | null = null;
  return () => {
    const fetched = (bytes ??= fetch(url).then((r) => {
      if (!r.ok) throw new Error(`${url}: ${r.status}`);
      return r.arrayBuffer();
    }));
    fetched.catch(() => {
      if (bytes === fetched) bytes = null; // the next start fetches it again
    });
    return fetched.then((b) => Staff.load(b));
  };
}
