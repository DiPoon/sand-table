import { expect, test } from "vitest";
import { DefeatCause, MatchPhase } from "./gen/sandtable/v1/sandtable_pb";
import { fallText, gatherings, verdict } from "./outcome";
import type { Status } from "./store";

const status = (gathered: number[], winner: number | null, fell: number[] = []): Status => ({
  phase: MatchPhase.ENDED,
  paused: false,
  speed: 1,
  tick: 10,
  hostFaction: 1,
  players: [],
  defeats: fell.map((factionId) => ({ factionId, cause: DefeatCause.SURRENDERED, heir: 0, left: 0 })),
  result: winner === null ? undefined : { winner, factions: gathered.map((g, i) => ({ factionId: i + 1, gathered: g, lost: 0 })) },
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

test("what became of a faction that fell", () => {
  const name = (id: number) => ["", "독일", "폴란드", "소련"][id];
  const text = (cause: DefeatCause, heir: number, left: number) => fallText({ factionId: 2, cause, heir, left }, 1, name);
  expect(text(DefeatCause.OVERRUN, 1, 12)).toBe("폴란드 — 생산 시설을 거의 다 잃고 항복했습니다. 남은 땅 12칸을 넘겨받았습니다.");
  expect(text(DefeatCause.OVERRUN, 3, 12)).toBe("폴란드 — 생산 시설을 거의 다 잃고 항복했습니다. 남은 땅 12칸이 소련에 넘어갔습니다.");
  expect(text(DefeatCause.SURRENDERED, 0, 5)).toBe("폴란드 — 항복했습니다. 남은 땅 5칸은 주인이 없습니다.");
  // Nothing was left: nothing to say of it.
  expect(text(DefeatCause.DESTROYED, 0, 0)).toBe("폴란드 — 사단과 생산 시설을 모두 잃었습니다.");
});

test("a close result shows what decided it", () => {
  const shown = (...gathered: number[]) => gatherings(gathered);
  expect(shown(1135.5, 134.25)).toEqual(["1,135", "134"]);
  expect(shown(135.5, 135.25)).toEqual(["135.5", "135.2"]);
  expect(shown(135.25, 135.2)).toEqual(["135.25", "135.20"]);
  expect(shown(135.251, 135.252)).toEqual(["135.251", "135.252"]);
  expect(shown(135.5, 135.5)).toEqual(["135", "135"]);
});
