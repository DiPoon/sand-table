import { describe, expect, it } from "vitest";
import { MatchPhase } from "./gen/sandtable/v1/sandtable_pb";
import { S } from "./strings";
import { addressFor } from "./ui/invite";
import { type MatchInfo, unopened } from "./ui/join";

const room = (more: Partial<MatchInfo> = {}): MatchInfo => ({
  id: "m", scenario: "europe", time_limit: 0, fill: true, phase: "LOBBY", tick: 0, factions: [{ key: "a", name: "", taken: false }, { key: "b", name: "", taken: false }], ...more,
});

describe("the title", () => {
  it("asks how to play only where nobody has opened the match", () => {
    expect(unopened(room())).toBe(true);
    expect(unopened(room({ host: "민수" }))).toBe(false);
    expect(unopened(room({ factions: [{ key: "a", name: "", taken: true, player: "민수" }] }))).toBe(false);
    for (const phase of ["RUNNING", "ENDED"]) expect(unopened(room({ phase })), phase).toBe(false);
  });

  it("says whose match it is and how it stands", () => {
    expect(S.title.match("민수", "북아프리카", MatchPhase.LOBBY, 0)).toBe("민수가 연 판 · 북아프리카 · 기다리는 중");
    expect(S.title.match("길동", "유럽", MatchPhase.RUNNING, 53)).toBe("길동이 연 판 · 유럽 · 진행 중(3일차 05시)");
    expect(S.title.match("민수", "유럽", MatchPhase.ENDED, 53)).toBe("민수가 연 판 · 유럽 · 끝남");
    // A server that was started again knows of nobody.
    expect(S.title.match(undefined, "유럽", MatchPhase.RUNNING, 53)).toBe("하던 판이 있습니다 · 유럽 · 3일차 05시");
    expect(S.title.match(undefined, "유럽", MatchPhase.ENDED, 53)).toBe("끝난 판이 있습니다 · 유럽 · 3일차 05시");
  });
});

describe("the address for a friend", () => {
  const of = (href: string) => addressFor(new URL(href) as unknown as Location);
  it("is none where the page was opened on the computer of the server", () => {
    for (const host of ["127.0.0.1:8470", "127.0.1.1", "localhost:8080", "[::1]:8080"]) expect(of(`http://${host}/`), host).toBeNull();
  });
  it("is that of the page, without what is about this browser only", () => {
    expect(of("https://quiet-river.example/")).toBe("https://quiet-river.example/");
    expect(of("https://quiet-river.example/?perf=1#x")).toBe("https://quiet-river.example/");
    expect(of("https://quiet-river.example/?perf=1&match=two")).toBe("https://quiet-river.example/?match=two");
    expect(of("http://192.168.0.7:8080/")).toBe("http://192.168.0.7:8080/");
  });
});
