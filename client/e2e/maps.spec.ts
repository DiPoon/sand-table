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
/** All of a text can be read, whatever else there is: in windows of the usual sizes. */
const readable = async (page: Page, text: string) => {
  for (const [width, height] of [[1366, 768], [1440, 900], [1536, 864], [1920, 1080], [1280, 720]] as const) {
    await page.setViewportSize({ width, height });
    await expect.poll(() => page.locator(text).evaluate((e) => {
      const { left, top, right, bottom } = e.getBoundingClientRect();
      const at = [0.02, 0.25, 0.5, 0.75, 0.98];
      return at.flatMap((x) => at.map((y) => document.elementFromPoint(left + (right - left) * x, top + (bottom - top) * y))).filter((hit) => hit !== e).length;
    }), `${text} at ${width}`).toBe(0);
  }
};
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
    const limit = a.locator(".limit-choices .active");
    await a.locator('.faction[data-key="poland"]').click();
    await a.getByRole("button", { name: "30분" }).click();
    await map(a, "대칭 지도").click();
    await expect(limit, "the one of that map").toHaveText("10분");
    await expect(a.locator(".join-message")).toHaveText("고르던 나라가 이 지도에 없습니다. 다시 고르세요. 제한 시간은 이 지도의 처음 값(10분)으로 돌아갔습니다.");
    await a.getByRole("button", { name: "20분" }).click();
    await expect(a.locator(".join-message"), "it is another one now").toHaveText("고르던 나라가 이 지도에 없습니다. 다시 고르세요.");
    await map(a, "유럽").click();
    await expect(limit).toHaveText("없음");
    await expect(a.locator(".join-message"), "what is said is of the last map alone").toHaveText("제한 시간은 이 지도의 처음 값(없음)으로 돌아갔습니다.");
    await a.reload();
    await expect(a.locator(".join-status"), "it is remembered").toHaveText("유럽 · 나라 10곳");
    await arrive(a);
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
  await expect(b.locator(".lobby-note")).toHaveText("지도가 바뀌었습니다: 북아프리카. 내 나라는 프랑스입니다. 제한 시간은 없습니다.");
  await readable(b, ".lobby-note");
  await test.step("and it stays true, whatever is picked after that", async () => {
    const reads = async (limit: string) => {
      const note = (nation: string) => `지도가 바뀌었습니다: 북아프리카. 내 나라는 ${nation}입니다. 제한 시간은 ${limit}.`;
      await expect(a.locator(".lobby-note")).toHaveText(note("이탈리아"));
      await expect(b.locator(".lobby-note")).toHaveText(note("프랑스"));
    };
    await a.locator(".lobby").getByRole("button", { name: "20분" }).click();
    await reads("20분입니다");
    await a.locator(".lobby .lobby-fill input").uncheck();
    await expect(b.locator(".lobby .lobby-fill input")).not.toBeChecked();
    await reads("20분입니다");
    await a.locator(".lobby .lobby-fill input").check();
    await a.locator(".lobby .limit-choices").getByRole("button", { name: "없음" }).click();
    await reads("없습니다");
  });
  await expect(c.locator(".join-message")).toHaveText("이 판의 지도는 북아프리카입니다. 나라를 다시 고르세요.");
  await expect(c.locator(".join-status")).toHaveText("민수가 연 판 · 북아프리카 · 기다리는 중");
  await test.step("and of every map the host tries after that", async () => {
    const message = c.locator(".join-message");
    // The pointer rests on a nation that the next map does not have.
    const point = async () => {
      const { x, y, width, height } = (await c.locator(".join-map").boundingBox())!;
      for (const at of [0.95, 0.85, 0.75, 0.65, 0.5]) {
        await c.mouse.move(x + width * at, y + height * 0.35);
        if (/소련/.test(await c.locator(".join-caption").innerText())) return;
      }
      throw new Error("no such nation under the pointer");
    };
    for (const [name, key, nations] of [["유럽", "europe", 10], ["대칭 지도", "duel", 2], ["유럽", "europe", 10], ["북아프리카", "north-africa", 2]] as const) {
      await map(a, name).click();
      await expect.poll(() => seat(a)).toMatchObject({ map: key });
      await expect(message).toHaveText(`이 판의 지도는 ${name}입니다. 나라를 다시 고르세요.`);
      await expect(c.locator(".join-status")).toHaveText(`민수가 연 판 · ${name} · 기다리는 중`);
      await expect(c.locator(".faction")).toHaveCount(nations);
      await expect(c.locator(".join-map")).toBeVisible();
      if (nations === 10) await point();
      else await expect(c.locator(".join-caption"), "nothing is left of the nation of the other map").toHaveText("지도나 목록에서 나라를 고르세요. 시작할 때의 모습입니다.");
    }
  });
  await shot(a, "lobby-north-africa");
  expect([await stayed(a), await stayed(b)]).toEqual([true, true]);

  await test.step("more people than the map has nations", async () => {
    await map(a, "유럽").click();
    await expect(c.locator(".faction")).toHaveCount(10);
    await sit(c, "철수", "poland");
    await expect(map(a, "대칭 지도")).toBeDisabled();
    await expect(map(a, "유럽")).toBeEnabled();
    await expect(a.locator(".map-few")).toHaveText("대기실에 3명이 있어, 나라가 그보다 적은 지도는 고를 수 없습니다.");
    await readable(a, ".map-few");
    // Somebody may come in just before the press.
    await a.evaluate(() => (window.sandtable as unknown as { control(m: object): void }).control({ case: "setScenario", value: { scenario: "duel" } }));
    await expect(a.locator(".lobby-note")).toHaveText("그 지도에는 나라가 모자랍니다. 대기실에서 사람이 앉은 나라가 더 많습니다.");
    await readable(a, ".lobby-note");
    await shot(a, "lobby-too-many");
    expect(await seat(a)).toMatchObject({ map: "europe" });
    await c.context().close();
    await expect(a.locator(".lobby-players li:not(.opponent)")).toHaveCount(2);
    await expect(map(a, "대칭 지도")).toBeEnabled();
    await expect(a.locator(".map-few")).toBeHidden();
    await expect(a.locator(".lobby-note"), "nor is it said that they are too many").toHaveText(/^지도가 바뀌었습니다: 유럽\./);
  });

  await test.step("the last press stands, also when the one before it has not been heard of yet", async () => {
    const press = (...names: string[]) => a.evaluate((names) => {
      const buttons = [...document.querySelectorAll<HTMLElement>(".lobby .map-choices button")];
      for (const name of names) buttons.find((b) => b.textContent!.startsWith(name))!.click();
    }, names);
    await press("대칭 지도", "유럽");
    await expect(b.locator(".lobby-note")).toContainText("유럽");
    await expect.poll(() => seat(a)).toMatchObject({ map: "europe" });
    await press(...Array.from({ length: 10 }, () => ["북아프리카", "대칭 지도", "유럽"]).flat(), "대칭 지도");
    for (const page of [a, b]) await expect.poll(() => seat(page)).toMatchObject({ map: "duel", nations: 2 });
    expect(await a.locator(".toast").allTextContents(), "nothing is said of a lost connection").toEqual([]);
    await press("유럽");
    for (const page of [a, b]) await expect.poll(() => seat(page)).toMatchObject({ map: "europe", nations: 10 });
    await expect(b.locator(".lobby-note")).toContainText("지도가 바뀌었습니다: 유럽. 내 나라는 ");
    await readable(b, ".lobby-note");
  });

  await test.step("nothing but a map can be pressed until the map picked last is there", async () => {
    const pressed = await a.evaluate(() => {
      const button = (css: string, text = "") => [...document.querySelectorAll<HTMLButtonElement>(`.lobby ${css}`)].find((b) => b.textContent!.startsWith(text))!;
      const start = button(".lobby-buttons .primary");
      button(".map-choices button", "대칭 지도").click();
      const off = [start, button(".limit-choices button", "20분"), button(".lobby-fill input")].map((b) => b.matches(":disabled"));
      button(".map-choices button", "유럽").click();
      start.click();
      return { off, maps: button(".map-choices button", "북아프리카").matches(":disabled"), same: button(".lobby-buttons .primary") === start };
    });
    expect(pressed).toEqual({ off: [true, true, true], maps: false, same: true });
    await expect(a.locator(".lobby button.primary")).toBeEnabled();
    expect(await seat(a)).toMatchObject({ map: "europe", phase: 1 });
    await map(a, "유럽").click();
    await expect(a.locator(".lobby button.primary"), "that one is there already").toBeEnabled({ timeout: 1000 });
  });

  await test.step("anybody moves to a free nation", async () => {
    const iberia = b.locator(".lobby-players li", { hasText: "이베리아" });
    await iberia.getByRole("button", { name: "이 나라로 옮깁니다: 이베리아" }).click();
    await expect.poll(() => seat(b)).toMatchObject({ map: "europe", nation: "iberia", own: true });
    await expect(a.locator(".lobby-players li", { hasText: "영희" })).toContainText("이베리아");
    await expect(b.locator(".lobby-note")).toHaveText("지도가 바뀌었습니다: 유럽. 내 나라는 이베리아입니다. 제한 시간은 없습니다.");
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
    const { nation } = await seat(a); // one that is led can be picked too, to ask for a place in it
    await b.locator(`.faction:enabled:not([data-key="${nation}"])`).click();
    await seatButton(b).click();
    await expect(b.locator(".lobby")).toBeVisible();
  });
  await a.locator(".lobby button.primary").click();
  await Promise.all([a, b].map((page) => page.waitForFunction(() => window.sandtable.store.tick > 2)));
  expect(await seat(b)).toMatchObject({ map: "north-africa", phase: 2 });
  expect(broken, "nothing of one map was drawn on another").toEqual([]);
  await Promise.all([a, b].map((page) => page.context().close()));
});
