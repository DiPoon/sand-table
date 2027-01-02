// Looking for an opponent: two who press it play each other at once, and the computer comes when nobody does
// (docs/protocol.md §6, issue #340). Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match on its own server");

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/versus-${name}.png` });
/** A player who has given a name here before, and has never been through the guide. */
const open = async (browser: Browser, baseURL: string, name: string) => {
  const page = await (await browser.newContext({ baseURL, viewport: { width: 1280, height: 720 } })).newPage();
  await page.addInitScript((name) => {
    if (localStorage.getItem("sandtable.name")) return;
    localStorage.setItem("sandtable.name", name);
    localStorage.removeItem("sandtable.guide");
  }, name);
  await page.goto("/");
  return page;
};
const way = (page: Page, name: string) => page.locator(".join-way", { hasText: name });
const match = (page: Page) => page.evaluate(() => {
  const { status, static: st } = window.sandtable.store;
  return { map: status!.scenario, phase: status!.phase, paused: status!.paused, players: status!.players.length, opponents: status!.opponents.length, limit: status!.timeLimit, nations: st!.factions.map((f) => f.name) };
});
const running = (page: Page) => page.waitForFunction(() => window.sandtable?.store.joined && window.sandtable.store.status!.phase === 2);
/** Has the page take itself for one in another tab, or no longer. */
const hide = (page: Page, hidden: boolean) => page.evaluate((hidden) => {
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  document.dispatchEvent(new Event("visibilitychange"));
}, hidden);

test("two who look for an opponent play each other at once", async ({ browser }) => {
  const a = await open(browser, url(8195), "민수");
  await test.step("one press, and it can be given up", async () => {
    await way(a, "대전 시작").click();
    await expect(a.locator(".search")).toBeVisible();
    await expect(a.locator(".search-left")).toHaveText(/^다른 사람이 대전 시작을 누르면 바로 시작합니다\. \d+초 안에 없으면 컴퓨터와 시작합니다\.$/);
    await expect(a.locator(".lobby")).toBeHidden();
    await shot(a, "looking");
    await expect(a.getByRole("button", { name: "바로 컴퓨터와 시작" })).toBeEnabled();
    expect(await a.evaluate(() => {
      const { search, store } = window.sandtable as unknown as { search: { update(of: object): void }; store: { status: object } };
      const off = (joined: boolean) => {
        search.update({ status: store.status, joined });
        return document.querySelector(".search .primary")!.matches(":disabled");
      };
      return [off(false), off(true)];
    }), "a press before the match has come would be lost").toEqual([true, false]);
    const left = async () => Number((await a.locator(".search-left").textContent())!.match(/(\d+)초/)![1]);
    const first = await left();
    await expect.poll(left, "it counts").toBeLessThan(first - 1);
    await a.getByRole("button", { name: "그만두기" }).click();
    await expect(way(a, "커스텀 플레이")).toBeEnabled();
    await expect(a.locator(".join-status")).toHaveText("북아프리카 · 나라 2곳");
  });

  const b = await open(browser, url(8195), "영희");
  const c = await open(browser, url(8195), "철수");
  await way(c, "커스텀 플레이").click();
  const asked: string[] = [];
  c.on("request", (r) => asked.push(r.url()));

  await test.step("whoever else is here sees that somebody looks, not who", async () => {
    await way(a, "대전 시작").click();
    await expect(a.locator(".search")).toBeVisible();
    for (const page of [b, c]) {
      await expect(page.locator(".join-status")).toHaveText("상대를 찾는 사람이 있습니다. 대전 시작을 누르면 바로 겨룹니다.");
      await expect(way(page, "대전 시작"), "also to one who was picking").toBeVisible();
      await expect(way(page, "대전 시작")).toBeEnabled();
      await expect(way(page, "커스텀 플레이")).toBeDisabled();
      await expect(way(page, "튜토리얼")).toBeDisabled();
      await expect(page.locator(".join-full")).toBeHidden();
    }
    await expect(b.locator(".join")).not.toContainText("민수");
    await shot(b, "sought");
  });

  await test.step("a reload goes on looking", async () => {
    await a.reload();
    await expect(a.locator(".search")).toBeVisible();
    await expect.poll(() => a.evaluate(() => window.sandtable.store.status!.players.length)).toBe(1);
  });

  await expect.poll(() => asked.filter((u) => u.includes("/api/match")).length, "asked while somebody looked").toBeGreaterThan(2);
  expect(asked.filter((u) => u.includes("waiting=1")), "nobody waits for a seat here").toEqual([]);

  await test.step("both are in the match, and know who the other one is", async () => {
    await hide(a, true);
    await way(b, "대전 시작").click();
    for (const page of [a, b]) await running(page);
    await expect(a).toHaveTitle("상대를 찾았습니다!");
    await hide(a, false);
    await expect(a).toHaveTitle("sandtable");
    await expect(b).toHaveTitle("sandtable");
    await expect(a.locator(".toast", { hasText: "상대를 찾았습니다" })).toHaveText("상대를 찾았습니다: 영희(마드로스트 연방)");
    await expect(b.locator(".toast", { hasText: "상대를 찾았습니다" })).toHaveText("상대를 찾았습니다: 민수(푸잘다스 동맹)");
    for (const page of [a, b]) {
      expect(await match(page)).toMatchObject({ map: "duel", paused: false, players: 2, opponents: 0, limit: 1200, nations: ["푸잘다스 동맹", "마드로스트 연방"] });
      await expect(page.locator(".search")).toBeHidden();
      await expect(page.locator(".lobby")).toBeHidden();
      await expect(page.locator(".guide")).toBeHidden();
      expect(await page.evaluate(() => window.sandtable.store.armies.filter((a) => !a.field).map((a) => a.name))).toEqual(["제1군단", "제2군단", "제3군단"]);
    }
    await shot(b, "found");
  });
  for (const page of [a, b, c]) await page.context().close();
});

test("the computer comes when nobody does, or when it is asked for", async ({ browser }) => {
  const a = await open(browser, url(8196), "민수");
  await way(a, "대전 시작").click();
  await expect(a.locator(".search")).toBeVisible();
  await running(a);
  await expect(a.locator(".toast", { hasText: "컴퓨터와 시작합니다" })).toHaveText("상대를 찾지 못해 컴퓨터와 시작합니다.");
  expect(await match(a)).toMatchObject({ map: "duel", paused: false, players: 1, opponents: 1, limit: 1200 });
  await expect(a.locator(".search")).toBeHidden();
  await shot(a, "computer");

  await a.getByRole("button", { name: "나가기" }).click();
  await a.getByRole("button", { name: "그만두고 처음으로" }).click();
  await a.locator(".confirm").getByRole("button", { name: "그만두고 처음으로" }).click();
  await way(a, "대전 시작").click();
  await a.getByRole("button", { name: "바로 컴퓨터와 시작" }).click();
  await running(a);
  expect(await match(a)).toMatchObject({ map: "duel", players: 1, opponents: 1 });
  await expect(a.locator(".toast", { hasText: "상대를 찾지 못해" }), "it was not waited for").toHaveCount(0);
  await a.context().close();
});
