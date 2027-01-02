import { describe, expect, it } from "vitest";
import { Absence, DefeatCause, MatchPhase, PauseCause } from "./gen/sandtable/v1/sandtable_pb";
import { hostNews, peopleNews, standstill } from "./people";
import type { Person, Player, Status } from "./store";

const [ME, FRIEND] = [1, 2].map((factionId) => ({ factionId, seat: 1 }));
const me = { ...ME, name: "민수" };
const friend = { ...FRIEND, name: "영희" };
const there = (who: Person, absence = Absence.UNSPECIFIED): Player => ({ ...who, absence, reading: false });

const state = (more: Partial<Status> = {}): Status => ({
  phase: MatchPhase.RUNNING, paused: false, pauseCause: PauseCause.UNSPECIFIED, speed: 1, tick: 0, hostFaction: ME.factionId, hostSeat: 1, newcomer: false, scenario: "sample",
  players: [there(me), there(friend)], fillWithOpponents: false, opponents: [], defeats: [], timeLimit: 0, ...more,
});
const pausedBy = (who: typeof me) => state({ paused: true, pauseCause: PauseCause.PLAYER, turnedBy: who });

describe("what the others did to the match", () => {
  it("names who let it go on, and not to themselves", () => {
    const on = state({ turnedBy: friend });
    expect(peopleNews(pausedBy(me), on, ME)).toEqual([{ kind: "resumed", who: friend }]);
    expect(peopleNews(pausedBy(me), on, FRIEND)).toEqual([]);
    expect(peopleNews(on, on, ME), "it ran already").toEqual([]);
  });

  it("names who made it faster, also when that one is not the host any more", () => {
    const faster = state({ speed: 5, speedBy: friend, hostFaction: ME.factionId, hostSeat: 1 });
    expect(peopleNews(state(), faster, ME)).toEqual([{ kind: "speed", who: friend, speed: 5 }]);
    expect(peopleNews(state(), faster, FRIEND)).toEqual([]);
    expect(peopleNews(state({ speed: 3 }), state({ speed: 1 }), ME), "nobody picked it").toEqual([]);
  });

  it("is of a match that runs: a speed picked in the lobby is no news, nor is the start", () => {
    const lobby = state({ phase: MatchPhase.LOBBY });
    const faster = { speed: 2, speedBy: friend };
    expect(peopleNews(lobby, state({ phase: MatchPhase.LOBBY, ...faster }), ME)).toEqual([]);
    expect(peopleNews(lobby, state(faster), ME)).toEqual([]);
  });

  it("names the new host to everybody, also to that one, but not what a match begins with", () => {
    const passed = state({ hostFaction: FRIEND.factionId, hostSeat: 1 });
    for (const who of [ME, FRIEND]) {
      expect(peopleNews(state(), passed, who)).toEqual([{ kind: "host", who: friend }]);
      expect(peopleNews(passed, state(), who)).toEqual([{ kind: "host", who: me }]);
    }
    expect(peopleNews(state(), state({ hostFaction: 0, hostSeat: 0, players: [] }), ME)).not.toContainEqual(expect.objectContaining({ kind: "host" }));
    expect(peopleNews(state({ phase: MatchPhase.LOBBY }), passed, ME)).toEqual([]);
    expect(hostNews(state(), passed)).toEqual([{ kind: "host", who: friend }]);
    expect(hostNews(passed, passed)).toEqual([]);
    expect(hostNews(state(), state({ phase: MatchPhase.LOBBY, hostFaction: FRIEND.factionId, hostSeat: 1 }))).toEqual([]);
  });

  it("is said of one who had this nation before", () => {
    const before = { ...ME, name: "철수" };
    expect(peopleNews(pausedBy(friend), state({ turnedBy: before }), ME)).toEqual([{ kind: "resumed", who: before }]);
    expect(standstill(pausedBy(before), ME)).toEqual({ kind: "paused", who: before });
  });
});

describe("why a match stands still", () => {
  it("is told to everybody but the one who paused it", () => {
    expect(standstill(pausedBy(friend), ME)).toEqual({ kind: "paused", who: friend });
    expect(standstill(pausedBy(friend), FRIEND)).toBeNull();
    expect(standstill(state({ turnedBy: friend }), ME)).toBeNull();
    expect(standstill(null, ME)).toBeNull();
    const alone = { ...pausedBy({ ...FRIEND, name: "민수" }), players: [there({ ...ME, name: "민수2" })] };
    expect(standstill(alone, ME), "who is alone did it, under another name").toBeNull();
    expect(standstill(state({ paused: true, pauseCause: PauseCause.UNATTENDED }), ME)).toEqual({ kind: "unattended" });
  });
});

describe("the others come and go", () => {
  const gone = there(friend, Absence.GONE);
  const silent = there(friend, Absence.SILENT);
  const room = (friends: Player[], more: Partial<Status> = {}) => state({ players: [there(me), ...friends], ...more });
  const lost = (friends: Player[], who = friend) => room(friends, { paused: true, pauseCause: PauseCause.LOST, turnedBy: who });
  const here = room([there(friend)]);

  it("says who stopped the match by being lost, and how it is with them, and that is not news as well", () => {
    expect(standstill(lost([gone]), ME)).toEqual({ kind: "lost", who: friend, now: "gone" });
    expect(standstill(lost([silent]), ME)).toEqual({ kind: "lost", who: friend, now: "silent" });
    expect(standstill(lost([there(friend)]), ME)).toEqual({ kind: "lost", who: friend, now: "back" });
    expect(standstill(lost([there(friend)]), FRIEND)).toEqual({ kind: "was lost" });
    expect(standstill(lost([there({ ...friend, name: "철수" })]), ME), "another has the place").toMatchObject({ now: "replaced" });
    for (const [a, b] of [[here, lost([silent])], [lost([silent]), lost([gone])], [lost([gone]), lost([there(friend)])]]) expect(peopleNews(a, b, ME)).toEqual([]);
  });

  it("does not send on a match in which another one is still away, as the one it stopped for is back", () => {
    const third = { factionId: 3, seat: 1, name: "철수" };
    const both = lost([gone, there(third, Absence.GONE)]);
    expect(standstill(both, ME)).toEqual({ kind: "lost", who: friend, now: "gone" });
    const one = lost([there(friend), there(third, Absence.GONE)]);
    expect(standstill(one, ME)).toEqual({ kind: "others lost", who: friend, missing: [third] });
    expect(standstill(one, FRIEND), "who is back knows why it stands").toEqual({ kind: "was lost" });
    const defeats = [{ factionId: 3, cause: DefeatCause.SURRENDERED, heir: 0, left: 0 }];
    expect(standstill({ ...one, defeats }, ME), "nobody waits for who is beaten").toMatchObject({ now: "back" });
    expect(standstill(lost([there(friend), there(third)]), ME)).toMatchObject({ now: "back" });
  });

  it("tells it of a match that does not stop for it, once", () => {
    expect(peopleNews(here, room([silent]), ME)).toEqual([{ kind: "lost", who: friend, silent: true }]);
    expect(peopleNews(here, room([gone]), ME)).toEqual([{ kind: "lost", who: friend, silent: false }]);
    expect(peopleNews(room([silent]), room([gone]), ME)).toEqual([]);
    expect(peopleNews(room([gone]), here, ME)).toEqual([{ kind: "back", who: friend }]);
    expect(peopleNews(here, room([gone]), FRIEND)).toEqual([]);
  });

  it("tells who leaves and who joins", () => {
    const other = { ...FRIEND, name: "철수" };
    expect(peopleNews(here, room([]), ME)).toEqual([{ kind: "left", who: friend }]);
    expect(peopleNews(room([]), here, ME)).toEqual([{ kind: "joined", who: friend }]);
    expect(peopleNews(room([gone]), room([there(other)]), ME)).toEqual([{ kind: "joined", who: other }]);
    expect(peopleNews(room([], { phase: MatchPhase.LOBBY }), here, ME)).toEqual([]);
  });
});

describe("the guide", () => {
  const reads = (who: Person, absence?: Absence) => ({ ...there(who, absence), reading: true });
  const begun = (...players: Player[]) => state({ players, paused: true, pauseCause: PauseCause.READING });

  it("says who still reads, and that nobody does any more", () => {
    expect(standstill(begun(there(me), reads(friend)), ME)).toEqual({ kind: "reading", who: [friend] });
    expect(standstill(begun(there(me), reads(friend)), FRIEND), "who reads alone knows").toBeNull();
    expect(standstill(begun(reads(me), reads(friend)), ME)).toEqual({ kind: "reading", who: [friend] });
    expect(standstill(begun(there(me), there(friend)), ME)).toEqual({ kind: "read" });
    expect(standstill(begun(there(me), reads(friend, Absence.SILENT)), ME), "silent for a moment").toEqual({ kind: "reading", who: [friend] });
    expect(standstill(begun(there(me), reads(friend, Absence.GONE)), ME), "gone, and not through with it").toEqual({ kind: "lost", who: friend, now: "gone" });
  });

  it("tells when one is through with it, and not of one who was beaten", () => {
    const [before, now] = [begun(there(me), reads(friend)), begun(there(me), there(friend))];
    expect(peopleNews(before, now, ME)).toEqual([{ kind: "read", who: friend }]);
    expect(peopleNews(before, now, FRIEND)).toEqual([]);
    const defeats = [{ factionId: FRIEND.factionId, cause: DefeatCause.SURRENDERED, heir: 0, left: 0 }];
    expect(peopleNews(before, { ...now, defeats }, ME)).toEqual([]);
  });
});
