// Three and more friends lead one nation (docs/party-plan.md section 8.3): one commands, names another to deal things out, and the
// match goes on when one of them is lost. On North Africa on 8199. Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { arrive, join, resume } from "./army-match";
import { letIn } from "./friend";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match on its own server");
test.setTimeout(300_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/crew-${name}.png` });
const open = async (browser: Browser) => (await browser.newContext({ baseURL: url(8199), viewport: { width: 1280, height: 760 } })).newPage();
const toast = (page: Page, text: string) => page.locator(".toast:not(.gone)", { hasText: text });
const row = (page: Page, text: string) => page.locator(".mapwrap > .party-rows .party-row", { hasText: text });
const chip = (page: Page) => page.locator(".topbar button.player.many");
const person = (page: Page, seat: number) => page.locator(`.crew-person[data-seat="${seat}"]`);
const button = (page: Page, seat: number, name: string) => person(page, seat).getByRole("button", { name, exact: true });
const ticks = async (page: Page, more = 5) => {
  const at = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + more);
};
const paused = (page: Page) => page.evaluate(() => window.sandtable.store.status!.paused);
/** The corps that each of them has, by seat. */
const shares = (page: Page) => page.evaluate(() => {
  const { charge } = window.sandtable.store;
  return charge && Object.fromEntries(charge.seats.map((p) => [p.seat, charge.allOf(p.seat).corps.length]));
});

/** How the top bar stands at the usual widths: its height, and whether anything hangs over its edge. */
async function bar(page: Page) {
  const seen = [];
  for (const width of [1024, 1280, 1366, 1440, 1536, 1600, 1920]) {
    await page.setViewportSize({ width, height: 760 });
    seen.push(await page.evaluate(async () => {
      for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
      const all = document.querySelector<HTMLElement>(".topbar")!;
      const over = [...all.querySelectorAll("*")].filter((e) => e.getBoundingClientRect().right > innerWidth + 0.5).length;
      return { width: innerWidth, high: all.offsetHeight, over };
    }));
  }
  await page.setViewportSize({ width: 1280, height: 760 });
  return seen;
}

test("three lead one nation: one commands, one deals out, and who is lost stops nothing", async ({ browser }) => {
  const [a, b, c] = [await open(browser), await open(browser), await open(browser)];
  const broken: string[] = [];
  for (const page of [a, b, c]) page.on("pageerror", (e) => broken.push(e.message));
  const come = async (page: Page, name: string) => {
    await arrive(page);
    await page.getByLabel("이름").fill(name);
    await page.locator('.faction[data-key="france"]').click();
    await page.getByRole("button", { name: "함께 맡기", exact: true }).click();
  };
  const accept = (page: Page) => page.locator(".party-row:visible").getByRole("button", { name: "함께 맡기", exact: true });
  let two: Awaited<ReturnType<typeof bar>>;

  await test.step("the third is let in to a match that two play, and the top bar counts them", async () => {
    await join(a, "민수", "france");
    await come(b, "수진");
    await accept(a).click();
    await expect(a.locator(".lobby-share")).toBeVisible();
    await a.getByRole("button", { name: "시작", exact: true }).click();
    await expect(a.locator(".lobby")).toBeHidden();
    if (await paused(a)) await resume(a);
    await expect(a.locator(".topbar .player")).toContainText(["민수호스트 · 수진"]);
    await expect(chip(a), "two are named as ever").toHaveCount(0);
    const named = await a.locator(".topbar .player.self").evaluate((e) => [e.tagName, e.className, e.textContent, [...e.children].map((c) => `${c.tagName} ${c.className}`)]);
    expect(named).toEqual(["SPAN", "player self", "민수호스트 · 수진", ["SPAN swatch", "SPAN tag"]]);
    two = await bar(a);
    await come(c, "영희");
    await accept(a).click();
    await c.waitForFunction(() => window.sandtable?.store.joined);
    for (const page of [a, b, c]) await expect(chip(page)).toHaveText("프랑스 3명");
    await expect(row(a, "맡은 군단이 없습니다")).toHaveText(/^수진, 영희가 맡은 군단이 없습니다/);
  });

  await test.step("the one who commands names who deals things out", async () => {
    await chip(a).click();
    await expect(person(a, 1).locator("h3")).toContainText("총사령관");
    await shot(a, "window");
    await button(a, 2, "인사참모로 임명").click();
    await expect(toast(b, "민수가 나를 인사참모로 임명했습니다")).toBeVisible();
    await expect(toast(c, "수진이 인사참모가 됐습니다")).toBeVisible();
    await expect(person(a, 2).locator("h3")).toContainText("인사참모");
    await expect(button(a, 2, "인사참모 해임")).toBeVisible();
    await expect(person(a, 2).locator("select:enabled"), "they have nothing").toHaveCount(0);
    await expect(row(a, "맡은 군단이 없습니다"), "it is the other's to deal out now").toHaveCount(0);
    await shot(a, "named");
  });

  await test.step("that one gives a corps of the commander to the third, who can order it", async () => {
    await chip(b).click();
    await person(b, 1).locator(".crew-thing").first().locator("select").selectOption({ label: "영희" });
    await expect.poll(() => shares(b)).toMatchObject({ 2: 0, 3: 1 });
    await expect(person(b, 3).locator(".crew-thing")).toHaveCount(1);
    await expect(toast(a, "영희에게 맡겼습니다")).toContainText("수진이 내");
    await expect(toast(c, "나에게 맡겼습니다")).toContainText("수진이 민수의");
    await expect(c.locator(".army-holder")).toHaveCount(3);
    await person(b, 1).locator(".crew-thing").first().locator("select").selectOption({ label: "수진 (나)" });
    await expect.poll(() => shares(b)).toMatchObject({ 2: 1, 3: 1 });
    await shot(b, "dealt");
  });

  await test.step("the third is lost: the match goes on, all hear what stands, and one press takes it", async () => {
    await c.goto("about:blank");
    await expect(row(b, "영희의 연결이 끊겼습니다")).toContainText("누가 이어받을 때까지 지휘 없이 남습니다");
    await expect(toast(a, "영희의 연결이 끊겼습니다")).toContainText("누가 이어받을 때까지", { timeout: 10_000 });
    await expect(chip(a)).toHaveText("프랑스 3명자리 비움 1");
    await ticks(a);
    expect(await paused(a)).toBe(false);
    await shot(a, "lost-commander");
    await shot(b, "lost-dealer");
    await row(b, "영희의 연결이 끊겼습니다").getByRole("button").click();
    await expect.poll(() => shares(b)).toMatchObject({ 2: 2, 3: 0 });
    await expect(row(b, "영희의 연결이 끊겼습니다")).toHaveCount(0);
    await c.goto("/");
    await c.waitForFunction(() => window.sandtable?.store.joined);
    await expect(toast(c, "자리를 비운 동안 수진이")).toBeVisible();
    await expect(chip(c)).toHaveText("프랑스 3명");
  });

  await test.step("who does not come back is removed, and then two wait for each other again", async () => {
    await c.goto("about:blank");
    await expect(button(b, 3, "내보내기")).toBeVisible();
    await expect(button(a, 3, "내보내기"), "the commander has named another for that").toBeHidden();
    await button(b, 3, "내보내기").click();
    await expect(b.locator(".confirm")).toContainText("영희는 다시 들어오려면 함께 맡기를 청해야 합니다.");
    await shot(b, "remove");
    await b.locator(".confirm").getByRole("button", { name: "내보내기" }).click();
    await expect(person(b, 3)).toHaveCount(0);
    await expect(chip(a), "the office can be taken back still").toHaveText("프랑스 2명");
    expect(await paused(a)).toBe(false);
    await c.goto("/");
    await expect(c.locator(".banner.asking"), "they ask anew, and which of the two answers is not theirs to know").toContainText("그 나라의 사람이 받아 주기를 기다립니다");
    await expect(row(b, "영희가 프랑스를 함께 맡고 싶어 합니다")).toBeVisible();
    await expect(c.locator(".banner.asking")).toBeVisible();
    await shot(c, "removed");
    await row(b, "영희가").getByRole("button", { name: "거절" }).click();
    await expect(c.locator(".join-message")).not.toBeEmpty();
    await button(a, 2, "인사참모 해임").click();
    await expect(toast(b, "민수가 나를 인사참모에서 해임했습니다")).toBeVisible();
    await expect(chip(a)).toHaveCount(0);
    await b.goto("about:blank");
    await expect(a.locator(".standstill")).toContainText("수진(프랑스)의 연결이 끊겨 판을 멈췄습니다", { timeout: 15_000 });
    await shot(a, "two-again");
    await b.goto("/");
    await b.waitForFunction(() => window.sandtable?.store.joined);
  });

  await test.step("with five the top bar is no higher than with two, and the window lies on no row", async () => {
    await letIn(a, url(8199), "france", ["하늘", "바다", "구름"]);
    await expect(chip(a)).toHaveText("프랑스 5명");
    const five = await bar(a);
    expect(five.every((at, i) => at.high <= two[i].high && !at.over), JSON.stringify([two, five])).toBe(true);
    if (await a.locator(".crew").isHidden()) await chip(a).click();
    for (const width of [1024, 1280, 1920]) {
      for (const mode of ["정치", "경제"]) {
        await a.setViewportSize({ width, height: 760 });
        await a.getByRole("button", { name: mode, exact: true }).click();
        const under = await a.evaluate(() => {
          const box = (of: string) => document.querySelector(of)!.getBoundingClientRect();
          const [own, rows] = [box(".crew"), box(".mapwrap > .party-rows")];
          return rows.height > 0 && own.left < rows.right && rows.left < own.right && own.top < rows.bottom && rows.top < own.bottom;
        });
        expect(under, `${width} ${mode}`).toBe(false);
        await shot(a, `five-${width}-${mode}`);
      }
    }
  });
  expect(broken).toEqual([]);
  for (const page of [a, b, c]) await page.context().close();
});
