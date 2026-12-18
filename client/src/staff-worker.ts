// The thread of the staff (docs/operations.md section 8): the connection to the server and the
// staff that answers it (line.ts). The page starts it and is told what to show; what the staff gives
// goes to the server from here, however long the page takes to draw.

import { Line, type Told } from "./line";
import { staffLoader } from "./staff";
import { StaffDesk } from "./staff-desk";
import { type Asked, pass } from "./staff-link";

const scope = self as unknown as {
  onmessage: (e: MessageEvent<Asked>) => void;
  postMessage(told: Told, transfer: Transferable[]): void;
  close(): void;
};

/** What can be handed over rather than copied. What is saved stays with the line as well. */
function handed(told: Told): Transferable[] {
  if (told.kind === "message") return [told.message, told.plan].flatMap((b) => (b ? [b.buffer as ArrayBuffer] : []));
  if (told.kind === "ordered" && told.plan) return [told.plan.buffer as ArrayBuffer];
  return [];
}

const line = new Line(
  new StaffDesk(staffLoader()),
  (told) => scope.postMessage(told, handed(told)),
);

scope.onmessage = ({ data }) => {
  pass(line, data);
  if ("stop" in data) scope.close();
};
