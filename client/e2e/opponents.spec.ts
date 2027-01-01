// Nations that nobody takes are led by opponents (issue #46, piece E; docs/opponents.md): on the
// map of Europe the host sees in the lobby which ones, the neighbours come to the border and cross
// it while nothing is pressed, the match stands still without a person, and nobody else gets into
// a nation an opponent leads. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { join, redrawn, resume, run } from "./army-match";
import { url } from "./ports";

const at = (port: number) => process.env.SANDTABLE_URL ?? url(port);

async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/opponents-${name}.png` });
}

type MatchInfo = { phase: string; tick: number; factions: { key: string; taken: boolean; opponent?: boolean }[] };

async function match(page: Page): Promise<MatchInfo> {
  return (await page.request.get("/api/match?id=default")).json();
}

/** Where the divisions of the others stood that were in sight, by their number. */
const others = `Object.fromEntries(s.divisions.filter((d) => d.faction !== s.factionId).map((d) => [d.id, d.province]))`;

test.describe("on the map of Europe", () => {
  test.use({ baseURL: at(8120), viewport: { width: 1280, height: 760 } });

  test("the neighbours come to the border and cross it, and the match waits for its person", async ({ page, context }) => {
    test.setTimeout(420_000);
    await join(page, "alice", "poland");
    const rows = page.locator(".lobby li.opponent");
    await expect(rows).toHaveCount(9);
    await expect(rows.filter({ hasText: "독일" }).locator(".tag")).toHaveText("컴퓨터");
    await shot(page, "lobby");
    const fill = page.getByRole("checkbox", { name: "빈 나라는 컴퓨터가 맡는다" });
    await expect(fill).toBeChecked();
    await fill.click();
    await expect(rows).toHaveCount(0);
    await fill.click();
    await expect(rows).toHaveCount(9);

    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
    await page.locator(".speed", { hasText: "5" }).click();
    await expect(page.locator(".player.opponents")).toHaveText("컴퓨터 9");
    // The list of nations, opened while the match runs.
    await page.locator(".standing").click();
    await expect(page.locator(".nations li .tag")).toHaveCount(9);
    await expect(page.locator('.nations li[data-key="poland"] .tag')).toHaveCount(0);
    await shot(page, "nations");
    await page.getByRole("button", { name: "닫기" }).click();

    const held = await page.evaluate(() => window.sandtable.store.provinces.filter((p) => p.controller === window.sandtable.store.factionId).length);
    const first = (await run(page, 1, "true", others)).caught as Record<string, number>;
    const later = (await run(page, 60, `s.tick % 60 === 0`, others)).caught as Record<string, number>;
    expect(Object.keys(first).length).toBeGreaterThan(0);
    const moved = Object.entries(first).filter(([id, at]) => later[id] !== at);
    expect(moved.length, "no division in sight has moved").toBeGreaterThan(0);

    // Nothing is pressed: the land goes to those who attack.
    const lost = await run(page, 3000, `s.provinces.filter((p) => p.controller === s.factionId).length <= ${held - 3}`);
    expect(lost.ok, "nobody crossed the border").toBe(true);
    await shot(page, "invaded");

    // A nation an opponent leads cannot be taken.
    const other = await context.newPage();
    await other.goto("/");
    const germany = other.locator('.faction[data-key="germany"]');
    await expect(germany).toBeDisabled();
    await expect(germany.locator(".faction-state")).toHaveText("컴퓨터가 맡음");
    await shot2(other, "join");
    await other.close();

    // Without its person the match stands still, and goes on where it was.
    await resume(page);
    await page.waitForFunction(() => !window.sandtable.store.status!.paused);
    await page.goto("about:blank");
    await expect.poll(async () => (await match(page)).factions.find((f) => f.key === "poland")!.taken).toBe(false);
    // It waits a moment for them to come back. Half a second is ten ticks at this speed.
    let tick = -1;
    await expect.poll(async () => {
      const before = tick;
      ({ tick } = await match(page));
      return tick === before;
    }, { intervals: [500], timeout: 15_000 }).toBe(true);
    await page.goto("/"); // the same tab goes back in by itself
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await expect(page.locator(".player.opponents")).toHaveText("컴퓨터 9");
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "true");
    const on = await run(page, 400, `s.tick >= ${tick + 5}`);
    expect(on.ok).toBe(true);
  });
});

/** The join screen has no match to wait for. */
async function shot2(page: Page, name: string) {
  await page.waitForFunction(() => document.querySelector(".join-atlas canvas"));
  await page.screenshot({ path: `test-results/screens/opponents-${name}.png` });
}

test.describe("on the symmetric map", () => {
  test.use({ baseURL: at(8121) });

  test("turned off in the lobby, the nation stays free for someone who comes later", async ({ page, context }) => {
    await join(page, "alice", "fuzaldhas");
    const fill = page.getByRole("checkbox", { name: "빈 나라는 컴퓨터가 맡는다" });
    await expect(page.locator(".lobby li.opponent")).toHaveCount(1);
    await fill.click();
    await expect(fill).not.toBeChecked();
    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
    await expect(page.locator(".player.opponents")).toHaveCount(0);
    const other = await context.newPage();
    await join(other, "bob", "madrost");
    await expect(page.locator(".player")).toHaveCount(2);
    // The choice is the host's, and over once the match has started.
    expect((await match(page)).factions.some((f) => f.opponent)).toBe(false);
  });
});
