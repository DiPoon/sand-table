import { describe, expect, it } from "vitest";
import { S } from "./strings";
import { type MatchInfo, noRoom } from "./ui/join";

const [mine, free, led] = [{ taken: true, player: "민수" }, { taken: false }, { taken: true, opponent: true }];
const lost = { taken: false, away: "민수" };
const match = (phase: string, ...seats: Partial<MatchInfo["factions"][number]>[]): MatchInfo => ({
  id: "m", phase, tick: 1, host: "민수", factions: seats.map((seat, i) => ({ key: `${i}`, name: "", taken: false, ...seat })),
});

describe("one who finds no nation left", () => {
  it("is sent to the host where a new match would make room, and only there", () => {
    expect(noRoom(match("RUNNING", mine, led), "")).toBe(S.noRoom.begun("민수"));
    expect(noRoom(match("ENDED", mine, led), "")).toBe(S.noRoom.ended("민수"));
    for (const phase of ["LOBBY", "RUNNING", "ENDED"]) expect(noRoom(match(phase, mine, mine), ""), phase).toBe(S.noRoom.people);
  });

  it("hears when that is over, and nothing if there was room all along", () => {
    expect(noRoom(match("LOBBY", mine, free), S.noRoom.begun("민수"))).toBe(S.noRoom.over);
    expect(noRoom(match("LOBBY", mine, free), S.noRoom.over)).toBe(S.noRoom.over);
    expect(noRoom(match("LOBBY", mine, free), "")).toBe("");
  });

  it("is not sent to the seat of somebody who is lost", () => {
    const begun = S.noRoom.begun("민수");
    expect(noRoom(match("RUNNING", lost, led), begun)).toBe(begun);
    expect(noRoom(match("RUNNING", lost, led), S.noRoom.over)).toBe("");
    expect(noRoom(match("RUNNING", lost, led), ""), "it may be theirs").toBe("");
    expect(noRoom(match("RUNNING", lost, free), begun)).toBe(S.noRoom.over);
  });
});
