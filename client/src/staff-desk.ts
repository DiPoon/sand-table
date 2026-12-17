// What the thread of the staff does with one request of the page. The worker (staff-worker.ts) runs
// it apart from the drawing; tests run it in place.

import type { Staff } from "./staff";

export interface Request {
  /** A ServerMessage, as it came. */
  message?: Uint8Array;
  /** With a Welcome: what was saved of this match, to go on from. */
  memory?: Uint8Array;
  /** A StaffOrder of the player. */
  order?: Uint8Array;
  /** Whether the match flows. While it is paused what there is to send stays with the staff. */
  send: boolean;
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
  /** The staff is broken and answers no more. */
  error?: string;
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
  if (request.send) {
    const commands = staff.commands();
    if (commands.length) {
      out.commands = commands;
      changed = true;
    }
  }
  if (changed) {
    out.plan = staff.plan();
    out.memory = staff.save();
  }
  return out;
}
