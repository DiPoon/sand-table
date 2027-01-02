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
  expect_answers(): void;
  defer_far_turns(): void;
  hear(number: number): void;
  order(): number;
  commands(): number;
  send_deferred(): number;
  plan(): number;
  keep(): number;
  forgotten(): number;
  short(): number;
  read_handed_over(): number;
  chart(): number;
  designate(): number;
  route(): number;
}

export class Staff {
  private constructor(private readonly wasm: Exports) {}

  static async load(bytes: BufferSource): Promise<Staff> {
    const { instance } = await WebAssembly.instantiate(bytes);
    return new Staff(instance.exports as unknown as Exports);
  }

  /** Takes a ServerMessage. True if there is a new view, or corps changed hands or a partner their plans: then it is time for commands(), plan() and keep(). */
  receive(message: Uint8Array): boolean {
    this.put(message);
    return this.check(this.wasm.receive()) === 1;
  }

  /**
   * From the next Snapshot on hear() will tell of the answer to every march and change of corps. Without this the staff gives a march again that
   * the next view does not show.
   */
  expectAnswers() {
    this.wasm.expect_answers();
  }

  /**
   * From the next Snapshot on a march is held back while the division's next steps are the same without it (docs/operations.md
   * section 7). It goes once the turn comes near, or with sendDeferred().
   */
  deferFarTurns() {
    this.wasm.defer_far_turns();
  }

  /**
   * The server has answered a march, a halt or a change of corps, by its number among those that commands() gave since the last Welcome, from 1.
   * Until then it is taken to be on the way, and is not given again. After it the next view shows whether it was applied.
   */
  hear(number: number) {
    this.wasm.hear(number);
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

  /** The StaffCommands to send to the server now, with the marches held back until now: the page is going. */
  sendDeferred(): Uint8Array {
    return this.take(this.wasm.send_deferred());
  }

  /** The StaffPlan to draw. */
  plan(): Uint8Array {
    return this.take(this.wasm.plan());
  }

  /**
   * The plans for the server to keep, if they are not what it gave with the Welcome or what this gave last. `decided`: more
   * than the ground that the operations follow has changed.
   */
  keep(): { plans: Uint8Array; decided: boolean } | undefined {
    const change = this.wasm.keep();
    return change ? { plans: this.take(this.wasm.output_len()), decided: change === 2 } : undefined;
  }

  /** Why the plans that came with the last Welcome could not be read, or "". Says it once. */
  forgotten(): string {
    return new TextDecoder().decode(this.take(this.wasm.forgotten()));
  }

  /** How many divisions sent somewhere go, since the last Snapshot, only as far as the server has their way. Says it once. */
  short(): number {
    return this.wasm.short();
  }

  /** The number of the last HandedOver, once what came over is in the plans of keep(), or 0. Says it once: for the server, after those plans. */
  readHandedOver(): number {
    return this.wasm.read_handed_over();
  }

  /** Takes the map (StaticData) that designate() is about. It needs no connection. */
  chart(data: Uint8Array) {
    this.put(data);
    this.check(this.wasm.chart());
  }

  /**
   * The Mission that an order given now would take on, or nothing where it cannot be given. The
   * question: the player's faction, then who holds each province, the level of its factory and that
   * of its hub, a byte each, and then the Task.
   */
  designate(question: Uint8Array): Uint8Array {
    this.put(question);
    return this.take(this.check(this.wasm.designate()));
  }

  /**
   * The provinces that a division sent somewhere now would go through, as numbers of four bytes, or
   * nothing where it cannot go. The question: the player's faction and the type of the unit, a byte
   * each, where it is and where it goes, four bytes each, and then who holds each province, a byte each.
   */
  route(question: Uint8Array): Uint8Array {
    this.put(question);
    return this.take(this.check(this.wasm.route()));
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
