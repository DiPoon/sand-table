// Picking the map: before a match, and by the host in the lobby, where everybody gets the new one without a reload
// (docs/protocol.md §6, issue #340). On 8194, which was started with North Africa.
// Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { arrive, seatButton } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match on its own server");
test.describe.configure({ mode: "serial" });

const open = async (browser: Browser) => (await browser.newContext({ baseURL: url(8194), viewport: { width: 1280, height: 720 } })).newPage();
const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/maps-${name}.png` });
const seat = (page: Page) => page.evaluate(() => {
  const { status, static: st, factionId, isHost, divisions } = window.sandtable.store;
  return { map: status!.scenario, nation: st!.faction(factionId)!.key, nations: st!.factions.length, phase: status!.phase, isHost, own: [...divisions.values()].some((d) => d.own) };
});
const map = (page: Page, name: string) => page.locator(".map-choice:visible button", { hasText: name });
/** A page that is loaded again forgets this. */
const mark = (page: Page) => page.evaluate(() => void Object.assign(window, { stayed: true }));
const stayed = (page: Page) => page.evaluate(() => (window as unknown as { stayed?: boolean }).stayed ?? false);
const sit = async (page: Page, name: string, nation: string) => {
  await page.getByLabel("이름").fill(name);
  await page.locator(`.faction[data-key="${nation}"]`).click();
  await seatButton(page).click();
  await expect(page.locator(".lobby")).toBeVisible();
  await mark(page);
};

test("a press on a nation of the lobby holds while the state of the room comes in", async ({ browser }) => {
  const a = await open(browser);
  await arrive(a);
  await sit(a, "민수", "france");
  await test.step("it is said again that this one reads what to do, on each map where that is taught", async () => {
    const reading = () => a.evaluate(() => window.sandtable.store.status!.players[0].reading);
    await a.locator(".lobby").getByLabel("첫 판 따라 하기").check();
    await expect.poll(reading).toBe(true);
    await map(a, "대칭 지도").click();
    await expect.poll(() => seat(a)).toMatchObject({ map: "duel" });
    await expect.poll(reading).toBe(true);
    await map(a, "북아프리카").click();
    await expect.poll(() => seat(a)).toMatchObject({ map: "north-africa", nation: "france" });
    await a.locator(".lobby").getByLabel("첫 판 따라 하기").uncheck();
    await expect.poll(reading).toBe(false);
  });
  // What was in hand for the one nation is not for the other.
  await a.evaluate(() => window.sandtable.setBuildTool("factory"));
  const tool = () => a.evaluate(() => window.sandtable.buildTool);
  expect(await tool()).toBe("factory");
  const move = a.locator(".lobby-players .move:visible");
  await move.hover();
  await a.mouse.down();
  await a.evaluate(() => (window.sandtable as unknown as { control(m: object): void }).control({ case: "setTimeLimit", value: { ticks: 2400n } }));
  await a.waitForFunction(() => window.sandtable.store.timeLimit === 2400);
  await a.mouse.up();
  await expect.poll(() => seat(a)).toMatchObject({ nation: "italy" });
  await expect.poll(tool).toBeNull();
  await a.context().close();
});

test("the host changes the map, and everybody in the lobby has the new one", async ({ browser }) => {
  const [a, b, c] = [await open(browser), await open(browser), await open(browser)];
  const broken: string[] = [];
  for (const page of [a, b, c]) page.on("pageerror", (e) => broken.push(e.message));
  await arrive(a);
  await test.step("another map is picked before there is a match", async () => {
    await expect(map(a, "북아프리카")).toHaveAttribute("aria-pressed", "true");
    await map(a, "유럽").click();
    await expect(a.locator(".faction")).toHaveCount(10);
    await expect(a.locator(".join-status")).toHaveText("유럽 · 나라 10곳");
    await expect(a.locator(".join-map")).toBeVisible();
    await expect(a.getByLabel("첫 판 따라 하기"), "for two nations").toBeHidden();
    for (const [width, height] of [[1366, 768], [1280, 720], [1024, 600], [800, 500]] as const) {
      await a.setViewportSize({ width, height });
      await expect(a.getByRole("button", { name: "시작", exact: true })).toBeInViewport({ ratio: 1 });
      await shot(a, `card-${width}`);
      if (height === 720) expect(await a.locator(".join-options .limit-choices").evaluate((e) => {
        const { left, bottom } = e.getBoundingClientRect();
        return e.contains(document.elementFromPoint(left + 20, bottom - 2));
      }), "with ten nations and the map above them, and not under the buttons").toBe(true);
    }
    await a.setViewportSize({ width: 1280, height: 720 });
    await map(a, "대칭 지도").click();
    await expect(a.locator(".limit-choices .active"), "the one of that map").toHaveText("10분");
    await map(a, "유럽").click();
    await expect(a.locator(".limit-choices .active")).toHaveText("없음");
  });
  await sit(a, "민수", "germany");
  expect(await seat(a)).toMatchObject({ map: "europe", nation: "germany", nations: 10, isHost: true });

  await arrive(b);
  await expect(b.locator(".join-status")).toHaveText("민수가 연 판 · 유럽 · 기다리는 중");
  await expect(b.locator(".map-choice"), "it is the host who picks").toBeHidden();
  await sit(b, "영희", "france");
  await expect(map(b, "북아프리카")).toBeDisabled();
  await shot(b, "lobby-guest");

  await test.step("one who was about to come in is told", async () => {
    await arrive(c);
    await c.locator('.faction[data-key="poland"]').click();
  });
  await shot(a, "lobby-europe");
  await map(a, "북아프리카").click();
  // France is on both maps. Germany is not: the host gets what is left.
  await expect.poll(() => seat(b)).toMatchObject({ map: "north-africa", nation: "france", nations: 2, isHost: false, own: true });
  await expect.poll(() => seat(a)).toMatchObject({ map: "north-africa", nation: "italy", nations: 2, isHost: true, own: true });
  await expect(b.locator(".toast")).toHaveText(["지도가 바뀌었습니다: 북아프리카. 내 나라는 프랑스입니다."]);
  await expect(c.locator(".join-message")).toHaveText("이 판의 지도는 북아프리카입니다. 나라를 다시 고르세요.");
  await expect(c.locator(".join-status")).toHaveText("민수가 연 판 · 북아프리카 · 기다리는 중");
  await shot(a, "lobby-north-africa");
  expect([await stayed(a), await stayed(b)]).toEqual([true, true]);

  await test.step("more people than the map has nations", async () => {
    await map(a, "유럽").click();
    await expect(c.locator(".faction")).toHaveCount(10);
    await sit(c, "철수", "poland");
    await map(a, "대칭 지도").click();
    await expect(a.locator(".toast").last()).toHaveText("그 지도에는 나라가 모자랍니다. 대기실에 있는 사람이 더 많습니다.");
    expect(await seat(a)).toMatchObject({ map: "europe" });
    await c.context().close();
    await expect(a.locator(".lobby-players li:not(.opponent)")).toHaveCount(2);
  });

  await test.step("anybody moves to a free nation", async () => {
    const iberia = b.locator(".lobby-players li", { hasText: "이베리아" });
    await iberia.getByRole("button", { name: "이 나라로 옮깁니다: 이베리아" }).click();
    await expect.poll(() => seat(b)).toMatchObject({ map: "europe", nation: "iberia", own: true });
    await expect(a.locator(".lobby-players li", { hasText: "영희" })).toContainText("이베리아");
    await expect(a.locator(".lobby-players li", { hasText: "민수" }).locator(".move"), "nobody moves onto a person").toBeHidden();
  });

  await test.step("a reload leads back to the nation of now", async () => {
    await b.reload();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    expect(await seat(b)).toMatchObject({ map: "europe", nation: "iberia" });
  });

  await test.step("one whose nation went with the map while they were away picks again", async () => {
    await b.goto("about:blank");
    await expect(a.locator(".lobby-players li:not(.opponent)")).toHaveCount(1);
    await map(a, "북아프리카").click();
    await expect.poll(() => seat(a)).toMatchObject({ map: "north-africa", nations: 2 });
    await b.goto("/");
    await expect(b.locator(".join-message")).toHaveText("지도가 바뀌어 그 나라가 없습니다. 나라를 다시 고르세요.");
    await expect(b.getByLabel("이름")).toHaveValue("영희");
    await b.locator(".faction:enabled").click();
    await seatButton(b).click();
    await expect(b.locator(".lobby")).toBeVisible();
  });
  await a.locator(".lobby button.primary").click();
  await Promise.all([a, b].map((page) => page.waitForFunction(() => window.sandtable.store.tick > 2)));
  expect(await seat(b)).toMatchObject({ map: "north-africa", phase: 2 });
  expect(broken, "nothing of one map was drawn on another").toEqual([]);
  await Promise.all([a, b].map((page) => page.context().close()));
});
