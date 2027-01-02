// What becomes of the other people in a match, and what they do to it: who was lost, left or came, who let it go on, who made
// it faster. Read off two states of
// the room, one after the other: states in between may never come (docs/protocol.md §7), and what was undone at once is no news.

import { Absence, MatchPhase, PauseCause } from "./gen/sandtable/v1/sandtable_pb";
import type { Person, Player, Status } from "./store";
import { S } from "./strings";

export type PeopleNews =
  | { kind: "resumed"; who: Person }
  | { kind: "speed"; who: Person; speed: number }
  /** The connection was lost, or is silent. */
  | { kind: "lost"; who: Person; silent: boolean }
  /** "read": through with the guide. */
  | { kind: "back" | "left" | "joined" | "read"; who: Person }
  /** May be this player: nobody gets to be the host by what they do. */
  | { kind: "host"; who: Person };

/** Why the match stands still, as far as this player has to be told. */
export type Standstill =
  | { kind: "paused"; who: Person }
  /** The server stopped it, with nobody there. */
  | { kind: "unattended" }
  /** The server stopped it, as this one was lost. `now` says how it is with them by now: "replaced" if they are
   * not among the players any more, as somebody else has their place or they have taken another. */
  | { kind: "lost"; who: Person; now: "gone" | "replaced" | "silent" | "back" }
  /** The same, and they are back, but these are away. */
  | { kind: "others lost"; who: Person; missing: Person[] }
  /** The same, of this player. */
  | { kind: "was lost" }
  /** It began so for those who read the guide. `who`: the others who still do. */
  | { kind: "reading"; who: Person[] }
  /** Nobody does any more. */
  | { kind: "read" };

/** The nation of a player and their place among those who lead it. */
export type Place = Pick<Person, "factionId" | "seat">;

const at = (a: Place, b: Place): boolean => a.factionId === b.factionId && a.seat === b.seat;
const same = (a: Person, b: Person): boolean => at(a, b) && a.name === b.name;
const personOf = ({ factionId, seat, name }: Person): Person => ({ factionId, seat, name });
/** Somebody else may have had the place before: one person is a place and a name. */
const playerOf = ({ players }: Status, who: Person): Player | undefined => players.find((p) => same(p, who));
const isMe = (who: Person, status: Status, me: Place): boolean => at(who, me) && !!playerOf(status, who);
const isThere = (p: Player): boolean => p.absence === Absence.UNSPECIFIED;

/** The news between two states of one match that runs. Nothing that `me` did, and nothing that `standstill` says all the while. */
export function peopleNews(before: Status, now: Status, me: Place): PeopleNews[] {
  if (before.phase !== MatchPhase.RUNNING || now.phase !== MatchPhase.RUNNING) return [];
  const news: PeopleNews[] = [];
  if (before.paused && !now.paused && now.turnedBy && !isMe(now.turnedBy, now, me)) news.push({ kind: "resumed", who: now.turnedBy });
  if (before.speed !== now.speed && now.speedBy && !isMe(now.speedBy, now, me)) news.push({ kind: "speed", who: now.speedBy, speed: now.speed });
  const said = standstill(now, me);
  const others = ({ players }: Status) => players.filter((p) => !at(p, me) && !(said?.kind === "lost" && same(said.who, p)));
  for (const p of others(now)) {
    const was = playerOf(before, p);
    const who = personOf(p);
    if (!was) news.push({ kind: "joined", who });
    else if (isThere(was) && !isThere(p)) news.push({ kind: "lost", who, silent: p.absence === Absence.SILENT });
    else if (!isThere(was) && isThere(p)) news.push({ kind: "back", who });
    // The guide of one who is beaten ends as well, but they are not through with it.
    else if (was.reading && !p.reading && !now.defeats.some((d) => d.factionId === p.factionId)) news.push({ kind: "read", who });
  }
  // One who was away already, and whose nation somebody else takes, does not leave now.
  for (const p of others(before)) if (isThere(p) && !playerOf(now, p)) news.push({ kind: "left", who: personOf(p) });
  return [...news, ...hostNews(before, now)];
}

/** Who is the host now, if it was another: also for one who joins again, as the role may have passed while they were away. */
export function hostNews(before: Status, now: Status): PeopleNews[] {
  if (before.phase !== MatchPhase.RUNNING || now.phase !== MatchPhase.RUNNING || (before.hostFaction === now.hostFaction && before.hostSeat === now.hostSeat)) return [];
  const host = hostOf(now);
  return host ? [{ kind: "host", who: personOf(host) }] : [];
}

/** Those who lead each nation, in the order in which they come. */
export function byNation(players: readonly Player[]): Map<number, Player[]> {
  const nations = new Map<number, Player[]>();
  for (const p of players) nations.set(p.factionId, [...(nations.get(p.factionId) ?? []), p]);
  return nations;
}

/** So many lead one nation that the match goes on when one of them is lost (crates/server/src/room/party.rs), and that the top bar counts them. */
export const MANY = 3;

/** Whether the match goes on though one of this nation is lost, as long as another is there. */
export const carriesOn = ({ players }: Status, factionId: number): boolean => players.filter((p) => p.factionId === factionId).length >= MANY;

/** The host, or nobody while none is connected. */
export const hostOf = ({ players, hostFaction, hostSeat }: Status): Player | undefined => players.find((p) => p.factionId === hostFaction && p.seat === hostSeat);

/** Null while it runs, and when this player paused it: they know. */
export function standstill(status: Status | null, me: Place): Standstill | null {
  if (!status?.paused || status.phase !== MatchPhase.RUNNING) return null;
  const { pauseCause, turnedBy } = status;
  if (pauseCause === PauseCause.UNATTENDED) return { kind: "unattended" };
  if (pauseCause === PauseCause.READING) {
    const all = status.players.filter((p) => p.reading);
    if (!all.length) return { kind: "read" };
    // One who is silent for a moment is not through with it, and one who is gone is not to be waited for as a reader.
    const readers = all.filter((p) => p.absence !== Absence.GONE);
    if (!readers.length) return { kind: "lost", who: personOf(all[0]), now: "gone" };
    // One who is the last to read knows.
    const who = readers.filter((p) => !at(p, me)).map(personOf);
    return who.length ? { kind: "reading", who } : null;
  }
  if (!turnedBy) return null;
  const mine = isMe(turnedBy, status, me);
  // One who is alone did it, though under another name or for another nation.
  const alone = status.players.every((p) => at(p, me));
  if (pauseCause !== PauseCause.LOST) return mine || alone ? null : { kind: "paused", who: turnedBy };
  if (mine) return { kind: "was lost" };
  const player = playerOf(status, turnedBy);
  if (player && isThere(player)) {
    const beaten = (p: Player) => status.defeats.some((d) => d.factionId === p.factionId);
    const missing = status.players.filter((p) => !isThere(p) && !beaten(p)).map(personOf);
    if (missing.length) return { kind: "others lost", who: turnedBy, missing };
  }
  return { kind: "lost", who: turnedBy, now: !player ? "replaced" : player.absence === Absence.GONE ? "gone" : isThere(player) ? "back" : "silent" };
}

/** The notice of that news. `who` is its person, as the screen names them. */
export function peopleText(news: PeopleNews, who: string): string {
  switch (news.kind) {
    case "speed": return S.people.speed(who, news.speed);
    case "lost": return news.silent ? S.people.isSilent(who) : S.people.isLost(who);
    case "resumed": return S.people.resumed(who);
    default: return S.people[news.kind](who);
  }
}
