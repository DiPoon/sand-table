// What the staff does with one request of the line (line.ts): a message of the server or an order
// of the player. The thread of the staff (staff-worker.ts) runs it apart from the drawing; tests run
// it in place.

import type { Staff } from "./staff";
import type { StaffPort } from "./staff-link";

export interface Request {
  /** A ServerMessage, as it came. */
  message?: Uint8Array;
  /** With a Welcome: what was saved of this match, to go on from. */
  memory?: Uint8Array;
  /** A StaffOrder of the player. */
  order?: Uint8Array;
}

export interface Answer {
  /** The StaffPlan. Absent when nothing changed. */
  plan?: Uint8Array;
  /** The StaffCommands to send now. */
  commands?: Uint8Array;
  /** What to save, when the plan or what the server knows of it changed. */
  memory?: Uint8Array;
  /** Why an order was refused: a RejectReason. */
  refusal?: number;
  /** The saved memory was of no use. The plan starts empty. */
  forgotten?: string;
  /** The staff could not follow, and answers no more. */
  error?: string;
  /** With an error: the staff never started (its file or its thread), so what was saved is not to blame. */
  unstarted?: boolean;
}

export function answer(staff: Staff, request: Request): Answer {
  const out: Answer = {};
  let changed = false;
  if (request.message) changed = staff.receive(request.message);
  if (request.memory) {
    try {
      staff.restore(request.memory);
    } catch (e) {
      out.forgotten = String(e);
    }
  }
  if (request.order) {
    out.refusal = staff.order(request.order);
    changed = !out.refusal;
  }
  const commands = staff.commands();
  if (commands.length) out.commands = commands;
  if (changed || out.commands) {
    out.plan = staff.plan();
    out.memory = staff.save();
  }
  return out;
}

/**
 * The staff in this very thread: it answers at once, once it is loaded. Until then the requests
 * wait, in turn. If it cannot be loaded, or fails on a request, it answers every request after that
 * with the error.
 */
export class StaffDesk implements StaffPort {
  private staff: Staff | null = null;
  private broken = "";
  private unstarted = false;
  private waiting: [Request, (answer: Answer) => void][] = [];
  private loading: Promise<void> | null = null;

  constructor(private readonly load: () => Promise<Staff>) {
    this.restart();
  }

  ask(request: Request, done: (answer: Answer) => void) {
    if (this.loading) this.waiting.push([request, done]);
    else done(this.answer(request));
  }

  restart() {
    this.staff = null;
    this.broken = "";
    this.unstarted = false;
    this.waiting = [];
    const loading: Promise<void> = this.load().then(
      (staff) => {
        if (this.loading === loading) this.staff = staff;
      },
      (e: unknown) => {
        if (this.loading !== loading) return;
        this.broken = String(e);
        this.unstarted = true;
      },
    ).then(() => {
      if (this.loading !== loading) return;
      this.loading = null;
      for (const [request, done] of this.waiting.splice(0)) done(this.answer(request));
    });
    this.loading = loading;
  }

  close() {
    this.loading = null;
    this.waiting = [];
    this.staff = null;
    this.broken = "closed";
  }

  private answer(request: Request): Answer {
    if (this.staff && !this.broken) {
      try {
        return answer(this.staff, request);
      } catch (e) {
        // It may have stopped in the middle of something, or missed a view. Nothing it says after this can be trusted.
        this.broken = String(e);
      }
    }
    return { error: this.broken || "no staff", unstarted: this.unstarted };
  }
}
