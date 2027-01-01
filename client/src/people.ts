// What the other people in a match did to it: who paused it, who let it go on, who made it faster. Read off two states of
// the room, one after the other: states in between may never come (docs/protocol.md §7), and what was undone at once is no news.

import { MatchPhase, PauseCause } from "./gen/sandtable/v1/sandtable_pb";
import type { Person, Status } from "./store";

export type PeopleNews =
  | { kind: "resumed"; who: Person }
  | { kind: "speed"; who: Person; speed: number };

/** Why the match stands still, as far as this player has to be told. */
export type Standstill =
  | { kind: "paused"; who: Person }
  /** The server stopped it, with nobody there. */
  | { kind: "unattended" };

/** Whether that was this player. Somebody else may have had the nation before. */
function isMe(who: Person, { players }: Status, me: number): boolean {
  return who.factionId === me && players.some((p) => p.factionId === me && p.name === who.name);
}

/** What the others did between two states of one match that runs. Nothing that `me`, a faction, did. */
export function peopleNews(before: Status, now: Status, me: number): PeopleNews[] {
  if (before.phase !== MatchPhase.RUNNING || now.phase !== MatchPhase.RUNNING) return [];
  const news: PeopleNews[] = [];
  if (before.paused && !now.paused && now.turnedBy && !isMe(now.turnedBy, now, me)) news.push({ kind: "resumed", who: now.turnedBy });
  if (before.speed !== now.speed && now.speedBy && !isMe(now.speedBy, now, me)) news.push({ kind: "speed", who: now.speedBy, speed: now.speed });
  return news;
}

/** Null while it runs, and when this player paused it: they know. */
export function standstill(status: Status | null, me: number): Standstill | null {
  if (!status?.paused || status.phase !== MatchPhase.RUNNING) return null;
  const { pauseCause, turnedBy } = status;
  if (pauseCause === PauseCause.UNATTENDED) return { kind: "unattended" };
  return turnedBy && !isMe(turnedBy, status, me) ? { kind: "paused", who: turnedBy } : null;
}
