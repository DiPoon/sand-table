// Which matches the tabs of this browser sit in. One who opens a second tab on their own match finds no seat there, but they are
// nobody the host has to be told of: that is them. A lock tells, as it goes with its tab however that ends.
// Where the page is neither on this computer nor served over https there are no locks, and nothing is known of other tabs.

const PREFIX = "sandtable.seat.";

/** This tab sits in the match until the returned function is called. Several tabs may, each for a nation of its own. */
export function takeSeat(matchId: string, locks: LockManager | undefined = navigator.locks): () => void {
  let leave = () => {};
  const left = new Promise<void>((resolve) => (leave = resolve));
  locks?.request(PREFIX + matchId, { mode: "shared" }, () => left).catch(console.warn);
  return leave;
}

/** Whether a tab of this browser sits in the match. */
export async function seatedHere(matchId: string, locks: LockManager | undefined = navigator.locks): Promise<boolean> {
  const { held } = (await locks?.query()) ?? {};
  return !!held?.some((lock) => lock.name === PREFIX + matchId);
}
