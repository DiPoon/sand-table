// A corps that the server does not dissolve, on the map of Europe: it takes 256 commands of a nation in one tick, and what
// comes after them is refused (QUEUE_FULL). The corps keeps what it was to do and what was set for it, and divisions that wait
// for a corps the server did take still join it. Italy starts with three corps of eight divisions.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { advance, join, pause } from "./army-match";
import { sendTo } from "./two-browsers";

test.use({ baseURL: "http://127.0.0.1:8149", viewport: { width: 1440, height: 860 } });

/** What the server takes of one nation in a tick. */
const LIMIT = 256;

const card = (page: Page, corps: number) => page.locator(`.army-cards .army[data-army="${corps}"]`);
const corpsOf = (page: Page, divisions: number[]) =>
  page.evaluate((ids) => ids.map((id) => window.sandtable.store.division(id)!.army), divisions);
const refused = (page: Page) => page.locator(".toast", { hasText: "명령 거부" });

/** What the corps is to do, and what is set for it, as the staff has it. */
const plan = (page: Page, corps: number) => page.evaluate((id) => {
  const { store } = window.sandtable;
  const { queue, running, destination } = store.army(id)!;
  return {
    queue: queue.map((o) => o.kind), running, destination,
    receives: store.production.receivers.some((r) => r.army === id), favored: store.supply.favored.includes(id),
    shown: store.corps().some((c) => c.id === id),
  };
}, corps);

/** Fills the tick with commands that change nothing, of another corps. */
const fill = (page: Page, corps: number, n: number) => page.evaluate(({ corps, n }) => {
  const { session } = window.sandtable;
  for (let i = 0; i < n; i++) session.command({ case: "setCommander", value: { armyId: corps, commander: 0 } } as Parameters<typeof session.command>[0]);
}, { corps, n });

async function dissolve(page: Page, corps: number) {
  await card(page, corps).click();
  await page.locator(".corps-tools .dissolve").click();
  await page.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
}

test("a corps that the server does not dissolve keeps its plans, and those who wait for another still join it", async ({ page }) => {
  test.setTimeout(120_000);
  page.setDefaultTimeout(15_000);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const [first, second, third] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
  const troops = await page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id).map((d) => d.id), third);

  await test.step("where it goes and what is set for it stay, at once and in the next tick", async () => {
    await card(page, first).click();
    await page.locator(".corps-tools .receive").click();
    await page.evaluate((id) => {
      const g = window.sandtable as unknown as { sendToArmy(cmd: unknown): void };
      g.sendToArmy({ case: "moveArmy", value: { armyId: id, destination: 72 } });
      g.sendToArmy({ case: "favorCorps", value: { armyId: id, on: true } });
    }, first);
    const before = { queue: [], running: false, destination: 72, receives: true, favored: true, shown: true };
    await expect.poll(() => plan(page, first)).toEqual(before);
    await fill(page, second, LIMIT);
    await dissolve(page, first);
    await expect(refused(page)).toBeVisible();
    expect(await plan(page, first)).toEqual(before);
    await expect(card(page, first)).toBeVisible();
    await page.screenshot({ path: "test-results/screens/dissolve-refused.png" });
    await advance(page);
    expect(await plan(page, first)).toEqual(before);
  });

  await test.step("the divisions sent to a new corps join it, though the dissolution after it is refused", async () => {
    await fill(page, second, LIMIT - 1);
    await sendTo(page, [troops[0]], 4);
    await sendTo(page, [troops[1]], 4);
    await dissolve(page, first);
    await expect(refused(page).last()).toBeVisible();
    await advance(page, 4);
    const [founder, joined] = await corpsOf(page, troops.slice(0, 2));
    expect(founder).not.toBe(third);
    expect(joined).toBe(founder);
    expect((await plan(page, first)).destination).toBe(72);
  });

  await test.step("and once it is taken, the corps and its plans are gone", async () => {
    await dissolve(page, first);
    await advance(page);
    expect(await page.evaluate((id) => window.sandtable.store.army(id), first)).toBeUndefined();
    await sendTo(page, [troops[2]], 1);
    await advance(page);
    expect(await corpsOf(page, [troops[2]])).toEqual([first]);
    expect(await plan(page, first)).toEqual({ queue: [], running: false, destination: undefined, receives: false, favored: false, shown: true });
  });
});
