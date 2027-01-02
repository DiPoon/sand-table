// A friend comes when the match runs already, and is let in to lead the nation too (issue #343, docs/party-plan.md section 8.2).
// The match goes on all the while. On North Africa, where the computer has the other nation.
// Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { MissionKind } from "../src/gen/sandtable/v1/staff_pb";
import { arrive, clickCell, focus, join, redrawn, resume } from "./army-match";
import { letIn } from "./friend";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match on its own server");
test.setTimeout(420_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/late-${name}.png` });
const open = async (browser: Browser) => (await browser.newContext({ baseURL: url(8198), viewport: { width: 1280, height: 760 } })).newPage();
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
const runs = async (page: Page, ticks = 3) => {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + ticks);
};
const missions = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)!.queue.map((m) => m.kind), corps);
const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const asks = (page: Page) => page.getByRole("button", { name: "함께 맡기", exact: true });
const row = (page: Page) => page.locator(".mapwrap > .party-rows .party-row");
const start = async (page: Page) => {
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
};
const come = async (page: Page, name: string) => {
  await arrive(page);
  await page.getByLabel("이름").fill(name);
};

/** Has the page take itself for one in another tab, or no longer. */
const hide = (page: Page, hidden: boolean) => page.evaluate((hidden) => {
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  document.dispatchEvent(new Event("visibilitychange"));
}, hidden);
/** With three more and two others the nation is full. */
const REST = ["하늘", "바다", "구름"];
const fill = async (a: Page) => letIn(a, url(8198), await a.evaluate(() => {
  const { static: st, factionId } = window.sandtable.store;
  return st!.faction(factionId)!.key;
}), REST);
/** Counts the tones that a page makes from now on. */
const listen = (page: Page) => page.evaluate(() => {
  const heard = window as unknown as { tones: number };
  heard.tones = 0;
  const { start } = OscillatorNode.prototype;
  OscillatorNode.prototype.start = function (when) {
    heard.tones++;
    start.call(this, when);
  };
});
const tones = (page: Page) => page.evaluate(() => (window as unknown as { tones: number }).tones);

/** What lies under the button that turns a request down, as soon as the rows change and once they have been there for a while. */
const under = (page: Page) => page.evaluate(() => new Promise<boolean[]>((done) => {
  const rows = document.querySelector(".mapwrap > .party-rows")!;
  const pressed = () => {
    const button = [...rows.querySelectorAll(".party-row button:last-child")].at(-1)!;
    const { x, y, width, height } = button.getBoundingClientRect();
    return document.elementFromPoint(x + width / 2, y + height / 2) === button;
  };
  const seen = new MutationObserver(() => {
    seen.disconnect();
    const first = pressed();
    setTimeout(() => done([first, pressed()]), 1000);
  });
  seen.observe(rows, { childList: true });
}));

/** The row of who asks moves nothing that is there without it, and lies on no other button, at the usual widths. */
async function moves(page: Page, name: string) {
  for (const width of [1024, 1280, 1366, 1440, 1536, 1920]) {
    await page.setViewportSize({ width, height: 760 });
    const seen = await page.evaluate(async () => {
      const rows = document.querySelector<HTMLElement>(".mapwrap > .party-rows")!;
      const all = async () => {
        for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
        return [...document.querySelectorAll(".topbar, .topbar *, canvas.map, .mapbar > :not(.newcomer), .armybar, .armybar *")].map((e) => e.getBoundingClientRect()).map(({ x, y, width, height }) => `${x} ${y} ${width} ${height}`);
      };
      const box = rows.getBoundingClientRect();
      const under = [...document.querySelectorAll("button, select, .standstill, .legend, .works, .panel")].filter((e) => {
        const o = e.getBoundingClientRect();
        return !rows.contains(e) && o.width > 0 && o.left < box.right && box.left < o.right && o.top < box.bottom && box.top < o.bottom;
      }).map((e) => e.className || e.textContent);
      // The numbers change with the ticks, and not the boxes: as together.spec.ts sees to. Here the match stands.
      const shown = await all();
      rows.style.display = "none";
      const without = await all();
      rows.style.display = "";
      return { shown, without, under, high: box.height };
    });
    expect(seen.high, `${name} ${width}`).toBeGreaterThan(0);
    expect(seen.shown, `${name} ${width}`).toEqual(seen.without);
    expect(seen.under, `${name} ${width}`).toEqual([]);
    await shot(page, `row-${name}-${width}`);
  }
  await page.setViewportSize({ width: 1280, height: 760 });
}

/** Two ask for the nation of `a`, whose match has another one led by an opponent, and one of them is let in. */
async function filled(browser: Browser, a: Page) {
  const [c, d] = [await open(browser), await open(browser)];
  const title = await a.title();
  await hide(a, true);
  for (const [page, name] of [[c, "영희"], [d, "서연"]] as const) {
    await come(page, name);
    await page.locator(".faction", { hasText: "민수" }).click();
    await asks(page).click();
    await expect(a).toHaveTitle(`${name}${name === "영희" ? "가" : "이"} 들어오기를 청합니다`);
  }
  await d.getByRole("button", { name: "그만두기" }).click();
  await expect(a, "of who still asks").toHaveTitle("영희가 들어오기를 청합니다");
  await c.getByRole("button", { name: "그만두기" }).click();
  await expect(a).toHaveTitle(title);
  await hide(a, false);

  const rest = await fill(a);
  await c.locator(".faction", { hasText: "민수" }).click();
  await d.locator(".faction", { hasText: "민수" }).click();
  await asks(d).click();
  await asks(a).click();
  await d.waitForFunction(() => window.sandtable?.store.joined);
  await expect(c.locator(".join-message")).toHaveText(/^고르던 나라에는 .*서연이 들어갔습니다\. 다른 나라를 고르세요\.$/, { timeout: 15_000 });
  await expect(c.locator('.faction[aria-checked="true"]'), "the one way left is to their opponent, and not picked for them").toHaveCount(0);
  await shot(c, "filled");
  const e = await open(browser);
  await come(e, "하나");
  await expect(e.locator('.faction[aria-checked="true"]'), "the only way in, for one who came for nobody").toContainText("지수");
  await d.getByRole("button", { name: "나가기", exact: true }).click();
  await expect(c.locator(".join-message"), "there is room again").toBeEmpty({ timeout: 15_000 });
  await expect(e.locator('.faction[aria-checked="true"]'), "there are two ways now, and they have picked neither").toHaveCount(0);
  await e.locator(".faction", { hasText: "지수" }).click();
  await e.waitForTimeout(3000); // the list is read again in between
  await expect(e.locator('.faction[aria-checked="true"]'), "what they did pick stays").toContainText("지수");
  for (const friend of rest) friend.leave();
  for (const page of [c, d, e]) await page.context().close();
}

/** The longest row there is, by its names: the seat of one who is lost would go to another. */
async function longest(browser: Browser, a: Page) {
  // Other names than those who were turned down just before: they are not heard again so soon.
  const [c, d] = [await open(browser), await open(browser)];
  await come(c, "갸냐댜랴먀뱌샤야쟈챠캬탸");
  await c.locator(".faction", { hasText: "민수" }).click();
  await asks(c).click();
  await asks(a).click();
  await c.waitForFunction(() => window.sandtable?.store.joined);
  const rest = await fill(a);
  await c.context().close();
  await come(d, "혀겨녀뎌려며벼셔여져쳐켜");
  await d.locator(".faction", { hasText: "민수" }).click({ timeout: 15_000 });
  await asks(d).click();
  await expect(row(a).last()).toContainText("받으면 자리를 비운 갸냐댜랴먀뱌샤야쟈챠캬탸의 자리에 앉습니다");
  await moves(a, "자리");
  const own = await a.evaluate(() => window.sandtable.store.divisions.find((d) => d.own)!.province);
  await clickCell(a, own);
  await expect(a.locator(".panel")).toBeVisible();
  await moves(a, "자리-부대");
  await a.getByRole("button", { name: "경제", exact: true }).click();
  await expect(a.locator(".works")).toBeVisible();
  await moves(a, "자리-부대-경제");
  await a.keyboard.press("Escape");
  await expect(a.locator(".panel")).toBeHidden();
  await moves(a, "자리-경제");
  await a.getByRole("button", { name: "정치", exact: true }).click();
  await a.getByRole("button", { name: "거절" }).click();
  for (const friend of rest) friend.leave();
  await d.context().close();
}

test("a friend who comes late is let in, and the match goes on", async ({ browser }) => {
  const a = await open(browser);
  const b = await open(browser);
  const broken: string[] = [];
  for (const page of [a, b]) page.on("pageerror", (e) => broken.push(e.message));
  await join(a, "민수", "france");
  await start(a);
  const border = await a.evaluate(() => {
    const { store } = window.sandtable;
    const { neighbours } = store.static!;
    return store.provinces.findIndex((p, at) => p.controller === store.factionId
      && neighbours[at].some((n) => ![0, store.factionId].includes(store.provinces[n].controller)));
  });

  await test.step("they read that they may ask, with the button for it, and of a new match after that", async () => {
    await come(b, "영희");
    await expect(b.locator(".join-full")).toHaveText("판이 이미 시작됐습니다. 민수가 맡은 프랑스에 함께 맡기를 청하면 지금 들어갈 수 있습니다. 나라를 따로 맡으려면 호스트(민수)에게 새 판을 열어 달라고 하세요.");
    await expect(b.locator('.faction[data-key="france"]')).toHaveAttribute("aria-checked", "true");
    await expect(b.locator('.faction[data-key="italy"]')).toBeDisabled();
    await expect(asks(b)).toBeEnabled();
    await expect(a.locator(".mapbar .newcomer"), "the host is told of both ways as well").toHaveText("누군가 들어오려고 기다립니다. 그 사람이 함께 맡기를 청하면 받아 줄 수 있습니다. 나라를 따로 맡게 하려면 새 판을 여세요.", { timeout: 10_000 });
    await shot(a, "newcomer");
    await shot(b, "first-page");
  });

  await test.step("the request comes in the middle of a stroke on the map, and takes nothing out of the hand", async () => {
    await card(a, 1).click();
    await focus(a, border);
    await redrawn(a);
    await a.keyboard.press("f");
    const at = await a.evaluate((id) => window.sandtable.screenOf(id)!, border);
    await a.mouse.move(at.x, at.y);
    await a.mouse.down();
    await runs(a);
    await listen(a);
    const title = await a.title();
    await asks(b).click();
    await expect(row(a)).toContainText("영희가 프랑스를 함께 맡고 싶어 합니다");
    await expect(a.locator(".mapbar .newcomer"), "the row tells it").toBeHidden();
    expect([await a.title(), await tones(a)], "who looks at the map sees the row").toEqual([title, 0]);
    await runs(a, 5);
    await a.mouse.up();
    await expect.poll(() => missions(a, 1)).toEqual([MissionKind.FRONT]);
    await a.keyboard.press("Escape");
    await a.keyboard.press("Escape");
    await expect(b.locator(".banner.asking")).toContainText("민수가 받아 주기를 기다립니다");
    await shot(a, "asked");
    await shot(b, "waiting");
  });

  await test.step("turned down, they are not heard again at once", async () => {
    await a.getByRole("button", { name: "거절" }).click();
    await expect(row(a)).toHaveCount(0);
    for (let i = 0; i < 2; i++) {
      await expect(b.locator(".join-message")).toContainText("30초 뒤에 다시 청할 수 있습니다");
      if (!i) await asks(b).click();
    }
    await expect(row(a)).toHaveCount(0);
    await shot(b, "refused");
  });

  await test.step("let in, they see the map and have nothing yet, and nothing stood still", async () => {
    const c = await open(browser);
    await come(c, "지수");
    await expect(c.locator('.faction[data-key="france"]')).toHaveAttribute("aria-checked", "true");
    await b.getByLabel("이름").fill("서연");
    const title = await a.title();
    await hide(a, true);
    await asks(b).click();
    await expect(a, "who is in another tab is called").toHaveTitle("서연이 들어오기를 청합니다");
    await expect.poll(() => tones(a)).toBe(2);
    await hide(a, false);
    await expect(a).toHaveTitle(title);
    await expect(row(a)).toContainText("서연이 프랑스를 함께 맡고 싶어 합니다");
    const at = await tick(a);
    await asks(a).click();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await expect(row(b)).toContainText("맡은 군단이 없습니다. 민수가");
    await expect(row(a)).toContainText("서연이 맡은 군단이 없습니다");
    await runs(a);
    expect(await tick(a)).toBeGreaterThan(at);
    expect(await a.evaluate(() => window.sandtable.store.status!.paused)).toBe(false);
    expect(await missions(a, 1)).toEqual([MissionKind.FRONT]);
    await expect(c.locator('.faction[data-key="france"]'), "who is in there is read again").toContainText("서연", { timeout: 10_000 });
    await expect(c.locator('.faction[data-key="france"]'), "there is room for more").toHaveAttribute("aria-checked", "true");
    await expect(c.locator(".join-message")).toBeEmpty();
    await shot(c, "came-first");
    await c.context().close();
    await expect(a.locator(".mapbar .newcomer")).toBeHidden({ timeout: 15_000 });
    await shot(b, "in");
    await shot(a, "let-in");
  });

  await test.step("they get a corps with what it is at, and order it", async () => {
    await card(a, 1).click();
    await a.locator(".armybar .holder select").selectOption({ label: "서연" });
    await expect.poll(() => missions(b, 1)).toEqual([MissionKind.FRONT]);
    await expect(b.locator(".army-holder")).not.toHaveCount(4);
    await runs(b, 5);
    expect(await missions(b, 1)).toEqual([MissionKind.FRONT]);
    await shot(b, "has-a-corps");
    await a.keyboard.press("Escape");
  });

  await test.step("both leave, and the other is back first: the page says so, and how to get back", async () => {
    await b.getByRole("button", { name: "나가기", exact: true }).click();
    await a.getByRole("button", { name: "나가기", exact: true }).click();
    await b.getByLabel("이름").fill("서연");
    await expect(b.getByRole("button", { name: "이어서 하기" }), "nobody is in it").toBeVisible({ timeout: 10_000 });
    await join(a, "민수", "france");
    await expect(b.locator(".join-message")).toHaveText("민수가 먼저 돌아왔습니다. 내 자리로 돌아가려면 함께 맡기를 누르세요.", { timeout: 10_000 });
    await expect(b.locator(".join-full")).toBeHidden();
    await shot(b, "partner-back");
    await asks(b).click();
    await a.getByRole("button", { name: "받기", exact: true }).click(); // both had left for good
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await expect(b.locator(".army-holder")).toHaveCount(3);
  });

  await test.step("the place of one who is lost goes to another once what they had is taken over, and they can ask again", async () => {
    await b.goto("about:blank");
    await expect(a.locator(".standstill")).toContainText("서연(프랑스)의 연결이 끊겨 판을 멈췄습니다. 기다리거나", { timeout: 15_000 });
    const rest = await fill(a);
    const c = await open(browser);
    await come(c, "지수");
    await expect(c.locator(".faction", { hasText: "민수" }), "the corps is there for who had it").toBeDisabled();
    await a.getByRole("button", { name: "서연의 군단 이어받기" }).click();
    await asks(c).click({ timeout: 15_000 });
    await expect(row(a).last(), "whose seat it is").toContainText("지수가 프랑스를 함께 맡고 싶어 합니다. 받으면 자리를 비운 서연의 자리에 앉습니다");
    await shot(a, "asks-for-seat");
    await asks(a).click();
    await c.waitForFunction(() => window.sandtable?.store.joined);
    await expect(a.locator(".standstill"), "nobody waits for them now").toContainText("서연(프랑스)의 연결이 끊겨 판을 멈췄습니다. 재개를 누르면 이어집니다.");
    await shot(a, "place-given");
    await b.goto("/");
    await expect(b.locator(".join-message")).toHaveText("자리를 비운 사이 다른 사람이 내 자리에 들어왔습니다.");
    await shot(b, "place-lost");
    await c.getByRole("button", { name: "나가기", exact: true }).click();
    await expect(b.locator(".join-message"), "there is room again").toBeEmpty({ timeout: 15_000 });
    await asks(b).click();
    await expect(row(a).last()).toContainText("서연이 프랑스를 함께 맡고 싶어 합니다");
    await asks(a).click();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await expect(row(b)).toContainText("맡은 군단이 없습니다");
    for (const friend of rest) friend.leave();
    await c.context().close();
  });

  await test.step("at the end they have the result too, and can watch the match again", async () => {
    if (await a.locator(".pause").getAttribute("data-paused") === "true") await resume(a);
    await a.getByRole("button", { name: "항복", exact: true }).click();
    await a.getByRole("button", { name: "항복합니다" }).click();
    for (const page of [a, b]) await expect(page.locator(".result")).toBeVisible();
    await shot(b, "result");
    await b.locator(".result").getByRole("button", { name: /다시 보기/ }).click();
    await expect(b.locator(".replay"), "from its start, before they came").toContainText("1일차 00시 /");
    await shot(b, "replay");
  });
  expect(broken).toEqual([]);

  await test.step("the row of who asks moves nothing, on any map, with and without a time limit", async () => {
    await a.locator(".result").getByRole("button", { name: "다시 하기" }).click();
    await expect(a.locator(".lobby")).toBeVisible();
    await b.reload();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await b.getByRole("button", { name: "나가기", exact: true }).click(); // the seat would be kept for one who is only away
    await expect(a.locator(".share-row:visible")).toHaveCount(0);
    for (const [map, limit] of [["북아프리카", "20분"], ["유럽", "없음"], ["유럽", "20분"], ["대칭 지도", "20분"]] as const) {
      await a.locator(".lobby .map-choice button", { hasText: map }).click();
      await a.locator(".lobby .limit-choices button", { hasText: limit }).click();
      const more = map === "유럽" && limit === "20분";
      if (more) await join(b, "지수", "italy"); // and stays for the map after it
      await start(a);
      const c = await open(browser); // somebody whom the browser does not take straight back
      const d = await open(browser);
      await come(c, "가나다라마바사아자차카타");
      await come(d, "하거너더러머버서어저처커");
      if (more) {
        await expect(c.locator(".join-full")).toHaveText("판이 이미 시작됐습니다. 사람이 맡은 나라를 골라 함께 맡기를 청하면 지금 들어갈 수 있습니다. 나라를 따로 맡으려면 호스트(민수)에게 새 판을 열어 달라고 하세요.");
        await expect(c.locator('.faction[aria-checked="true"]'), "whom they came for is for them to say").toHaveCount(0);
        await shot(c, "several");
      }
      for (const page of [c, d]) {
        await page.locator(".faction", { hasText: "민수" }).click();
        const came = under(a);
        await asks(page).click();
        expect(await came, "a press that was under way is for the map").toEqual([false, true]);
      }
      await expect(row(a)).toHaveCount(2);
      await a.locator(".pause").click();
      await expect(a.locator(".pause")).toHaveAttribute("data-paused", "true");
      await moves(a, `${map}-${limit}`);
      await a.getByRole("button", { name: "경제", exact: true }).click();
      await expect(a.locator(".works")).toBeVisible();
      await moves(a, `${map}-${limit}-경제`);
      await a.getByRole("button", { name: "정치", exact: true }).click();
      const next = under(a);
      await a.getByRole("button", { name: "거절" }).first().click();
      expect(await next, "nor does a double click answer the one after").toEqual([false, true]);
      await a.getByRole("button", { name: "거절" }).click();
      for (const page of [c, d]) await page.context().close();
      if (more) await filled(browser, a);
      if (map === "대칭 지도") await longest(browser, a);
      await a.locator(".renew").click();
      await a.getByRole("button", { name: "새 판을 엽니다" }).click();
      await expect(a.locator(".lobby")).toBeVisible();
    }
  });
  await a.context().close();
  await b.context().close();
});
