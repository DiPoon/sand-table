// Two friends in one match, each in a browser of their own (issues #324, #325, #326): what one does to the match, the other is
// told, with their name and nation. And that one who plays alone hears nothing of all that.
// Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { join, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs fresh matches on its own servers");
test.setTimeout(120_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/together-${name}.png` });
const stopped = (page: Page) => page.locator(".banner.stopped");
const toast = (page: Page, text: string | RegExp) => page.locator(".toast:not(.gone)", { hasText: text });
const paused = (page: Page, yes: boolean) => expect(page.locator(".pause")).toHaveAttribute("data-paused", String(yes));
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
/** The match runs on for some ticks. */
const runs = async (page: Page, ticks = 3) => {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + ticks);
};

/** 민수, who came first and is the host, and 영희, in browsers that share nothing. */
async function friends(browser: Browser) {
  const open = async () => (await browser.newContext({ baseURL: url(8184), viewport: { width: 1280, height: 760 } })).newPage();
  const [a, b] = [await open(), await open()];
  return { a, b, close: () => Promise.all([a, b].map((page) => page.context().close())) };
}

/** Both are in the lobby of a match that has not begun, 민수 as the host. */
async function gather(a: Page, b: Page) {
  await join(a, "민수", "fuzaldhas");
  await join(b, "영희", "madrost");
  await expect(a.locator(".lobby button.primary")).toBeVisible();
}

const start = async (host: Page) => {
  await host.locator(".lobby button.primary").click();
  await expect(host.locator(".lobby")).toBeHidden();
};

test("two friends see what the other one does to the match", async ({ browser }) => {
  const { a, b, close } = await friends(browser);
  await gather(a, b);
  const [minsu, younghee] = await a.evaluate(() => {
    const { status, static: st } = window.sandtable.store;
    return status!.players.map((p) => `${p.name}(${st!.faction(p.factionId)!.name})`);
  });

  await test.step("a speed of the lobby is no news", async () => {
    await a.locator(".speed", { hasText: "1" }).click();
    await expect(b.locator(".speed.active")).toHaveText("1");
    await start(a);
    await runs(b);
    await expect(toast(b, "배속을")).toHaveCount(0);
  });

  await test.step("one pauses: the other reads who did, as long as it stands still, and may let it go on", async () => {
    await b.keyboard.press("Space");
    await paused(a, true);
    await expect(stopped(a)).toContainText(`${younghee}가 판을 멈췄습니다.`);
    await expect(stopped(b)).toBeHidden();
    await shot(a, "1-paused");
    await a.waitForTimeout(6000); // longer than any notice is up
    await expect(stopped(a)).toBeVisible();
    await stopped(a).getByRole("button", { name: "재개" }).click();
    await paused(b, false);
    await expect(stopped(a)).toBeHidden();
    await expect(toast(b, `${minsu}가 판을 다시 흐르게 했습니다`)).toBeVisible();
    await expect(toast(a, "흐르게 했습니다")).toHaveCount(0);
    await shot(b, "2-resumed");
  });

  await test.step("one joins again while it stands still: it is still there to read, and nothing is news", async () => {
    await b.keyboard.press("Space");
    await settled(a);
    await a.reload();
    await a.waitForFunction(() => window.sandtable?.store.joined);
    await expect(stopped(a)).toContainText(`${younghee}가 판을 멈췄습니다.`);
    await b.reload();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await paused(b, true);
    await expect(stopped(b), "they paused it themselves").toBeHidden();
    await b.keyboard.press("Space");
    await paused(a, false);
    await expect(toast(a, `${younghee}가 판을 다시 흐르게 했습니다`)).toBeVisible();
  });

  await test.step("the host makes it faster: the other one is told, once for what comes quickly", async () => {
    const [host, guest] = await a.evaluate(() => window.sandtable.store.isHost) ? [a, b] : [b, a];
    const name = host === a ? minsu : younghee;
    for (const speed of ["2", "3", "4"]) await host.locator(".speed", { hasText: speed }).click();
    await expect(toast(guest, `${name}가 배속을 4로 바꿨습니다`)).toBeVisible();
    await expect(toast(guest, "배속을")).toHaveCount(1);
    await expect(toast(host, "배속을")).toHaveCount(0);
    await shot(guest, "3-speed");
  });

  await test.step("pausing in turn does not pile notices up, nor does a notice end a press", async () => {
    for (let i = 0; i < 4; i++) {
      for (const yes of [true, false]) {
        await b.keyboard.press("Space");
        for (const page of [a, b]) await paused(page, yes);
      }
    }
    await expect(toast(a, "흐르게 했습니다")).toHaveCount(1);
    const economy = a.locator('.mapmodes [data-mode="economy"]');
    const { x, y, width, height } = (await economy.boundingBox())!;
    await a.mouse.move(x + width / 2, y + height / 2);
    await a.mouse.down();
    await b.keyboard.press("Space");
    await expect(stopped(a)).toBeVisible();
    await paused(b, true);
    await b.keyboard.press("Space");
    await expect(toast(a, "흐르게 했습니다")).toHaveCount(1);
    await runs(a);
    await a.mouse.up();
    await expect(economy).toHaveClass(/active/);
  });
  await close();
});

test("one who plays alone is told nothing of it", async ({ browser }) => {
  const page = await (await browser.newContext({ baseURL: url(8185), viewport: { width: 1280, height: 760 } })).newPage();
  // Everything that was ever up, as a notice may be gone before it is looked for.
  await page.addInitScript(() => {
    const seen: string[] = [];
    Object.assign(window, { seen });
    new MutationObserver(() => {
      for (const t of document.querySelectorAll(".toast, .banner.stopped:not([hidden])")) if (!seen.includes(t.textContent!)) seen.push(t.textContent!);
    }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  });
  await join(page, "민수", "france");
  await start(page);
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await page.keyboard.press("Space");
  await runs(page);
  for (const yes of [true, false]) {
    await page.keyboard.press("Space");
    await paused(page, yes);
  }
  await page.locator(".speed", { hasText: "4" }).click();
  await runs(page, 10);
  await page.reload();
  await page.waitForFunction(() => window.sandtable?.store.joined);
  await runs(page);
  const seen = await page.evaluate(() => (window as unknown as { seen: string[] }).seen);
  expect(seen.filter((text) => /민수|판을|배속|연결|따라 하기/.test(text))).toEqual([]);
  await page.context().close();
});
