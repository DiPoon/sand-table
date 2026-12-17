import { expect, test } from "vitest";
import { DefeatCause, MatchPhase } from "./gen/sandtable/v1/sandtable_pb";
import { gatherings, verdict } from "./outcome";
import type { Status } from "./store";

const status = (gathered: number[], winner: number | null, fell: number[] = []): Status => ({
  phase: MatchPhase.ENDED,
  paused: false,
  speed: 1,
  tick: 10,
  hostFaction: 1,
  players: [],
  defeats: fell.map((factionId) => ({ factionId, cause: DefeatCause.SURRENDERED })),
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

test("a close result shows what decided it", () => {
  const shown = (...gathered: number[]) => gatherings(status(gathered, 1).result!);
  expect(shown(1135.5, 134.25)).toEqual(["1,135", "134"]);
  expect(shown(135.5, 135.25)).toEqual(["135.5", "135.2"]);
  expect(shown(135.25, 135.2)).toEqual(["135.25", "135.20"]);
  expect(shown(135.251, 135.252)).toEqual(["135.251", "135.252"]);
  expect(shown(135.5, 135.5)).toEqual(["135", "135"]);
});
