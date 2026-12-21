// Two browsers of one player, on the map of Europe: while one has a corps in hand and is cut off, the
// other dissolves it and founds a new one in its place. Once the first is back, what was chosen of the
// old one is not taken for the new one: the question whether to dissolve it, the corps selected, those
// picked together, those listed, and the one that new divisions go to.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { join, pause, resume } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8133", viewport: { width: 1440, height: 860 } });

const card = (page: Page, corps: number) => page.locator(`.army-cards .army[data-army="${corps}"]`);
const founded = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)?.founded, corps);

/** What this browser holds of the corps, by their numbers. */
const chosen = (page: Page) => page.evaluate(() => {
  const g = window.sandtable as unknown as { army: number; picked: Set<number>; listed: number[]; raiseInto: number };
  return { army: g.army, picked: [...g.picked].sort((a, b) => a - b), listed: [...g.listed], raiseInto: g.raiseInto };
});

/**
 * The same player in another browser, while this one is cut off and the match stands still: the corps is dissolved and a new one
 * takes its place, both in one tick, so that this one sees no gap. `number` is that of the corps.
 */
async function replace(page: Page, browser: Browser, corps: number, number: number) {
  const was = await founded(page, corps);
  // The token that proves who joined is kept for the tab: the other one takes it over, and this one gets back in later.
  const session = await page.evaluate(() => JSON.stringify(sessionStorage));
  await page.context().setOffline(true);
  const other = await (await browser.newContext({ viewport: { width: 1440, height: 860 } })).newPage();
  await other.addInitScript((saved) => {
    for (const [key, value] of Object.entries(JSON.parse(saved) as Record<string, string>)) sessionStorage.setItem(key, value);
  }, session);
  await other.goto("/");
  await other.waitForFunction(() => window.sandtable?.store.joined);
  await card(other, corps).click();
  await other.locator(".corps-tools .dissolve").click();
  await other.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
  const division = await other.evaluate((id) => window.sandtable.store.divisions.find((d) => d.own && d.army === id)!.id, corps);
  await other.evaluate((id) => {
    const g = window.sandtable as unknown as { selectArmy(id: number): void; selected: Set<number>; updatePanel(): void };
    g.selectArmy(0);
    g.selected.add(id);
    g.updatePanel();
  }, division);
  await other.keyboard.press(`Control+${number}`);
  await resume(other);
  await expect.poll(() => founded(other, corps)).not.toBe(was);
  await pause(other);
  await other.context().close();
  await page.context().setOffline(false);
  await expect.poll(() => founded(page, corps), { timeout: 30_000 }).not.toBe(was);
}

test("what was chosen of a corps is let go when another browser puts a new one in its place", async ({ page, browser }) => {
  test.setTimeout(120_000);
  page.setDefaultTimeout(15_000);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const [, second, third] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));

  await test.step("the question goes, and the corps is no longer selected", async () => {
    await card(page, second).click();
    await page.locator(".corps-tools .dissolve").click();
    const question = page.locator("dialog.confirm");
    await expect(question).toContainText("해체하시겠습니까?");
    await replace(page, browser, second, 2);
    await expect(question).toBeHidden();
    expect(await chosen(page)).toEqual({ army: 0, picked: [], listed: [], raiseInto: 0 });
    expect(await page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id).length, second)).toBe(1);
  });

  await test.step("of those picked and listed together only the other stays", async () => {
    await card(page, second).click();
    await card(page, third).click({ modifiers: ["Control"] });
    expect(await chosen(page)).toEqual({ army: third, picked: [second, third], listed: [second, third], raiseInto: 0 });
    await replace(page, browser, second, 2);
    expect(await chosen(page)).toEqual({ army: third, picked: [third], listed: [third], raiseInto: 0 });
    await page.keyboard.press("Escape");
  });

  await test.step("new divisions are not offered to it", async () => {
    await card(page, second).click();
    await page.evaluate(() => window.sandtable.setBuildTool("raise"));
    expect((await chosen(page)).raiseInto).toBe(second);
    await replace(page, browser, second, 2);
    expect((await chosen(page)).raiseInto).toBe(0);
  });
});
