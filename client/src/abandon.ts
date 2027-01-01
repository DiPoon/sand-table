// Gives up a match that nobody is in, from the join screen: only the host opens a new one, and that is somebody who sits in it.
// So this sits down for a moment, opens it and leaves again. Nothing is drawn of it.

import { defaultURL, type JoinInfo, type LineMaker, Session } from "./net";
import { MatchPhase } from "./gen/sandtable/v1/sandtable_pb";
import { Store } from "./store";

const LONGEST_MS = 15_000;

/** Kept once the lobby of the next match is free. Refused if somebody else came back to the match by now: it is theirs as well. */
export async function abandon(join: JoinInfo, url = defaultURL(), line?: LineMaker): Promise<void> {
  const store = new Store();
  const kept = new Map<string, string>(); // not that of the tab: a reload must not lead into this seat
  const storage = { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v), removeItem: (k: string) => void kept.delete(k) };
  let session: Session | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await new Promise<void>((done, fail) => {
      let asked = false;
      timer = setTimeout(() => fail(new Error("no answer")), LONGEST_MS);
      session = new Session(store, join, { url, storage, line }, {
        fatal: (e) => fail(new Error(e.message)),
        error: (e) => fail(new Error(e.message)),
        message: () => {
          const { status, joined, isHost } = store;
          if (!joined || !status) return;
          if (status.phase === MatchPhase.LOBBY) done();
          else if (asked) return; // the next one opens, whoever has come meanwhile
          else if (!isHost || status.players.length > 1) fail(new Error("somebody is in the match"));
          else asked = session!.send({ case: "rematch", value: {} });
        },
      });
      session.start();
    });
  } finally {
    clearTimeout(timer);
    await session?.stop();
  }
}
