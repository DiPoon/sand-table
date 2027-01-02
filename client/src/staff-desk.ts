// What the staff does with one request of the line (line.ts): a message of the server or an order
// of the player. The thread of the staff (staff-worker.ts) runs it apart from the drawing; tests run
// it in place.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { StaffOrderSchema, StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import type { Staff } from "./staff";
import type { StaffPort } from "./staff-link";

export interface Request {
  /** The marches and changes of corps of the staff that the server answered before the message, by number (Staff.hear). */
  heard?: number[];
  /** Works and sends of the staff that do not come, known before the message: a StaffOrder (DroppedCommand) each. */
  dropped?: Uint8Array[];
  /** A ServerMessage, as it came. */
  message?: Uint8Array;
  /** With a Snapshot: the server keeps no plans of this match yet. They begin with the production list switched on. */
  begins?: boolean;
  /** A StaffOrder of the player. */
  order?: Uint8Array;
  /** StaffOrders that the player gave at one go: each is taken or refused in turn, and the staff thinks once about all. */
  orders?: Uint8Array[];
  /** The page is going: the marches that the staff holds back go now. Alone in its request. */
  leaving?: boolean;
}

export interface Answer {
  /** The StaffPlan. Absent when nothing changed. */
  plan?: Uint8Array;
  /** The StaffCommands to send now. */
  commands?: Uint8Array;
  /** The plans for the server to keep, when they are not the last ones given out. `decided`: more than the ground changed. */
  keep?: { plans: Uint8Array; decided: boolean };
  /** Why an order was refused: a RejectReason. */
  refusal?: number;
  /** The same for each of `orders`, 0 for those taken. */
  refusals?: number[];
  /** Why the plans the server kept were of no use. The plan starts empty. */
  forgotten?: string;
  /** On joining again: how many divisions sent somewhere go only as far as the server has their way. */
  short?: number;
  /** The number of the last HandedOver that the staff has gone by, for the server to hear of after the plans. */
  read?: number;
  /** The staff could not follow, and answers no more. */
  error?: string;
  /** With an error: the staff never started (its file or its thread), so what was kept is not to blame. */
  unstarted?: boolean;
}

/**
 * Switches on every line of the production list (docs/economy.md section 12); their order and goals stay. The plans differ from
 * the first ones by that, so they go to the server at once, and a page that comes back finds the list as the player left it.
 */
function switchOn(staff: Staff) {
  const list = fromBinary(StaffPlanSchema, staff.plan()).production?.list;
  if (!list) return;
  for (const line of list.lines) line.on = true;
  const refusal = staff.order(toBinary(StaffOrderSchema, create(StaffOrderSchema, { order: { case: "setProduction", value: { list } } })));
  if (refusal) console.warn("the production list could not be switched on:", refusal);
}

export function answer(staff: Staff, request: Request): Answer {
  const out: Answer = {};
  if (request.leaving) {
    // Without the plans that follow from it: those the server has tell of the marches held back, so one that does not arrive
    // is still known when the player returns. The plans without them would take it for lost.
    const commands = staff.sendDeferred();
    if (commands.length) out.commands = commands;
    return out;
  }
  let changed = false;
  for (const number of request.heard ?? []) staff.hear(number);
  for (const order of request.dropped ?? []) staff.order(order);
  if (request.message) {
    changed = staff.receive(request.message); // also when corps change hands: in a paused match no view comes to show it
    if (request.begins) switchOn(staff);
    out.forgotten = staff.forgotten() || undefined;
    out.short = staff.short() || undefined;
  }
  if (request.order) {
    out.refusal = staff.order(request.order);
    changed = !out.refusal;
  }
  if (request.orders) {
    out.refusals = request.orders.map((order) => staff.order(order));
    changed = out.refusals.includes(0);
  }
  const commands = staff.commands();
  if (commands.length) out.commands = commands;
  if (changed || out.commands) {
    out.plan = staff.plan();
    out.keep = staff.keep();
  }
  if (request.message) out.read = staff.readHandedOver() || undefined;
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
        if (this.loading !== loading) return;
        staff.expectAnswers(); // the line tells of them (Request.heard)
        staff.deferFarTurns();
        this.staff = staff;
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
