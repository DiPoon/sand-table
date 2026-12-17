// The page's end of the thread of the staff.

import type { Answer, Request } from "./staff-desk";

/** Answers requests one by one, in the order they were made. */
export interface StaffPort {
  ask(request: Request, done: (answer: Answer) => void): void;
  close(): void;
}

/** The staff in a thread of its own, so that a long tick of it holds up neither the drawing nor the clicks. */
export class StaffThread implements StaffPort {
  private readonly worker = new Worker(new URL("./staff-worker.ts", import.meta.url), { type: "module" });
  private waiting: ((answer: Answer) => void)[] = [];
  private broken = "";

  constructor() {
    this.worker.onmessage = ({ data }: MessageEvent<Answer>) => this.waiting.shift()?.(data);
    this.worker.onerror = (e) => {
      this.broken = e.message || "the thread of the staff did not start";
      for (const done of this.waiting.splice(0)) done({ error: this.broken });
    };
  }

  ask(request: Request, done: (answer: Answer) => void) {
    if (this.broken) return queueMicrotask(() => done({ error: this.broken }));
    this.waiting.push(done);
    this.worker.postMessage(request);
  }

  close() {
    this.waiting = [];
    this.worker.terminate();
  }
}

/** No staff: the messages of the server go straight through. For the checks of the store. */
export const NO_STAFF: StaffPort = {
  ask: (_, done) => done({}),
  close: () => {},
};
