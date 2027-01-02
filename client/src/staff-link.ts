// The page's end of the thread of the staff, which holds the connection to the server as well
// (line.ts, docs/operations.md section 8).

import type { Begin, LinePort, Numbered, Seen, Told } from "./line";
import type { Answer, Request } from "./staff-desk";

/** Answers requests one by one, in the order they were made. */
export interface StaffPort {
  ask(request: Request, done: (answer: Answer) => void): void;
  /** Starts over with an empty staff. What was asked of the old one is not answered any more. */
  restart(): void;
  close(): void;
}

/** No staff: the messages of the server go straight through. For the checks of the store. */
export const NO_STAFF: StaffPort = {
  ask: (_, done) => done({}),
  restart: () => {},
  close: () => {},
};

/** What the page posts to the thread: a call of {@link LinePort}. */
export type Asked =
  | { start: Begin }
  | { order: [seq: number, order: Uint8Array, posts: boolean, seen: Seen] }
  | { orders: [orders: Numbered[], seen: Seen] }
  | { send: [message: Uint8Array<ArrayBuffer>, seq: number, seen: Seen | null] }
  | { reconnect: number }
  | { leave: true }
  | { stop: true };

/**
 * The connection and the staff in a thread of their own (staff-worker.ts): a view is answered and
 * its marches sent there, so that neither waits for the page to draw. If the thread does not start
 * at all, they run in the page instead, as they did before (`fallback`), and the page is told: late in
 * a match it stands still for as long as the staff thinks.
 */
export class StaffThread implements LinePort {
  private worker: Worker | null = null;
  private heard = false;
  /** What was asked of the thread, to ask again of the fallback. */
  private asked: Asked[] = [];
  private here: LinePort | null = null;
  private falling = false;
  /** The orders of the click or key that is being handled, and what the player saw. */
  private batch: { orders: Numbered[]; seen: Seen } | null = null;

  constructor(
    private readonly tell: (told: Told) => void,
    private readonly fallback: (tell: (told: Told) => void) => Promise<LinePort>,
    spawn: () => Worker = () => new Worker(new URL("./staff-worker.ts", import.meta.url), { type: "module" }),
  ) {
    try {
      this.worker = spawn();
    } catch (e) {
      this.fail(e); // no workers here, or none of this kind
      return;
    }
    this.worker.onmessage = ({ data }: MessageEvent<Told>) => {
      this.heard = true;
      this.asked = [];
      this.tell(data);
    };
    this.worker.onerror = (e) => {
      if (this.heard) return console.error("the thread of the staff:", e.message || e);
      this.fail(e.message || e);
    };
  }

  /** The thread never started (its file, or no workers): nothing of it went out yet. The line runs here. */
  private fail(why: unknown) {
    if (this.falling) return;
    this.falling = true;
    console.error("the thread of the staff did not start, so it runs in the page:", why);
    this.worker?.terminate();
    this.worker = null;
    this.fallback(this.tell).then(
      (line) => {
        this.here = line;
        this.tell({ kind: "staff", what: "inpage" });
        for (const asked of this.asked.splice(0)) pass(line, asked);
      },
      (e: unknown) => {
        // No connection at all: the page says the staff did not start, and the match never shows.
        console.error("the line could not start in the page either:", e);
        this.tell({ kind: "staff", what: "unstarted" });
      },
    );
  }

  start(begin: Begin) {
    this.post({ start: begin });
  }

  /**
   * A click with many divisions picked gives an order for each. They go together once it is handled, and the staff thinks once
   * about all of them: late in a match a thought takes as long as a tick, and the views would wait for one after the other.
   * A change of corps goes alone, as its command has the number of the order.
   */
  order(seq: number, order: Uint8Array, posts: boolean, seen: Seen) {
    if (posts) return this.post({ order: [seq, order, posts, seen] }, [order.buffer as ArrayBuffer]);
    // Nothing that the line tells gets to the page while it handles a click: they all saw the same.
    if (this.batch) return void this.batch.orders.push([seq, order]);
    this.batch = { orders: [[seq, order]], seen };
    queueMicrotask(() => this.flush());
  }

  orders(orders: Numbered[], seen: Seen) {
    for (const [seq, order] of orders) this.order(seq, order, false, seen);
  }

  /** Hands over the orders that were gathered. */
  private flush() {
    const { batch } = this;
    if (!batch) return;
    this.batch = null;
    this.post({ orders: [batch.orders, batch.seen] }, batch.orders.map(([, order]) => order.buffer as ArrayBuffer));
  }

  send(message: Uint8Array<ArrayBuffer>, seq: number, seen: Seen | null) {
    this.post({ send: [message, seq, seen] }, [message.buffer]);
  }

  reconnect(generation: number) {
    this.post({ reconnect: generation });
  }

  leave() {
    this.post({ leave: true });
  }

  stop() {
    this.post({ stop: true });
  }

  private post(asked: Asked, transfer: ArrayBuffer[] = []) {
    this.flush(); // in the order the player gave them
    if (this.here) return pass(this.here, asked);
    if (this.heard) return this.worker?.postMessage(asked, transfer);
    this.asked.push(asked); // kept until the thread is heard from, in case it never is
    this.worker?.postMessage(asked);
  }
}

/** Calls the line as the page asked. */
export function pass(line: LinePort, asked: Asked) {
  if ("start" in asked) line.start(asked.start);
  else if ("order" in asked) line.order(...asked.order);
  else if ("orders" in asked) line.orders(...asked.orders);
  else if ("send" in asked) line.send(...asked.send);
  else if ("reconnect" in asked) line.reconnect(asked.reconnect);
  else if ("leave" in asked) line.leave();
  else line.stop();
}
