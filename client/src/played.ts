// Which matches this browser played, and for which faction: who opens a room whose match is over
// sees the result only of a match of their own.

export interface PlayedStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const KEY = "sandtable.played";
/** The oldest are forgotten. */
const KEPT = 20;

export class Played {
  private readonly known: string[];

  constructor(private readonly storage: PlayedStorage) {
    this.known = (storage.getItem(KEY) ?? "").split(" ").filter(Boolean);
  }

  has(matchKey: string, faction: number): boolean {
    return this.known.includes(`${matchKey}.${faction}`);
  }

  mark(matchKey: string, faction: number) {
    if (!matchKey || this.has(matchKey, faction)) return;
    this.known.push(`${matchKey}.${faction}`);
    this.known.splice(0, this.known.length - KEPT);
    try {
      this.storage.setItem(KEY, this.known.join(" "));
    } catch {
      // Full: this page still knows.
    }
  }
}
