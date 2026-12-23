// A match that is over, watched again: which moment is to be seen, and asking the server for it
// (POST /api/replay, docs/protocol.md section 9). It does not know about the DOM.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { type ReplayFrame, ReplayFrameSchema, ReplayRequestSchema, type Snapshot } from "./gen/sandtable/v1/sandtable_pb";

/** Ticks a second, slowest first. */
export const PACES = [6, 24, 120, 480] as const;
/** At first the slowest pace that is through the match in this many seconds. */
const LENGTH_S = 120;
/** The server is asked this often at the most: a whole map is 130 KB. */
const EVERY_MS = 100;
/** How often to look how far the server has come with its check. */
const CHECK_MS = 200;
/** After this it is asked again when it gave no answer. */
const RETRY_MS = 1000;
/** An answer of which nothing comes for this long will not come: the connection hangs. A slow one goes on for as long as it takes. */
export const STALL_MS = 5000;
/** While it plays at a pace of less than a tick each time. */
const SOON_MS = 30;
/** A page that was busy for longer does not make up for it in one jump: it plays slower. */
const LONGEST_MS = 250;

/** Who watches which match. */
export interface Viewer {
  matchId: string;
  matchKey: string;
  sessionToken: string;
}

/** The frame at a tick, or null if a newer request took the place of this one. Throws without an answer. */
export async function fetchFrame(viewer: Viewer, tick: number, signal?: AbortSignal): Promise<ReplayFrame | null> {
  const body = toBinary(ReplayRequestSchema, create(ReplayRequestSchema, { ...viewer, tick: BigInt(tick) })) as Uint8Array<ArrayBuffer>;
  const stalled = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const heard = () => {
    clearTimeout(timer);
    timer = setTimeout(() => stalled.abort(new Error(`POST /api/replay: nothing for ${STALL_MS} ms`)), STALL_MS);
  };
  heard();
  try {
    const either = signal ? AbortSignal.any([signal, stalled.signal]) : stalled.signal;
    const r = await fetch("/api/replay", { method: "POST", body, signal: either, cache: "no-store" });
    if (r.status === 409) return null;
    if (!r.ok || !r.body) throw new Error(`POST /api/replay: ${r.status}`);
    const watched = r.body.pipeThrough(new TransformStream<Uint8Array<ArrayBuffer>, Uint8Array<ArrayBuffer>>({
      transform(chunk, to) {
        heard();
        to.enqueue(chunk);
      },
    }), { signal: either });
    return fromBinary(ReplayFrameSchema, new Uint8Array(await new Response(watched).arrayBuffer()));
  } finally {
    clearTimeout(timer);
  }
}

export interface ReplayEvents {
  ask(tick: number): Promise<ReplayFrame | null>;
  /** Draws the map of that moment. The next one is asked for when it is done: a slow page plays slower, and nothing piles up. */
  show(view: Snapshot): Promise<void>;
  /** Anything else about it changed. */
  changed(): void;
}

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export class Replay {
  /** The server checks the match against its record first; or it does not match, and there is nothing to see. */
  state: "checking" | "ready" | "broken" = "checking";
  /** How far the check has come, in ticks. */
  checked = 0;
  /** The last tick of the match, 0 until the server has said it. */
  end = 0;
  /** The moment that is to be seen. */
  target = 0;
  /** The moment that is on the screen, -1 for none. */
  shown = -1;
  /** The server gave no answer to the last request. */
  unheard = false;
  playing = false;
  /** Index in PACES. */
  pace = 0;
  /** The bar is in the player's hand: it does not play on under it. */
  private held = false;
  /** Where it is while it plays, between two ticks. */
  private at = 0;
  /** The pace is chosen: by the player, or for them once the length of the match is known. */
  private paced = false;
  private last = 0;
  private stopped = false;
  private wake: (() => void) | null = null;

  constructor(private readonly events: ReplayEvents) {
    void this.run();
  }

  /** Goes to a moment. While one is on its way only the last wish counts. */
  seek(tick: number) {
    this.target = this.at = Math.max(0, Math.min(this.end, Math.round(tick)));
    this.last = performance.now();
    this.woken();
  }

  hold(held: boolean) {
    this.held = held;
    this.last = performance.now();
    this.woken();
  }

  /** From the end it starts over. */
  play(playing: boolean) {
    if (this.state !== "ready" || playing === this.playing) return;
    this.playing = playing;
    if (playing && this.target >= this.end) this.target = 0;
    this.at = this.target;
    this.last = performance.now();
    this.woken();
  }

  setPace(pace: number) {
    this.paced = true;
    this.pace = Math.max(0, Math.min(PACES.length - 1, pace));
    this.woken();
  }

  stop() {
    this.stopped = true;
    this.woken();
  }

  private woken() {
    this.wake?.();
    this.wake = null;
    if (!this.stopped) this.events.changed();
  }

  /** One request at a time, for as long as it is watched. */
  private async run() {
    while (!this.stopped && this.state !== "broken") {
      this.advance();
      if (this.state === "ready" && !this.unheard && this.target === this.shown) {
        if (this.playing && !this.held) await sleep(SOON_MS);
        else await new Promise<void>((done) => (this.wake = done));
        continue;
      }
      const asked = performance.now();
      const frame = await this.events.ask(this.target).catch(() => undefined);
      if (this.stopped) return;
      this.unheard = frame === undefined;
      if (frame) this.end = Number(frame.end);
      if (!frame) {
        this.events.changed();
        await sleep(frame === null ? EVERY_MS : RETRY_MS);
      } else if (frame.view) {
        this.state = "ready";
        if (!this.paced) {
          this.paced = true;
          const enough = PACES.findIndex((pace) => this.end / pace <= LENGTH_S);
          this.pace = enough < 0 ? PACES.length - 1 : enough;
        }
        this.shown = Number(frame.view.tick);
        this.events.changed();
        await this.events.show(frame.view);
        await sleep(EVERY_MS - (performance.now() - asked));
      } else {
        this.checked = Number(frame.checked);
        // A server that was started anew checks again.
        this.state = frame.broken ? "broken" : "checking";
        this.shown = -1;
        this.events.changed();
        await sleep(CHECK_MS);
      }
    }
  }

  private advance() {
    if (!this.playing || this.held || this.state !== "ready") return;
    const now = performance.now();
    if (this.unheard) {
      this.last = now; // the picture stands still, and so does the time
      return;
    }
    this.at = Math.min(this.end, this.at + (PACES[this.pace] * Math.min(LONGEST_MS, now - this.last)) / 1000);
    this.last = now;
    this.target = Math.floor(this.at);
    if (this.target < this.end) return;
    this.playing = false;
    this.events.changed();
  }
}
