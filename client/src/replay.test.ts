import { create, toBinary } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type ReplayFrame, ReplayFrameSchema } from "./gen/sandtable/v1/sandtable_pb";
import { fetchFrame, PACES, Replay, STALL_MS } from "./replay";

const END = 1200;
type Answer = ReplayFrame | null | Error;
const view = (tick: number, end = END) => create(ReplayFrameSchema, { end: BigInt(end), checked: BigInt(end), view: { tick: BigInt(tick) } });
const checking = (checked: number) => create(ReplayFrameSchema, { end: BigInt(END), checked: BigInt(checked) });

/** A server that answers when it is told to, and what it was asked. */
function watched() {
  const asked: number[] = [];
  const waiting: ((a: Answer) => void)[] = [];
  const shown: number[] = [];
  let drawn = () => Promise.resolve();
  const replay = new Replay({
    ask: (tick) => {
      asked.push(tick);
      return new Promise((done, fail) => waiting.push((a) => (a instanceof Error ? fail(a) : done(a))));
    },
    show: (v) => {
      shown.push(Number(v.tick));
      return drawn();
    },
    changed: () => {},
  });
  const answer = async (a: Answer = view(asked.at(-1)!)) => {
    waiting.shift()!(a);
    await vi.advanceTimersByTimeAsync(0);
  };
  /** Answers at once all that is asked in the time. */
  const run = async (ms: number) => {
    for (let t = 0; t < ms; t += 10) {
      while (waiting.length) await answer();
      await vi.advanceTimersByTimeAsync(10);
    }
  };
  return { replay, asked, waiting, shown, answer, run, slowly: (f: () => Promise<void>) => (drawn = f) };
}

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("a match watched again", () => {
  it("waits for the check, and starts at the beginning, standing still", async () => {
    const { replay, asked, shown, answer } = watched();
    await answer(checking(300));
    expect(replay).toMatchObject({ state: "checking", checked: 300, end: END });
    await vi.advanceTimersByTimeAsync(1000);
    expect(asked).toEqual([0, 0]);
    // All checked, but the picture is not there yet.
    await answer(checking(END));
    expect(replay.state).toBe("checking");
    await vi.advanceTimersByTimeAsync(200);
    await answer();
    expect(replay).toMatchObject({ state: "ready", shown: 0, playing: false });
    await vi.advanceTimersByTimeAsync(5000);
    expect([asked, shown]).toEqual([[0, 0, 0], [0]]);
  });

  it("shows nothing of a match that is not the one of the record", async () => {
    const { replay, asked, shown, answer } = watched();
    await answer(create(ReplayFrameSchema, { end: BigInt(END), checked: 24n, broken: true }));
    expect(replay.state).toBe("broken");
    replay.play(true);
    await vi.advanceTimersByTimeAsync(5000);
    expect([asked.length, shown, replay.playing]).toEqual([1, [], false]);
  });

  it("asks for one moment at a time, and then for where the bar is by now", async () => {
    const { replay, asked, waiting, shown, answer } = watched();
    await answer();
    await vi.advanceTimersByTimeAsync(100);
    for (const tick of [100, 200, 300]) replay.seek(tick);
    await vi.advanceTimersByTimeAsync(0);
    for (const tick of [400, 500]) replay.seek(tick);
    await vi.advanceTimersByTimeAsync(1000);
    expect([asked, waiting.length]).toEqual([[0, 300], 1]);
    await answer();
    await vi.advanceTimersByTimeAsync(100);
    await answer();
    expect([asked, shown]).toEqual([[0, 300, 500], [0, 300, 500]]);
    replay.seek(END + 50);
    await vi.advanceTimersByTimeAsync(100);
    expect(asked.at(-1)).toBe(END);
  });

  it("asks ten times a second at the most, and not before the last picture is drawn", async () => {
    const { replay, asked, run, slowly } = watched();
    await run(200);
    asked.length = 0;
    for (let i = 1; i <= 100; i++) {
      replay.seek(i);
      await run(10);
    }
    expect(asked.length).toBeGreaterThan(5);
    expect(asked.length).toBeLessThanOrEqual(11);
    await run(200);
    asked.length = 0;
    slowly(() => new Promise((done) => setTimeout(done, 500)));
    for (let i = 1; i <= 100; i++) {
      replay.seek(100 + i);
      await run(10);
    }
    expect(asked.length).toBeLessThanOrEqual(3);
  });

  it("plays at its pace to the end, and from there from the beginning", async () => {
    const { replay, run } = watched();
    await run(200);
    // The slowest that is through in two minutes.
    expect(PACES[replay.pace]).toBe(24);
    replay.play(true);
    await run(10_000);
    expect(replay.shown).toBeGreaterThan(220);
    expect(replay.shown).toBeLessThanOrEqual(240);
    replay.setPace(3);
    await run(4000);
    expect(replay).toMatchObject({ playing: false, shown: END, target: END });
    replay.play(true);
    expect(replay.target).toBe(0);
    replay.play(false);
    await run(500);
    expect(replay.shown).toBe(0);
  });

  it("does not play on under a hand on the bar", async () => {
    const { replay, run } = watched();
    await run(200);
    replay.play(true);
    replay.hold(true);
    replay.seek(600);
    await run(3000);
    expect(replay.shown).toBe(600);
    replay.hold(false);
    await run(1000);
    expect(replay.shown).toBeGreaterThan(610);
    expect(replay.shown).toBeLessThanOrEqual(624);
  });

  it("asks again without an answer, and when the server checks anew", async () => {
    const { replay, asked, answer } = watched();
    await answer();
    replay.setPace(3);
    replay.seek(50);
    await vi.advanceTimersByTimeAsync(100);
    await answer(new Error("the server is away"));
    expect(replay.unheard).toBe(true);
    await vi.advanceTimersByTimeAsync(1000);
    await answer(checking(10));
    expect(replay).toMatchObject({ unheard: false, state: "checking", target: 50 });
    await vi.advanceTimersByTimeAsync(200);
    await answer(null); // a newer request took its place
    expect(replay.unheard).toBe(false);
    await vi.advanceTimersByTimeAsync(100);
    await answer();
    expect(replay).toMatchObject({ state: "ready", shown: 50, pace: 3 });
    expect(asked).toEqual([0, 50, 50, 50, 50]);
  });

  it("stands still while there is no answer, and goes on from there", async () => {
    const { replay, waiting, run, answer } = watched();
    await run(200);
    replay.setPace(3);
    replay.play(true);
    await run(500);
    const at = replay.target;
    for (let i = 0; i < 10; i++) {
      while (!waiting.length) await vi.advanceTimersByTimeAsync(10);
      await answer(new Error("the server is away"));
      await vi.advanceTimersByTimeAsync(1000);
    }
    expect(replay.playing).toBe(true);
    expect(replay.target - at).toBeLessThan(150);
    while (waiting.length) await answer();
    await run(500);
    expect(replay.shown).toBeGreaterThan(at);
    // Nor does it wait for ever when the bar went back to what is shown.
    replay.play(false);
    await run(200);
    const { shown } = replay;
    replay.seek(shown - 50);
    await vi.advanceTimersByTimeAsync(100);
    await answer(new Error("the server is away"));
    replay.seek(shown);
    await vi.advanceTimersByTimeAsync(1000);
    await run(200);
    expect(replay).toMatchObject({ unheard: false, shown });
  });

  it("asks nothing more once it is left", async () => {
    const { replay, asked, shown, answer } = watched();
    replay.stop();
    await answer();
    replay.seek(5);
    await vi.advanceTimersByTimeAsync(5000);
    expect([asked, shown]).toEqual([[0], []]);
  });

  it("keeps the pace that the player chose during the check", async () => {
    const { replay, run, answer } = watched();
    await answer(checking(300));
    replay.setPace(2);
    await run(500);
    expect(replay).toMatchObject({ state: "ready", pace: 2 });
  });

  it("gives up an answer of which nothing more comes, and not one that is slow", async () => {
    const viewer = { matchId: "default", matchKey: "k", sessionToken: "t" };
    const bytes = toBinary(ReplayFrameSchema, view(7));
    const outcome = async (respond: (signal: AbortSignal) => Promise<Response>) => {
      vi.stubGlobal("fetch", vi.fn((_: string, { signal }: { signal: AbortSignal }) => respond(signal)));
      let result: string | undefined;
      fetchFrame(viewer, 7).then((f) => (result = `tick ${f!.view!.tick}`), () => (result = "given up"));
      return async (ms: number) => {
        await vi.advanceTimersByTimeAsync(ms);
        return result;
      };
    };
    const hangs = await outcome((signal) => new Promise((_, fail) => signal.addEventListener("abort", () => fail(signal.reason))));
    expect(await hangs(STALL_MS - 100)).toBeUndefined();
    expect(await hangs(200)).toBe("given up");
    /** A byte every so often, and all the rest never when it `stops`. */
    const trickles = (every: number, stops: number) => outcome(async () => new Response(new ReadableStream({
      async pull(to) {
        const at = (this as { at?: number }).at ?? 0;
        if (at === stops) return new Promise(() => {});
        if (at === bytes.length) return to.close();
        await new Promise((done) => setTimeout(done, every));
        to.enqueue(bytes.slice(at, at + 1));
        (this as { at?: number }).at = at + 1;
      },
    })));
    const slow = await trickles(STALL_MS - 1000, Infinity);
    expect(await slow(STALL_MS * bytes.length)).toBe("tick 7");
    const stuck = await trickles(10, 3);
    expect(await stuck(STALL_MS + 100)).toBe("given up");
  });

  it("tells a request that was overtaken from one that failed", async () => {
    const viewer = { matchId: "default", matchKey: "k", sessionToken: "t" };
    const answers = (status: number) => vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status })));
    answers(409);
    expect(await fetchFrame(viewer, 3)).toBeNull();
    answers(403);
    await expect(fetchFrame(viewer, 3)).rejects.toThrow("403");
  });
});
