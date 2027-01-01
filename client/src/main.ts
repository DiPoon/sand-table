// Screen switching: join screen → game. A tab that already joined (the
// session token is in sessionStorage) goes straight back into the game.

import "./style.css";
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

function showJoin(message?: string, left?: Promise<void>) {
  screen?.destroy();
  leaveSeat();
  screen = new JoinScreen(app, matchId, play, message, left);
}

function play(join: JoinInfo, opening?: Opening) {
  screen?.destroy();
  leaveSeat();
  leaveSeat = takeSeat(join.matchId);
  screen = new Game(app, join, {
    fatal: (e) => showJoin(S.error[e.code] ?? e.message),
    leave: (closed) => showJoin(undefined, closed),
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
