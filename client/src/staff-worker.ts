// The thread of the staff (docs/operations.md section 8). It answers every request, in turn.

import { Staff } from "./staff";
import { type Answer, answer, type Request } from "./staff-desk";
import url from "./staff.wasm?url";

const scope = self as unknown as {
  onmessage: (e: MessageEvent<Request>) => void;
  postMessage(answer: Answer, transfer: Transferable[]): void;
};

let broken = "";
let unstarted = false;
const staff = fetch(url)
  .then((r) => {
    if (!r.ok) throw new Error(`${url}: ${r.status}`);
    return r.arrayBuffer();
  })
  .then((bytes) => Staff.load(bytes))
  .catch((e) => {
    broken = String(e);
    unstarted = true;
    return null;
  });

scope.onmessage = async ({ data }) => {
  const ready = await staff;
  let out: Answer = {};
  if (ready && !broken) {
    try {
      out = answer(ready, data);
    } catch (e) {
      // It may have stopped in the middle of something, or missed a view. Nothing it says after this can be trusted.
      broken = String(e);
    }
  }
  if (broken) out = { error: broken, unstarted };
  const parts = [out.plan, out.commands, out.memory].filter((b) => b !== undefined);
  scope.postMessage(out, parts.map((b) => b.buffer as ArrayBuffer));
};
