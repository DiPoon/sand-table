// Looking for an opponent: two who press it play each other at once, and the computer comes when nobody does
// (docs/protocol.md §6, issue #340). Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { arrive, seatButton } from "./army-match";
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
const way = (page: Page, name: string) => page.locator(".join-way").filter({ has: page.locator("strong", { hasText: name }) });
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

test("a token of another map leads to no wrong seat", async ({ browser }) => {
  const a = await open(browser, url(8197), "민수");
  const b = await open(browser, url(8197), "영희");
  const seat = (page: Page) => page.evaluate(() => {
    const { status, static: st, factionId } = window.sandtable.store;
    return { map: status!.scenario, nation: st!.faction(factionId)!.key, players: status!.players.length };
  });
  const free = () => expect.poll(async () => (await (await b.request.get(`${url(8197)}/api/match?id=default`)).json()).factions.every((f: { taken: boolean }) => !f.taken)).toBe(true);
  const italy = async () => {
    await arrive(a);
    await a.locator('.faction[data-key="italy"]').click();
    await seatButton(a).click();
    await expect(a.locator(".lobby")).toBeVisible();
    expect(await seat(a)).toEqual({ map: "north-africa", nation: "italy", players: 1 });
  };

  await test.step("one who comes back from the map before plays the one who looks", async () => {
    await italy();
    await a.goto("about:blank");
    await free();
    await way(b, "대전 시작").click();
    await expect(b.locator(".search")).toBeVisible();
    await a.goto("/");
    await expect(a.locator(".join-message")).toContainText("다시 고르세요");
    expect(await b.evaluate(() => window.sandtable.store.status!.players.length)).toBe(1);
    await way(a, "대전 시작").click();
    for (const page of [a, b]) await running(page);
    const [first, second] = [await seat(b), await seat(a)];
    expect([first.map, first.players, second.map, second.players]).toEqual(["duel", 2, "duel", 2]);
    expect(second.nation).not.toBe(first.nation);
  });

  await test.step("one who was away when the room went back to its own map sits where they pick", async () => {
    await b.locator(".surrender").click();
    await b.getByRole("button", { name: "항복합니다" }).click();
    for (const page of [a, b]) await page.waitForFunction(() => window.sandtable.store.status!.phase === 3);
    const leave = () => b.getByRole("button", { name: /^(나가기|처음 화면으로)$/ }).filter({ visible: true }).first().click();
    const result = a.locator(".result");
    await expect(result).toBeVisible();
    await a.goto("about:blank");
    await leave();
    await expect(b.locator(".join-status")).toContainText("대칭 지도");
    await a.goto("/");
    await expect(result, "the one who is back at once finds the result").toBeVisible();

    await b.locator('.faction[data-key="fuzaldhas"]').click();
    await seatButton(b).click();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await a.goto("about:blank");
    await leave();
    await expect(b.locator(".join-status")).toHaveText("북아프리카 · 나라 2곳", { timeout: 20_000 });
    await a.goto("/");
    await expect(a.locator(".join-message")).toHaveText("지도가 바뀌어 그 나라가 없습니다. 나라를 다시 고르세요.");
    await italy();
  });
  for (const page of [a, b]) await page.context().close();
});

test("two who look for an opponent play each other at once", async ({ browser }) => {
  const a = await open(browser, url(8197), "민수");
  await test.step("one press, and it can be given up", async () => {
    await expect(way(a, "대전 시작")).toContainText("처음이면 튜토리얼부터 하세요.");
    await way(a, "대전 시작").click();
    await expect(a.locator(".search")).toBeVisible();
    await expect(a.locator(".search-left")).toHaveText(/^다른 사람이 대전 시작을 누르면 바로 시작합니다\. \d+초 안에 없으면 컴퓨터와 시작합니다\.$/);
    await expect(a.locator(".search-what")).toHaveText("대칭 지도 · 10분");
    await expect(a.locator(".lobby")).toBeHidden();
    await shot(a, "looking");
    await expect(a.getByRole("button", { name: "바로 컴퓨터와 시작" })).toBeEnabled();
    expect(await a.evaluate(() => {
      const { search, store } = window.sandtable as unknown as { search: { update(of: object, lost: boolean): void }; store: { status: object } };
      const off = (joined: boolean) => {
        search.update({ status: store.status, joined }, false);
        return document.querySelector(".search .primary")!.matches(":disabled");
      };
      return [off(false), off(true)];
    }), "a press before the match has come would be lost").toEqual([true, false]);
    const left = async () => Number((await a.locator(".search-left").textContent())!.match(/(\d+)초/)![1]);
    const first = await left();
    await expect.poll(left, "it counts").toBeLessThan(first - 1);
    await test.step("nothing is counted or pressed while the connection is lost", async () => {
      await a.context().setOffline(true);
      await expect(a.locator(".search-left")).toHaveText("연결이 끊겼습니다. 다시 잇는 중입니다.", { timeout: 20_000 });
      await expect(a.getByRole("button", { name: "바로 컴퓨터와 시작" })).toBeDisabled();
      await shot(a, "lost");
      await a.context().setOffline(false);
    });
  });

  await test.step("one who was away for too long is told that it was given up", async () => {
    // Back in time it goes on, and else the title says so.
    const dropped = a.locator(".join-message", { hasText: "상대 찾기를 거두었습니다" });
    await expect(a.locator(".search .primary:enabled").or(dropped)).toBeVisible({ timeout: 20_000 });
    if (await dropped.isVisible()) await way(a, "대전 시작").click();
    await expect(a.getByRole("button", { name: "바로 컴퓨터와 시작" })).toBeEnabled({ timeout: 20_000 });
    await a.goto("about:blank");
    await expect.poll(async () => (await (await a.request.get(`${url(8197)}/api/match?id=default`)).json()).searching ?? false).toBe(false);
    await a.goto("/");
    await expect(a.locator(".join-message")).toHaveText("연결이 끊겨 상대 찾기를 거두었습니다.");
    await expect(way(a, "대전 시작"), "the tutorial is still to be done").toContainText("처음이면 튜토리얼부터 하세요.");
    await way(a, "대전 시작").click();
    await expect(a.locator(".search")).toBeVisible();
  });

  await test.step("one who gives it up is not told that somebody looks", async () => {
    await a.evaluate(() => {
      const told = ((window as unknown as { told: string[] }).told = [] as string[]);
      new MutationObserver(() => told.push(document.querySelector(".join-status")?.textContent ?? "")).observe(document.body, { childList: true, subtree: true, characterData: true });
    });
    // The first answer is from before the server has seen the player go.
    const before = await (await a.request.get(`${url(8197)}/api/match?id=default`)).json();
    expect(before.searching).toBe(true);
    let stale = 0;
    await a.route("**/api/match?*", (route) => (stale++ ? route.continue() : route.fulfill({ json: before })));
    await a.getByRole("button", { name: "그만두기" }).click();
    await expect(way(a, "커스텀 플레이")).toBeEnabled();
    await expect(a.locator(".join-status")).toHaveText("북아프리카 · 나라 2곳");
    expect(await a.evaluate(() => (window as unknown as { told: string[] }).told.filter((t) => t.includes("상대를 찾는 사람")))).toEqual([]);
    expect(stale).toBeGreaterThan(1);
    await a.unroute("**/api/match?*");
  });

  const b = await open(browser, url(8197), "영희");
  const c = await open(browser, url(8197), "철수");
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
    await expect(a.locator(".toast", { hasText: "상대를 찾았습니다" }), "it waits for the player to be back").toHaveCount(0);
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
    await a.getByRole("button", { name: "지난 알림" }).click();
    await expect(a.locator(".notice-log li", { hasText: "상대를 찾았습니다: 영희" })).toBeVisible();
  });
  await test.step("one nation is led by one: a third is not offered to lead one together", async () => {
    await expect(c.locator(".join-seats button", { hasText: "민수" })).toBeDisabled();
    await expect(c.locator(".join-seats button", { hasText: "영희" })).toBeDisabled();
    await expect(c.locator(".join")).not.toContainText("함께 맡기");
    await shot(c, "third");
  });
  for (const page of [a, b, c]) await page.context().close();
});

test("the computer comes when nobody does, or when it is asked for", async ({ browser }) => {
  const a = await open(browser, url(8180), "민수");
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
