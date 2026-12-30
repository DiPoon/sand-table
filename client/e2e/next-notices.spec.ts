// What the player was told in one match is not remembered in the next one that the host opens, on the symmetric map against an
// opponent. The capital falls in the view of the page only.

import { expect, type Page, test } from "@playwright/test";
import { join } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match against an opponent on its own server");
test.use({ baseURL: url(8174), viewport: { width: 1280, height: 800 } });

const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
const go = async (page: Page) => {
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await ruin(page, 1000);
  // This map has no such rule: the page takes it that whoever is left with less than a fifth of its factories surrenders.
  await page.evaluate(() => void ((window.sandtable.store.static as { surrenderBelow: number }).surrenderBelow = 200));
  await page.locator(".speed", { hasText: "5" }).click();
};
/** The hub of the highest level goes to the other nation, just as the page looks at what is new: the next tick may bring it back. */
const fall = (page: Page) => page.evaluate(() => {
  const { store, watch } = window.sandtable as unknown as { store: typeof window.sandtable.store; watch: { observe(s: unknown): unknown } };
  const observe = watch.observe.bind(watch);
  watch.observe = (s) => {
    watch.observe = observe;
    const mine = store.provinces.map((p, id) => ({ ...p, id })).filter((p) => p.own);
    const { id } = mine.reduce((a, b) => (b.hub > a.hub ? b : a));
    store.provinces[id] = { ...store.provinces[id], controller: store.static!.factions.find((f) => f.id !== store.factionId)!.id, own: undefined };
    return observe(s);
  };
});
/** Its first fleet is worn out, as the staff would say. */
const wornOut = (page: Page) => page.evaluate(() => {
  const g = window.sandtable as unknown as { fleetWatch: object; tellWatches(): void };
  const watch = g.fleetWatch;
  g.fleetWatch = { observe: () => [{ text: "1함대가 지쳐서 지키기를 멈췄습니다", kind: "spent", fleet: 1, sea: 0 }] };
  g.tellWatches();
  g.fleetWatch = watch;
});
/** What it has is so much of what it started with, in permille: each tick brings the factories themselves back. */
const ruin = (page: Page, share: number) => page.evaluate((share) => {
  const { store } = window.sandtable;
  const levels = store.provinces.reduce((n, p) => n + (p.controller === store.factionId ? p.factory : 0), 0);
  (store.static!.faction(store.factionId)!.start as { factoryLevels: number }).factoryLevels = Math.round((1000 * levels) / share);
}, share);

test("the next match starts with nothing told", async ({ page }) => {
  await page.goto("/");
  await join(page, "alice", (await page.locator(".faction").first().getAttribute("data-key"))!);
  const lines = page.locator(".notice-log li");
  const great = lines.filter({ hasText: /보급 허브 빼앗김$/ }).and(page.locator(".great"));
  const brink = lines.filter({ hasText: "생산 시설이 처음의" });
  const worn = lines.filter({ hasText: "지키기를 멈췄습니다" });
  const folded = page.locator(".toasts .folded");
  await go(page);
  await page.waitForFunction(() => window.sandtable.store.tick > 60);
  await fall(page);
  const lost = await tick(page);
  await expect(great).toHaveCount(1);
  await wornOut(page);
  await expect(worn).toHaveText(/멈췄습니다$/);
  await ruin(page, 500);
  await expect(brink).toHaveCount(1);
  await page.evaluate(() => {
    const g = window.sandtable as unknown as { announce(text: string, kind: string, ms: number): void };
    for (let i = 1; i <= 9; i++) g.announce(`소식 ${i}`, "info", 600_000);
  });
  await expect(folded).toBeVisible();

  await page.locator(".surrender").click();
  await page.getByRole("button", { name: "항복합니다" }).click();
  await page.locator(".result .primary").click();
  await expect(page.locator(".toast", { hasText: "새 판이 열렸습니다" })).toHaveCount(1);
  await expect(folded).toBeHidden(); // though those of the last match are still up
  await expect(page.locator(".toast:not(.gone)")).toHaveCount(3);
  await go(page);
  // As late in it as it was in the last one: that loss is not one of a moment ago.
  await page.waitForFunction((t) => window.sandtable.store.tick > t, lost);
  await expect(great).toHaveCount(0);
  await expect(brink).toHaveCount(0);
  await fall(page);
  expect(await tick(page)).toBeLessThan(lost + 240);
  await expect(great).toHaveCount(1);
  await wornOut(page);
  await expect(worn).toHaveText(/멈췄습니다$/); // the first time in this one
  await ruin(page, 500);
  await expect(brink).toHaveCount(1);
});
