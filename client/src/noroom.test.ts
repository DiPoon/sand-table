import { describe, expect, it } from "vitest";
import { S } from "./strings";
import { forsaken, type MatchInfo, noRoom } from "./ui/join";

const [mine, free, led] = [{ taken: true, player: "민수" }, { taken: false }, { taken: true, opponent: true }];
const lost = { taken: false, away: "민수" };
const match = (phase: string, ...seats: Partial<MatchInfo["factions"][number]>[]): MatchInfo => ({
  id: "m", match_key: "k", scenario: "s", time_limit: 0, fill: true, phase, tick: 1, host: "민수", factions: seats.map((seat, i) => ({ key: `${i}`, name: "", taken: false, ...seat })),
});

const none = { kind: "", text: "" } as const;
const full = { kind: "full", text: S.noRoom.begun("민수") } as const;
const over = { kind: "over", text: S.noRoom.over } as const;

describe("one who finds no nation left", () => {
  it("is sent to the host where a new match would make room, and only there", () => {
    expect(noRoom(match("RUNNING", mine, led), none, ["영희"])).toEqual(full);
    expect(noRoom(match("ENDED", mine, led), none, ["영희"])).toEqual({ kind: "full", text: S.noRoom.ended("민수") });
    for (const phase of ["LOBBY", "RUNNING", "ENDED"]) {
      expect(noRoom(match(phase, mine, mine), none, ["영희"]), phase).toEqual({ kind: "full", text: S.noRoom.people });
    }
  });

  it("hears when that is over, and nothing if there was room all along", () => {
    expect(noRoom(match("LOBBY", mine, free), full, ["영희"])).toEqual(over);
    expect(noRoom(match("LOBBY", mine, free), over, ["영희"])).toEqual(over);
    expect(noRoom(match("LOBBY", mine, free), none, ["영희"])).toEqual(none);
  });

  it("is not sent to the seat of somebody who is lost, and hears that they may be back", () => {
    const away = { kind: "away", text: S.noRoom.away(["민수"]) };
    expect(noRoom(match("RUNNING", lost, led), full, ["영희"])).toEqual(full);
    for (const said of [none, over]) expect(noRoom(match("RUNNING", lost, led), said, ["영희"])).toEqual(away);
    expect(noRoom(match("RUNNING", lost, led), none, ["민수"]), "it is theirs").toEqual(none);
    expect(noRoom(match("RUNNING", lost, led), full, ["민수"]), "theirs as well").toEqual(none);
    expect(noRoom({ ...match("RUNNING", lost, led), host: undefined }, full, ["영희"]), "no host to ask").toEqual(away);
    expect(noRoom(match("RUNNING", lost, free), full, ["영희"])).toEqual(over);
  });

  it("hears of all whose seats one nation is, and keeps it for any of them", () => {
    const both = { ...lost, missing: ["영희"] };
    expect(noRoom(match("RUNNING", both, led), none, ["철수"])).toEqual({ kind: "away", text: S.noRoom.away(["민수", "영희"]) });
    expect(noRoom(match("RUNNING", both, led), none, ["영희"]), "it is theirs").toEqual(none);
    expect(forsaken(match("RUNNING", both, led), ["민수"]), "the other may come back").toBe(false);
    expect(forsaken(match("RUNNING", lost, led), ["민수"])).toBe(true);
  });
});
