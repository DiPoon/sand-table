// Two browsers of one player, on the map of Europe: while one asks whether to dissolve a corps and is
// cut off, the other dissolves it and founds a new one in its place. Once the first is back the
// question is not asked of the new one.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, resume } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8133", viewport: { width: 1440, height: 860 } });

const card = (page: Page, corps: number) => page.locator(`.army-cards .army[data-army="${corps}"]`);
const founded = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)?.founded, corps);

test("a question about a corps goes when another browser puts a new one in its place", async ({ page, browser }) => {
  test.setTimeout(90_000);
  page.setDefaultTimeout(15_000);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const [, second] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
  const was = await founded(page, second);

  await card(page, second).click();
  await page.locator(".corps-tools .dissolve").click();
  const question = page.locator("dialog.confirm");
  await expect(question).toContainText("해체하시겠습니까?");

  // The same player in another browser, while this one is cut off and the match stands still: both apply in one tick.
  // The token that proves who joined is kept for the tab: the other one takes it over, and this one gets back in later.
  const session = await page.evaluate(() => JSON.stringify(sessionStorage));
  await page.context().setOffline(true);
  const other = await (await browser.newContext({ viewport: { width: 1440, height: 860 } })).newPage();
  await other.addInitScript((saved) => {
    for (const [key, value] of Object.entries(JSON.parse(saved) as Record<string, string>)) sessionStorage.setItem(key, value);
  }, session);
  await other.goto("/");
  await other.waitForFunction(() => window.sandtable?.store.joined);
  await card(other, second).click();
  await other.locator(".corps-tools .dissolve").click();
  await other.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
  const division = await other.evaluate((id) => window.sandtable.store.divisions.find((d) => d.own && d.army === id)!.id, second);
  await other.evaluate((id) => {
    const g = window.sandtable as unknown as { selectArmy(id: number): void; selected: Set<number>; updatePanel(): void };
    g.selectArmy(0);
    g.selected.add(id);
    g.updatePanel();
  }, division);
  await other.keyboard.press("Control+2");
  await resume(other);
  await expect.poll(() => founded(other, second)).not.toBe(was);
  await pause(other);
  await other.context().close();
  await page.context().setOffline(false);
  await expect.poll(() => founded(page, second), { timeout: 30_000 }).not.toBe(was);
  await expect(question).toBeHidden();
  expect(await page.evaluate(() => window.sandtable.army)).toBe(0); // nor is the new one taken for the one that was picked
  expect(await page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id).length, second)).toBe(1);
});
