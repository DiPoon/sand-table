// The thread of the staff (docs/operations.md section 8): the connection to the server and the
// staff that answers it (line.ts). The page starts it and is told what to show; what the staff gives
// goes to the server from here, however long the page takes to draw.

import { handed, Line, type Told } from "./line";
import { staffLoader } from "./staff";
import { StaffDesk } from "./staff-desk";
import { type Asked, pass } from "./staff-link";

const scope = self as unknown as {
  onmessage: (e: MessageEvent<Asked>) => void;
  postMessage(told: Told, transfer: Transferable[]): void;
  close(): void;
};

const line = new Line(
  new StaffDesk(staffLoader()),
  (told) => {
    scope.postMessage(told, handed(told));
    if (told.kind === "stopped") scope.close(); // not before: the thread hears no more of its socket then
  },
);

scope.onmessage = ({ data }) => pass(line, data);
