// Two browsers of one player, on the map of Europe: while one has a corps in hand and is cut off, the
// other dissolves it and founds a new one in its place. Once the first is back, what was chosen of the
// old one is not taken for the new one: the question whether to dissolve it, the corps selected, those
// picked together, those listed, and the one that new divisions go to.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { join, pause, resume } from "./army-match";
import { url } from "./ports";
import { elsewhere, sendTo } from "./two-browsers";

test.use({ baseURL: url(8133), viewport: { width: 1440, height: 860 } });

const card = (page: Page, corps: number) => page.locator(`.army-cards .army[data-army="${corps}"]`);
const founded = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)?.founded, corps);

/** What this browser holds of the corps, by their numbers. */
const chosen = (page: Page) => page.evaluate(() => {
  const g = window.sandtable as unknown as { army: number; picked: Set<number>; listed: number[]; raiseInto: number };
  return { army: g.army, picked: [...g.picked].sort((a, b) => a - b), listed: [...g.listed], raiseInto: g.raiseInto };
});

/**
 * Another browser of the player dissolves the corps while the match stands still, and founds a new one in its place, both in one
 * tick, so that this one sees no gap. `number` is that of the corps.
 */
async function replace(page: Page, browser: Browser, corps: number, number: number) {
  const was = await founded(page, corps);
  await elsewhere(page, browser, async (other) => {
    await card(other, corps).click();
    await other.locator(".corps-tools .dissolve").click();
    await other.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
    const division = await other.evaluate((id) => window.sandtable.store.divisions.find((d) => d.own && d.army === id)!.id, corps);
    await sendTo(other, [division], number);
    await resume(other);
    await expect.poll(() => founded(other, corps)).not.toBe(was);
    await pause(other);
  });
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
