// Two friends lead one nation together (issue #343, docs/party-plan.md section 8.1): one asks to be let in, the corps are dealt
// out in the lobby and handed over in the match, and what one leads the other sees but does not order. On North Africa.
// Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { MissionKind } from "../src/gen/sandtable/v1/staff_pb";
import { arrive, clickCell, focus, join, redrawn } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match on its own server");
test.setTimeout(180_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/party-${name}.png` });
const toast = (page: Page, text: string | RegExp) => page.locator(".toast:not(.gone)", { hasText: text });
const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
const runs = async (page: Page, ticks = 3) => {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + ticks);
};
const missions = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)!.queue.map((m) => m.kind), corps);
const open = async (browser: Browser) => (await browser.newContext({ baseURL: url(8194), viewport: { width: 1280, height: 760 } })).newPage();
/** The division of a corps to click on, where no other stands. */
const alone = (page: Page, corps: number) => page.evaluate((id) => {
  const { divisions } = window.sandtable.store;
  return divisions.find((d) => d.army === id && divisions.every((o) => o.province !== d.province || o.army === id))!.province;
}, corps);

test("two lead one nation, from the first page to coming back", async ({ browser }) => {
  const a = await open(browser);
  const b = await open(browser);
  await join(a, "민수", "france");

  await test.step("the second one asks, and is told whom they wait for", async () => {
    await arrive(b);
    const nation = b.locator('.faction[data-key="france"]');
    await expect(nation.locator(".faction-people")).toHaveText("민수");
    await expect(nation.locator(".faction-state")).toHaveText("함께 맡기");
    await b.getByLabel("이름").fill("영희");
    await nation.click();
    await shot(b, "ask");
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await expect(b.locator(".banner.asking")).toContainText("민수가 받아 주기를 기다립니다");
    await expect(a.locator(".lobby .party-row")).toContainText("영희가 프랑스를 함께 맡고 싶어 합니다");
    await shot(a, "asked");
    await shot(b, "waiting");
  });

  await test.step("turned down, they may pick again", async () => {
    await a.getByRole("button", { name: "거절" }).click();
    await expect(b.locator(".join-message")).not.toBeEmpty();
    await expect(a.locator(".lobby .party-row")).toHaveCount(0);
    await b.locator('.faction[data-key="france"]').click();
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await a.getByRole("button", { name: "함께 맡기", exact: true }).click();
  });

  await test.step("the corps are dealt out in the lobby, by the one who has them", async () => {
    await expect(b.locator(".banner.asking")).toBeHidden();
    await expect(b.locator(".lobby-players li", { hasText: "프랑스" })).toHaveCount(2);
    await expect(a.locator(".share-row")).toHaveCount(5);
    await expect(b.locator(".share-row select").first()).toBeDisabled();
    for (const n of [2, 3]) await a.locator(".share-row").nth(n).locator("select").selectOption({ label: "영희" });
    for (const page of [a, b]) {
      for (const n of [2, 3]) await expect(page.locator(".share-row").nth(n).locator("option:checked")).toContainText("영희");
      await expect(page.locator(".share-row").nth(0).locator("option:checked")).toContainText("민수");
    }
    await shot(a, "deal");
    await shot(b, "dealt");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await runs(b);
  });

  await test.step("each has their own corps, and sees whose the others are", async () => {
    await expect(a.locator(".army-holder")).toHaveText(["영희", "영희"]);
    await expect(b.locator(".army-holder")).toHaveText(["민수", "민수"]);
    await card(b, 3).click();
    await shot(b, "own-corps");
  });

  await test.step("an order to the corps of the other moves nothing, and says whose it is", async () => {
    const at = await alone(b, 1);
    await focus(b, at);
    await redrawn(b);
    await clickCell(b, at);
    await clickCell(b, at, "right");
    await expect(toast(b, "민수가 맡은")).toHaveCount(1);
    await shot(b, "not-yours");
  });

  await test.step("who does not build reads who does, and has nothing to press there", async () => {
    await b.getByRole("button", { name: "경제", exact: true }).click();
    await expect(b.locator(".works-others")).toContainText("민수가 맡고 있습니다");
    await expect(b.locator(".works button:visible")).toHaveCount(0);
    await expect(a.locator(".works-others:visible")).toHaveCount(0);
    await shot(b, "economy");
    await b.getByRole("button", { name: "정치", exact: true }).click();
  });

  await test.step("a list that is open stays open while the match runs, and hands over a corps with what it is at", async () => {
    await card(a, 2).click();
    const border = await a.evaluate(() => {
      const { store } = window.sandtable;
      const { neighbours } = store.static!;
      return store.provinces.findIndex((p, at) => p.controller === store.factionId
        && neighbours[at].some((n) => ![0, store.factionId].includes(store.provinces[n].controller)));
    });
    await focus(a, border);
    await redrawn(a);
    await a.keyboard.press("f");
    await clickCell(a, border);
    await expect.poll(() => missions(a, 2)).toEqual([MissionKind.FRONT]);
    await a.keyboard.press("Escape");
    await card(a, 2).click();
    const list = a.locator(".armybar .holder select");
    await list.focus();
    await list.evaluate((e) => ((e as unknown as { mark: boolean }).mark = true));
    await runs(a, 5);
    expect(await list.evaluate((e) => (e as unknown as { mark?: boolean }).mark === true && document.activeElement === e)).toBe(true);
    const before = await missions(a, 2);
    await list.selectOption({ label: "영희" });
    await expect(toast(b, "민수가 제2군단을 넘겼습니다")).toHaveCount(1);
    await expect(b.locator(".army-holder")).toHaveText(["민수"]);
    expect(await missions(b, 2)).toEqual(before);
    await shot(b, "handed");
    await shot(a, "gave");
  });

  await test.step("one is lost: the other takes over what they had, and goes on", async () => {
    await b.goto("about:blank");
    const row = a.locator(".party-row", { hasText: "영희가 자리를 비웠습니다" });
    await expect(row).toBeVisible();
    await expect(a.locator(".standstill")).toBeVisible();
    await shot(a, "lost");
    await row.getByRole("button", { name: "영희의 군단 이어받기" }).click();
    await expect(a.locator(".army-holder")).toHaveCount(0);
    await expect(row).toHaveCount(0);
  });

  await test.step("they come back to their seat, and read what became of it", async () => {
    await b.goto("/");
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await expect(toast(b, "자리를 비운 동안 민수가 군단 3개를 이어받았습니다")).toHaveCount(1);
    await expect(b.locator(".party-row")).toContainText("맡은 군단이 없습니다. 민수가");
    await expect(a.locator(".party-row")).toContainText("영희가 맡은 군단이 없습니다");
    await shot(b, "back");
    await shot(a, "idle");
  });
  await a.context().close();
  await b.context().close();
});
