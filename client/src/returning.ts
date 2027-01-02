// What this browser remembers of who played here and where, for one who closed the tab and comes back: the token of a seat is
// kept for the tab only (net.ts).

type Storage = Pick<globalThis.Storage, "getItem" | "setItem">;

const UNNAMED = "sandtable.unnamed";
const LAST = "sandtable.seat";
const WITH = "sandtable.partners";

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
  /** Which match is played in the room: another one with every new match, and the same when the server was started again. */
  match_key: string;
  phase: string;
  host?: string;
  factions: { key: string; taken: boolean; away?: string; missing?: string[] }[];
}

/** Whose seats a nation is that nobody is in, as far as the server knows. */
export const lostIn = ({ away, missing }: Pick<Room["factions"][number], "away" | "missing">): string[] => (away ? [away, ...(missing ?? [])] : []);

/** Remembers the match this browser is in, and the nation. */
export function sat(storage: Storage, matchKey: string, faction: string) {
  storage.setItem(LAST, JSON.stringify([matchKey, faction]));
}

/** Remembers who led it with them in that match. */
export function satWith(storage: Storage, matchKey: string, names: string[]) {
  storage.setItem(WITH, JSON.stringify([matchKey, ...names]));
}

/** Who led a nation with this browser in the match that is there now, as far as it knows. */
export function playedWith(storage: Storage, { match_key }: Pick<Room, "match_key">): string[] {
  const [key, ...names] = JSON.parse(storage.getItem(WITH) ?? "[]") as string[];
  return key === match_key ? names : [];
}

/** The nation that was played here in the match that is there now, or "". */
export function playedHere(storage: Storage, { match_key, factions }: Pick<Room, "match_key" | "factions">): string {
  const last = storage.getItem(LAST);
  return factions.find((f) => last === JSON.stringify([match_key, f.key]))?.key ?? "";
}

/**
 * The free nation that is this browser's own, or "". The server knows whose seat was left. One that was started again knows
 * nobody: then it is the last one taken here, while nobody else is there.
 */
export function ownSeat(storage: Storage, room: Room, mine: string[]): string {
  const { phase, host, factions } = room;
  if (phase === "LOBBY") return "";
  const left = factions.find((f) => !f.taken && lostIn(f).some((name) => mine.includes(name)));
  if (left) return left.key;
  if (host || factions.some((f) => f.away)) return "";
  const last = playedHere(storage, room);
  return factions.some((f) => f.key === last && !f.taken) ? last : "";
}
