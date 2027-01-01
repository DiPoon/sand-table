import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import { abandon } from "./abandon";
import { MatchPhase, ServerMessageSchema } from "./gen/sandtable/v1/sandtable_pb";
import type { LinePort, Told } from "./line";

const join = { matchId: "m", faction: "a", playerName: "민수" };
const one = { factionId: 1, name: "민수" };
const two = { factionId: 2, name: "영희" };

/** A server that says these in turn. What is asked of it is written down. */
function server(...said: MessageInitShape<typeof ServerMessageSchema>["msg"][]) {
  const asked: string[] = [];
  const line = (tell: (told: Told) => void) => ({
    start: () => queueMicrotask(() => {
      tell({ kind: "state", state: "open", wired: true, generation: 1 });
      for (const msg of said) {
        const view = msg!.case === "welcome" || msg!.case === "snapshot";
        tell({ kind: "message", generation: 1, view, message: toBinary(ServerMessageSchema, create(ServerMessageSchema, { msg })), at: 0, posted: Number.MAX_SAFE_INTEGER, marches: 0, refused: {} });
      }
    }),
    send: () => asked.push("new match"),
    stop: () => {
      asked.push("stop");
      queueMicrotask(() => tell({ kind: "stopped" }));
    },
  }) as unknown as LinePort;
  return { asked, go: () => abandon(join, "ws://x", line) };
}
const status = (phase: MatchPhase, ...players: { factionId: number; name: string }[]) => ({ phase, hostFaction: 1, players });
const welcome = (now: ReturnType<typeof status>) => ({ case: "welcome", value: { factionId: 1, matchKey: "k", static: { factions: [{ key: "a" }, { key: "b" }] }, status: now } }) satisfies MessageInitShape<typeof ServerMessageSchema>["msg"];
const snapshot = { case: "snapshot", value: {} } as const;
const says = (now: ReturnType<typeof status>) => ({ case: "matchStatus", value: now }) as const;

it("opens the next match and leaves it, also if a friend came in meanwhile", async () => {
  const { asked, go } = server(welcome(status(MatchPhase.RUNNING, one)), snapshot, says(status(MatchPhase.RUNNING, one, two)), says(status(MatchPhase.LOBBY, one, two)));
  await go();
  expect(asked).toEqual(["new match", "stop"]);
});

it("does not end a match that somebody is in", async () => {
  const { asked, go } = server(welcome(status(MatchPhase.RUNNING, one, two)), snapshot);
  await expect(go()).rejects.toThrow("somebody");
  expect(asked).toEqual(["stop"]);
});
