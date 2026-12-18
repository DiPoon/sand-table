// The plan of the player and what the staff remembers, kept in the browser for each match and
// faction: a reload goes on with it, and so does coming back later (docs/operations.md section 8).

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
/** A plan is written at most this often while the match flows, and once more when the page goes. */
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

  constructor(private readonly storage: PlanStorage) {}

  /** The key of a match and faction. What is saved under it is of that match only. */
  static key(matchKey: string, faction: number): string {
    return `${PREFIX}${matchKey}.${faction}`;
  }

  /** Turns to a match and faction. Returns what is kept of it, or undefined if that is the one it is on already. */
  open(key: string): Uint8Array | undefined {
    if (key === this.key) return undefined;
    this.flush();
    this.key = key;
    const value = this.storage.getItem(key);
    if (!value) return undefined;
    try {
      return Uint8Array.from(atob(value.slice(value.indexOf(":") + 1)), (c) => c.charCodeAt(0));
    } catch {
      return undefined;
    }
  }

  /** The staff lost its own memory: the next open() gives what is kept even of the same match. */
  reopen() {
    this.flush();
    this.key = "";
  }

  /** Saves what the staff gave for the match of `key`. What comes late for another match is dropped. */
  save(key: string, bytes: Uint8Array) {
    if (key !== this.key) return;
    this.latest = bytes;
    this.timer ??= setTimeout(() => this.flush(), WRITE_MS);
  }

  /** Drops what is kept of the match it is on. */
  forget() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.latest = null;
    if (this.key) this.storage.removeItem(this.key);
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
