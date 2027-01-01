// What this browser remembers of who played here and where, for one who closed the tab and comes back: the token of a seat is
// kept for the tab only (net.ts).

type Storage = Pick<globalThis.Storage, "getItem" | "setItem">;

const UNNAMED = "sandtable.unnamed";
const LAST = "sandtable.seat";

/** The name of this browser for one who starts without giving any: another one in each, so that two of them are not taken for one. */
export function unnamed(storage: Storage, called: (n: number) => string): string {
  const kept = storage.getItem(UNNAMED);
  if (kept) return kept;
  const name = called(1000 + Math.floor(Math.random() * 9000));
  storage.setItem(UNNAMED, name);
  return name;
}

/** The names this browser plays under. The one it was given is not for the matches of others: there a name is asked for. */
export const names = (storage: Storage, typed: string): string[] => [typed, storage.getItem(UNNAMED) ?? ""].filter(Boolean);

interface Room {
  id: string;
  scenario: string;
  phase: string;
  host?: string;
  factions: { key: string; taken: boolean; away?: string }[];
}

/** Remembers the nation that was taken. */
export function sat(storage: Storage, { id, scenario }: Room, faction: string) {
  storage.setItem(LAST, JSON.stringify([id, scenario, faction]));
}

/**
 * The free nation that is this browser's own, or "". The server knows whose seat was left. One that was started again knows
 * nobody: then it is the last one taken here, while nobody else is there.
 */
export function ownSeat(storage: Storage, { id, scenario, phase, host, factions }: Room, mine: string[]): string {
  if (phase === "LOBBY") return "";
  const left = factions.find((f) => !f.taken && f.away && mine.includes(f.away));
  if (left) return left.key;
  if (host || factions.some((f) => f.away)) return "";
  const last = factions.find((f) => !f.taken && storage.getItem(LAST) === JSON.stringify([id, scenario, f.key]));
  return last?.key ?? "";
}
