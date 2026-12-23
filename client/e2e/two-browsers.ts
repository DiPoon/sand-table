// One player in two browsers, one after the other: the tab that joined is cut off, and another one
// goes on with its token.
import type { Browser, Page } from "@playwright/test";
import "./army-match"; // window.sandtable

/** Cuts this page off, lets `act` play in another browser as the same player, and brings this page back. `home`: where the other finds the server. */
export async function elsewhere(page: Page, browser: Browser, act: (other: Page) => Promise<void>, home = "/") {
  // The token that proves who joined is kept for the tab: the other one takes it over, and this one gets back in later.
  const session = await page.evaluate(() => JSON.stringify(sessionStorage));
  await page.context().setOffline(true);
  const other = await (await browser.newContext({ viewport: { width: 1440, height: 860 } })).newPage();
  await other.addInitScript((saved) => {
    for (const [key, value] of Object.entries(JSON.parse(saved) as Record<string, string>)) sessionStorage.setItem(key, value);
  }, session);
  await other.goto(home);
  await other.waitForFunction(() => window.sandtable?.store.joined);
  await act(other);
  const back = joinsAgain(page);
  await other.context().close();
  await page.context().setOffline(false);
  await back;
}

/** Only the connection goes, and comes back at once. */
export async function rejoin(page: Page) {
  const back = joinsAgain(page);
  await page.evaluate(() => {
    const { session } = window.sandtable as unknown as { session: { generation: number; line: { reconnect(generation: number): void } } };
    session.line.reconnect(session.generation);
  });
  await back;
}

/** Resolves with the next snapshot, which only comes to a page that joined. */
const joinsAgain = (page: Page) => page.evaluate(() => new Promise<void>((done) => {
  const off = window.sandtable.store.subscribe((c) => {
    if (c !== "snapshot") return;
    off();
    done();
  });
}));

/** Picks these divisions, as on the map, and presses Ctrl and a digit. */
export async function sendTo(page: Page, divisions: number[], number: number) {
  await page.evaluate((list) => {
    const g = window.sandtable as unknown as { selectArmy(id: number): void; selected: Set<number>; updatePanel(): void };
    g.selectArmy(0);
    for (const id of list) g.selected.add(id);
    g.updatePanel();
  }, divisions);
  await page.keyboard.press(`Control+${number}`);
}
