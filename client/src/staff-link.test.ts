// The page's end of the thread of the staff: what it asks before the thread is heard from is asked
// again of the line in the page if the thread never starts, and what it hands over is not used again.

import { describe, expect, it, vi } from "vitest";
import { handed, type LinePort, type Told } from "./line";
import { type Asked, StaffThread } from "./staff-link";

/** Just enough of a Worker. */
class FakeWorker {
  posted: { asked: Asked; transfer?: Transferable[] }[] = [];
  terminated = false;
  onmessage: ((e: { data: Told }) => void) | null = null;
  onerror: ((e: { message: string }) => void) | null = null;
  postMessage(asked: Asked, transfer?: Transferable[]) {
    this.posted.push({ asked, transfer });
  }
  terminate() {
    this.terminated = true;
  }
}

/** A line in the page that writes down what it is asked. */
function recorder() {
  const calls: string[] = [];
  const line: LinePort = {
    start: (b) => calls.push(`start ${b.url}`),
    order: (seq) => calls.push(`order ${seq}`),
    send: (_, seq) => calls.push(`send ${seq}`),
    reconnect: () => calls.push("reconnect"),
    leave: () => calls.push("leave"),
    stop: () => calls.push("stop"),
  };
  return { calls, line };
}

const begin = { url: "ws://x/ws", join: { matchId: "m", faction: "f", playerName: "p" }, token: "", decided: null };
const bytes = () => new Uint8Array([1, 2, 3]) as Uint8Array<ArrayBuffer>;

describe("the page's end of the thread", () => {
  it("hands over what it sends once the thread is heard from, and not before", () => {
    const worker = new FakeWorker();
    const told: Told[] = [];
    const thread = new StaffThread((t) => told.push(t), () => Promise.reject(new Error("unused")), () => worker as unknown as Worker);
    thread.start(begin);
    thread.send(bytes(), 1, { generation: 1, match: "m1" });
    expect(worker.posted.map((p) => p.transfer ?? [])).toEqual([[], []]);
    worker.onmessage!({ data: { kind: "state", state: "connecting", wired: false, generation: 1 } });
    const order = bytes();
    thread.order(2, order, false, { generation: 1, match: "m1" });
    expect(worker.posted[2].transfer).toEqual([order.buffer]);
    expect(told).toHaveLength(1);
    // An error after it was heard from is the thread's, not a start that failed.
    worker.onerror!({ message: "boom" });
    expect(worker.terminated).toBe(false);
  });

  it("asks the line in the page all over again, in turn, if the thread never starts", async () => {
    const worker = new FakeWorker();
    const { calls, line } = recorder();
    vi.spyOn(console, "error").mockImplementation(() => {});
    const told: Told[] = [];
    const thread = new StaffThread((t) => told.push(t), async () => line, () => worker as unknown as Worker);
    thread.start(begin);
    thread.order(1, bytes(), false, { generation: 1, match: "m1" });
    worker.onerror!({ message: "no such file" });
    thread.send(bytes(), 2, { generation: 1, match: "m1" }); // while the line in the page loads
    await vi.waitFor(() => expect(calls).toEqual(["start ws://x/ws", "order 1", "send 2"]));
    expect(worker.terminated).toBe(true);
    expect(told, "the page hears that the staff runs in its thread").toEqual([{ kind: "staff", what: "inpage" }]);
    thread.reconnect(1);
    expect(calls.at(-1)).toBe("reconnect");
  });

  it("goes to the page at once where there are no workers, and says so if even that fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { calls, line } = recorder();
    const told: Told[] = [];
    const thread = new StaffThread((t) => told.push(t), async () => line, () => { throw new TypeError("no module workers"); });
    thread.start(begin);
    await vi.waitFor(() => expect(calls).toEqual(["start ws://x/ws"]));
    expect(told.splice(0)).toEqual([{ kind: "staff", what: "inpage" }]);
    new StaffThread((t) => told.push(t), () => Promise.reject(new Error("offline")), () => { throw new Error("no workers"); });
    await vi.waitFor(() => expect(told).toEqual([{ kind: "staff", what: "unstarted" }]));
  });
});

describe("what the thread hands over", () => {
  it("is a message and its plan", () => {
    const [message, plan] = [bytes(), bytes()];
    const shown: Told = { kind: "message", generation: 1, view: true, message, plan, at: 0, posted: 0, marches: 0, refused: {} };
    expect(handed(shown)).toEqual([message.buffer, plan.buffer]);
    expect(handed({ kind: "ordered", seq: 1, posts: false, plan })).toEqual([plan.buffer]);
    expect(handed({ kind: "decided", decided: { key: "k", serial: 1 } })).toEqual([]);
  });
});
