import { create } from "@bufbuild/protobuf";
import { describe, expect, it, test } from "vitest";
import { DefeatCause, MatchPhase, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { amounts, ending, endText, fallsText, fallText, scoreline, standings, verdict } from "./outcome";
import { S } from "./strings";
import { StaticInfo, type Status } from "./store";
import { kept } from "./ui/nations";

const status = (output: number[], winner: number | null, fell: number[] = []): Status => ({
  phase: MatchPhase.ENDED,
  paused: false, pauseCause: 0,
  speed: 1,
  tick: 10,
  hostFaction: 1, hostSeat: 1, newcomer: false, scenario: "sample",
  timeLimit: 0,
  players: [],
  fillWithOpponents: false,
  opponents: [],
  defeats: fell.map((factionId) => ({ factionId, cause: DefeatCause.SURRENDERED, heir: 0, left: 0 })),
  result: winner === null ? undefined : { winner, stopped: false, factions: output.map((n, i) => ({ factionId: i + 1, output: n, lost: 0 })) },
});

test("who won, lost or drew", () => {
  expect([1, 2].map((f) => verdict(status([5, 4], 1), f))).toEqual(["won", "lost"]);
  expect([1, 2].map((f) => verdict(status([5, 5], 0), f))).toEqual(["draw", "draw"]);
  // Out early, and the two that are left end in a draw.
  expect([1, 2, 3].map((f) => verdict(status([5, 9, 5], 0, [2]), f))).toEqual(["draw", "lost", "draw"]);
  // Out early, and the others still play.
  expect(verdict(status([5, 9, 5], null, [2]), 2)).toBe("lost");
  // Everybody fell in one tick.
  expect([1, 2].map((f) => verdict(status([0, 0], 0, [1, 2]), f))).toEqual(["draw", "draw"]);
});

test("how it ended is true of everybody in the table", () => {
  const name = (id: number) => `F${id}`;
  expect(endText(status([5, 4], 1), name)).toBe(S.end.time);
  // The second made more when it fell: only those that were left are compared.
  expect(endText(status([5, 9, 4], 1, [2]), name)).toBe(S.end.timeLeft);
  expect(endText(status([5, 9, 5], 0, [2]), name)).toBe(S.end.timeDraw);
  expect(endText(status([5, 9], 1, [2]), name)).toBe(S.end.last("F1"));
  expect(endText(status([0, 0], 0, [1, 2]), name)).toBe(S.end.nobody);
  expect(endText(status([5, 9, 5], null, [2]), name)).toBe(S.end.playOn);
});

test("a match the host ended says so, and names the same winner", () => {
  const name = (id: number) => `F${id}`;
  const stopped = (winner: number) => {
    const s = status([0, 9, 5], winner, [1]);
    s.result!.stopped = true;
    return s;
  };
  expect(ending(stopped(2))).toBe("stopped");
  expect(endText(stopped(2), name)).toBe(S.end.stopped);
  expect(endText(stopped(0), name)).toBe(S.end.stoppedDraw);
  expect([1, 2, 3].map((f) => verdict(stopped(2), f))).toEqual(["lost", "won", "lost"]);
});

test("the score has the own side first, and no more sides than fit", () => {
  const { sides, all } = scoreline({ scores: [10, 40, 20, 30], factionId: 3 });
  expect(sides.map((s) => s.id)).toEqual([3, 2, 4]);
  expect(all).toHaveLength(4);
});

test("what became of a faction that fell", () => {
  const name = (id: number) => ["", "독일", "폴란드", "소련"][id];
  const text = (cause: DefeatCause, heir: number, left: number) => fallText({ factionId: 2, cause, heir, left }, 1, name);
  expect(text(DefeatCause.OVERRUN, 1, 12)).toBe("폴란드 — 생산 시설을 거의 다 잃고 항복했습니다. 남은 땅 12칸을 넘겨받았습니다.");
  expect(text(DefeatCause.OVERRUN, 3, 12)).toBe("폴란드 — 생산 시설을 거의 다 잃고 항복했습니다. 남은 땅 12칸이 소련에 넘어갔습니다.");
  expect(text(DefeatCause.SURRENDERED, 0, 5)).toBe("폴란드 — 항복했습니다. 남은 땅 5칸은 주인이 없습니다.");
  // Nothing was left: nothing to say of it.
  expect(text(DefeatCause.DESTROYED, 0, 0)).toBe("폴란드 — 땅에 선 사단과 생산 시설이 하나도 남지 않았습니다. 군함과 바다 위의 사단은 세지 않습니다.");
});

test("several that fell at once are told in one line", () => {
  const name = (id: number) => ["", "독일", "폴란드", "소련", "프랑스"][id];
  const fall = (factionId: number, heir: number, left: number) => ({ factionId, cause: DefeatCause.OVERRUN, heir, left });
  expect(fallsText([fall(2, 1, 12)], 1, name)).toBe("폴란드 — 생산 시설을 거의 다 잃고 항복했습니다. 남은 땅 12칸을 넘겨받았습니다.");
  expect(fallsText([fall(2, 1, 12), fall(3, 4, 5), fall(4, 1, 3)], 1, name)).toBe("나라 3곳이 졌습니다 — 폴란드, 소련, 프랑스. 남은 땅 15칸을 넘겨받았습니다.");
  expect(fallsText([fall(2, 3, 12), fall(4, 3, 3)], 1, name)).toBe("나라 2곳이 졌습니다 — 폴란드, 프랑스.");
});

test("why a match is over, with a time limit or without", () => {
  expect(ending(status([5, 4], 1))).toBe("time");
  expect(ending(status([5, 5, 0], 0, [3]))).toBe("time");
  expect(ending(status([5, 0], 1, [2]))).toBe("last");
  expect(ending(status([0, 0], 0, [1, 2]))).toBe("nobody");
  expect(ending(status([5, 5, 0], null, [3]))).toBeNull();
});

test("a close result shows what decided it", () => {
  const shown = (...made: number[]) => amounts(made);
  expect(shown(1135.5, 134.25)).toEqual(["1,135", "134"]);
  expect(shown(135.5, 135.25)).toEqual(["135.5", "135.2"]);
  expect(shown(135.25, 135.2)).toEqual(["135.25", "135.20"]);
  expect(shown(135.251, 135.252)).toEqual(["135.251", "135.252"]);
  expect(shown(135.5, 135.5)).toEqual(["135", "135"]);
});

describe("how far from surrendering", () => {
  const st = new StaticInfo(create(StaticDataSchema, {
    surrenderBelow: 200,
    factions: [
      { key: "a", name: "A", startFactoryLevels: 10 },
      { key: "b", name: "B", startFactoryLevels: 29 },
      { key: "c", name: "C" }, // never had a factory: the rule leaves it alone
    ],
  }));
  const at = (...held: [controller: number, factory: number][]) =>
    standings({ static: st, status: null, provinces: held.map(([controller, factory]) => ({ controller, factory, hub: 0, visible: false, inBattle: false })) });

  it("counts every level held, also those taken or built", () => {
    expect(at([1, 6], [1, 5], [2, 29], [0, 9]).map((s) => [s.id, s.share])).toEqual([[1, 1100], [2, 1000]]);
  });

  it("tells the level whose loss ends it, as the server counts", () => {
    // 1000 × the levels < 200 × those at the start.
    const surrenders = (levels: number, start: number) => 1000 * levels < 200 * start;
    for (const [id, start] of [[1, 10], [2, 29]]) {
      for (let levels = Math.ceil(start / 5); levels <= 2 * start; levels++) {
        const { left, fallen } = at([id, levels])[id - 1];
        expect(fallen).toBe(false);
        expect(surrenders(levels - left, start), `${levels} of ${start}`).toBe(true);
        expect(surrenders(levels - left + 1, start), `${levels} of ${start}`).toBe(false);
      }
    }
  });

  it("has fallen in the view in which it goes below the line, before the status says so", () => {
    expect(at([1, 2]).map((s) => [s.id, s.left, s.fallen])).toEqual([[1, 1, false], [2, 0, true]]);
    expect(at([1, 1])[0]).toMatchObject({ left: 0, fallen: true });
  });

  it("is empty without the rule", () => {
    const none = new StaticInfo(create(StaticDataSchema, { factions: [{ key: "a", startFactoryLevels: 10 }] }));
    expect(standings({ static: none, status: null, provinces: [] })).toEqual([]);
  });
});

test("what a nation has kept of its factories is not counted beyond all of them", () => {
  expect([0, 199, 200, 999, 1000].map(kept)).toEqual(["0%", "19%", "20%", "99%", "100%"]);
  expect([1001, 175_380].map(kept)).toEqual(["100% 이상", "100% 이상"]);
});
