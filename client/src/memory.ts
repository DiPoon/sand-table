// The plan of the player and what the staff remembers, kept in the browser for each match and
// faction: a reload goes on with it, and so does coming back later (docs/operations.md section 8).
// The staff runs in a thread of its own, which cannot reach the localStorage: it says what to keep,
// and the page writes it.

export interface PlanStorage {
  readonly length: number;
  key(i: number): string | null;
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const PREFIX = "sandtable.plan.";
/** Plans kept. The oldest goes first. */
const KEPT = 8;
/**
 * A plan is written at most this often while the match flows, and once more when the page goes. A
 * hidden page gets its timers late, as late as once a minute: then the next plan to keep writes it.
 */
const WRITE_MS = 1000;

const CHUNK = 0x8000; // String.fromCharCode takes its bytes as arguments

function encode(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += CHUNK) text += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  return btoa(text);
}

/** The value is the time of writing, a colon, and the bytes in base64. */
function written(value: string | null): number {
  return Number(value?.split(":", 1)[0]) || 0;
}

export class PlanMemory {
  private key = "";
  private latest: Uint8Array | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  /** When the timer should have written. */
  private due = 0;

  constructor(private readonly storage: PlanStorage) {}

  /** The key of a match and faction. What is saved under it is of that match only. */
  static key(matchKey: string, faction: number): string {
    return `${PREFIX}${matchKey}.${faction}`;
  }

  /**
   * All that is kept, by key: what the staff may go on from. What is no base64 comes empty, which the
   * staff refuses like any other damage, so that the player hears of it.
   */
  kept(): [string, Uint8Array][] {
    const out: [string, Uint8Array][] = [];
    for (let i = 0; i < this.storage.length; i++) {
      const key = this.storage.key(i);
      const value = key?.startsWith(PREFIX) ? this.storage.getItem(key) : null;
      if (!key || value === null) continue;
      let text = "";
      try {
        text = atob(value.slice(value.indexOf(":") + 1));
      } catch {
        // not base64
      }
      out.push([key, Uint8Array.from(text, (c) => c.charCodeAt(0))]);
    }
    return out;
  }

  /** Keeps what the staff gave for the match of `key`. Turning to another match writes what is due of the last one first. */
  save(key: string, bytes: Uint8Array) {
    if (key !== this.key) {
      this.flush();
      this.key = key;
    }
    this.latest = bytes;
    if (this.timer && Date.now() >= this.due) return this.flush(); // the timer was held back
    if (this.timer) return;
    this.due = Date.now() + WRITE_MS;
    this.timer = setTimeout(() => this.flush(), WRITE_MS);
  }

  /** Drops what is kept of the match of `key`. */
  forget(key: string) {
    if (key === this.key) {
      if (this.timer) clearTimeout(this.timer);
      this.timer = null;
      this.latest = null;
    }
    this.storage.removeItem(key);
  }

  /** Writes what is not written yet. The last chance is when the page goes. */
  flush() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    if (!this.latest || !this.key) return;
    const value = `${Date.now()}:${encode(this.latest)}`;
    this.latest = null;
    if (this.storage.getItem(this.key) === null) this.prune(KEPT);
    try {
      this.storage.setItem(this.key, value);
    } catch {
      this.prune(1); // full: this match is worth more than those before it
      try {
        this.storage.setItem(this.key, value);
      } catch (e) {
        console.warn("the plan could not be saved", e);
      }
    }
  }


  /**
   * Writes what is due when the page goes, when it is hidden, and when the browser freezes it: a
   * hidden page may be thrown away, or frozen, with no other word. Returns what stops it.
   */
  writeOnLeaving(win: EventTarget, doc: EventTarget & { hidden: boolean }): () => void {
    const write = () => this.flush();
    const hidden = () => {
      if (doc.hidden) this.flush();
    };
    win.addEventListener("pagehide", write);
    doc.addEventListener("visibilitychange", hidden);
    doc.addEventListener("freeze", write);
    return () => {
      win.removeEventListener("pagehide", write);
      doc.removeEventListener("visibilitychange", hidden);
      doc.removeEventListener("freeze", write);
    };
  }

  /** Drops the oldest plans until `kept` are left, counting the one it is on. */
  private prune(kept: number) {
    const others: string[] = [];
    for (let i = 0; i < this.storage.length; i++) {
      const key = this.storage.key(i);
      if (key?.startsWith(PREFIX) && key !== this.key) others.push(key);
    }
    others.sort((a, b) => written(this.storage.getItem(b)) - written(this.storage.getItem(a)));
    for (const key of others.slice(kept - 1)) this.storage.removeItem(key);
  }
}
