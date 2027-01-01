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
  /** The server stopped it, as this one was lost. `now` says how it is with them by now. */
  | { kind: "lost"; who: Person; now: "gone" | "silent" | "back" }
  /** The same, and they are back, but these are away. */
  | { kind: "others lost"; who: Person; missing: Person[] }
  /** The same, of this player. */
  | { kind: "was lost" }
  /** It began so for those who read the guide. `who`: the others who still do. */
  | { kind: "reading"; who: Person[] }
  /** Nobody does any more. */
  | { kind: "read" };

/** Somebody else may have had the nation before: one person is a nation and a name. */
const playerOf = ({ players }: Status, who: Person): Player | undefined => players.find((p) => p.factionId === who.factionId && p.name === who.name);
const isMe = (who: Person, status: Status, me: number): boolean => who.factionId === me && !!playerOf(status, who);
const isThere = (p: Player): boolean => p.absence === Absence.UNSPECIFIED;

/** The news between two states of one match that runs. Nothing that `me`, a faction, did, and nothing that `standstill` says all the while. */
export function peopleNews(before: Status, now: Status, me: number): PeopleNews[] {
  if (before.phase !== MatchPhase.RUNNING || now.phase !== MatchPhase.RUNNING) return [];
  const news: PeopleNews[] = [];
  if (before.paused && !now.paused && now.turnedBy && !isMe(now.turnedBy, now, me)) news.push({ kind: "resumed", who: now.turnedBy });
  if (before.speed !== now.speed && now.speedBy && !isMe(now.speedBy, now, me)) news.push({ kind: "speed", who: now.speedBy, speed: now.speed });
  const said = standstill(now, me);
  const others = ({ players }: Status) => players.filter((p) => p.factionId !== me && !(said?.kind === "lost" && said.who.factionId === p.factionId && said.who.name === p.name));
  for (const p of others(now)) {
    const was = playerOf(before, p);
    const who = { factionId: p.factionId, name: p.name };
    if (!was) news.push({ kind: "joined", who });
    else if (isThere(was) && !isThere(p)) news.push({ kind: "lost", who, silent: p.absence === Absence.SILENT });
    else if (!isThere(was) && isThere(p)) news.push({ kind: "back", who });
    // The guide of one who is beaten ends as well, but they are not through with it.
    else if (was.reading && !p.reading && !now.defeats.some((d) => d.factionId === p.factionId)) news.push({ kind: "read", who });
  }
  // One who was away already, and whose nation somebody else takes, does not leave now.
  for (const p of others(before)) if (isThere(p) && !playerOf(now, p)) news.push({ kind: "left", who: { factionId: p.factionId, name: p.name } });
  return [...news, ...hostNews(before, now)];
}

/** Who is the host now, if it was another: also for one who joins again, as the role may have passed while they were away. */
export function hostNews(before: Status, now: Status): PeopleNews[] {
  if (before.phase !== MatchPhase.RUNNING || now.phase !== MatchPhase.RUNNING || before.hostFaction === now.hostFaction) return [];
  const host = now.players.find((p) => p.factionId === now.hostFaction);
  return host ? [{ kind: "host", who: { factionId: host.factionId, name: host.name } }] : [];
}

/** Null while it runs, and when this player paused it: they know. */
export function standstill(status: Status | null, me: number): Standstill | null {
  if (!status?.paused || status.phase !== MatchPhase.RUNNING) return null;
  const { pauseCause, turnedBy } = status;
  if (pauseCause === PauseCause.UNATTENDED) return { kind: "unattended" };
  if (pauseCause === PauseCause.READING) {
    const all = status.players.filter((p) => p.reading);
    if (!all.length) return { kind: "read" };
    // One who is silent for a moment is not through with it, and one who is gone is not to be waited for as a reader.
    const readers = all.filter((p) => p.absence !== Absence.GONE);
    if (!readers.length) return { kind: "lost", who: { factionId: all[0].factionId, name: all[0].name }, now: "gone" };
    // One who is the last to read knows.
    const who = readers.filter((p) => p.factionId !== me).map(({ factionId, name }) => ({ factionId, name }));
    return who.length ? { kind: "reading", who } : null;
  }
  if (!turnedBy) return null;
  const mine = isMe(turnedBy, status, me);
  // One who is alone did it, though under another name or for another nation.
  const alone = status.players.every((p) => p.factionId === me);
  if (pauseCause !== PauseCause.LOST) return mine || alone ? null : { kind: "paused", who: turnedBy };
  if (mine) return { kind: "was lost" };
  const player = playerOf(status, turnedBy);
  if (player && isThere(player)) {
    const beaten = (p: Player) => status.defeats.some((d) => d.factionId === p.factionId);
    const missing = status.players.filter((p) => !isThere(p) && !beaten(p)).map(({ factionId, name }) => ({ factionId, name }));
    if (missing.length) return { kind: "others lost", who: turnedBy, missing };
  }
  return { kind: "lost", who: turnedBy, now: !player || player.absence === Absence.GONE ? "gone" : isThere(player) ? "back" : "silent" };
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
