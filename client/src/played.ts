// Which matches this browser played, and for which faction: who opens a room whose match is over
// sees the result only of a match of their own.

/** What of localStorage is used here. */
export interface LocalStorageLike {
  readonly length: number;
  key(i: number): string | null;
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

/**
 * Each has a place of its own. Tabs of one browser play in the same room, and hear of what another
 * has written a moment late: in a list they would write over each other's.
 */
const PREFIX = "sandtable.played.";
/** The oldest are forgotten. */
const KEPT = 20;

export class Played {
  /** What this page has marked, should there be no room to write it. */
  private readonly own = new Set<string>();

  constructor(private readonly storage: LocalStorageLike, private readonly now: () => number = Date.now) {}

  has(matchKey: string, faction: number): boolean {
    const key = `${PREFIX}${matchKey}.${faction}`;
    return this.own.has(key) || this.storage.getItem(key) !== null;
  }

  mark(matchKey: string, faction: number) {
    const key = `${PREFIX}${matchKey}.${faction}`;
    if (!matchKey || this.own.has(key)) return;
    this.own.add(key);
    try {
      this.storage.setItem(key, String(this.now()));
    } catch {
      // Full: this page still knows.
    }
    const known: string[] = [];
    for (let i = 0; i < this.storage.length; i++) {
      const at = this.storage.key(i);
      if (at?.startsWith(PREFIX)) known.push(at);
    }
    const age = (at: string) => Number(this.storage.getItem(at)) || 0;
    known.sort((a, b) => age(b) - age(a));
    for (const at of known.slice(KEPT)) this.storage.removeItem(at);
  }
}

/** Removes the plans that this browser kept itself, before the server did. */
export function dropOldPlans(storage: LocalStorageLike) {
  const keys = Array.from({ length: storage.length }, (_, i) => storage.key(i));
  for (const key of keys) if (key?.startsWith("sandtable.plan.")) storage.removeItem(key);
}
