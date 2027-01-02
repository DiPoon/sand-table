// Screen switching: join screen → game. A tab that already joined (the
// session token is in sessionStorage) goes straight back into the game.

import "./style.css";
import { ErrorCode } from "./gen/sandtable/v1/sandtable_pb";
import { loadSession, type JoinInfo } from "./net";
import { measure } from "./perf";
import { takeSeat } from "./seat";
import { S } from "./strings";
import { Game } from "./ui/game";
import { JoinScreen, RECORD, type Opening } from "./ui/join";

// `?perf=1` shows where the time goes while the match runs (docs/late-game.md).
if (new URLSearchParams(location.search).get("perf") === "1") {
  void import("./ui/perf").then(({ Perf }) => {
    const perf = new Perf(document.body);
    measure(perf);
    Object.assign(window, { sandtablePerf: perf });
  });
}

const app = document.getElementById("app")!;
const query = new URLSearchParams(location.search);
const matchId = query.get("match") || "default";
let screen: Game | JoinScreen | null = null;
let leaveSeat = () => {};

/** What one hears who comes back to a seat that is no longer theirs. */
const GONE: ReadonlySet<ErrorCode> = new Set([ErrorCode.UNKNOWN_FACTION, ErrorCode.FACTION_TAKEN, ErrorCode.NO_VERSUS]);

function showJoin(message?: string, left?: Promise<void>, sought = false) {
  screen?.destroy();
  leaveSeat();
  screen = new JoinScreen(app, matchId, play, message, left, sought);
}

function play(join: JoinInfo, opening?: Opening) {
  screen?.destroy();
  leaveSeat();
  leaveSeat = takeSeat(join.matchId);
  screen = new Game(app, join, {
    // The seat was given up while the connection was lost. Which of the reasons it is now says nothing to one who picked none.
    fatal: (e, sought) => showJoin(sought && GONE.has(e.code) ? S.versus.dropped : S.error[e.code] ?? e.message),
    leave: (closed, sought) => showJoin(undefined, closed, sought),
  }, opening);
}

// `?history=1941-east` opens the record of a real campaign, which has nothing to do with a match:
// no server is asked, and a match this tab is in goes on without it until the player comes back.
if (query.get("history") === RECORD) {
  void import("./ui/history").then(({ HistoryScreen }) => new HistoryScreen(app), () => showJoin(S.history.failed));
} else {
  const saved = loadSession(sessionStorage);
  if (saved && saved.matchId === matchId) play(saved);
  else showJoin();
}
