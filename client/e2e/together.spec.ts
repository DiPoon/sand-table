// Two friends in one match, each in a browser of their own (issues #324, #325, #326): what one does to the match, the other is
// told, with their name and nation. And that one who plays alone hears nothing of all that.
// Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { join, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs fresh matches on its own servers");
test.setTimeout(120_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/together-${name}.png` });
const stopped = (page: Page) => page.locator(".standstill");
const goOn = (page: Page) => page.locator(".pause", { hasText: "재개" }).click();
const toast = (page: Page, text: string | RegExp) => page.locator(".toast:not(.gone)", { hasText: text });
const paused = (page: Page, yes: boolean) => expect(page.locator(".pause")).toHaveAttribute("data-paused", String(yes));
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
/** The match runs on for some ticks. */
const runs = async (page: Page, ticks = 3) => {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + ticks);
};

/** 민수, who came first and is the host, and 영희, in browsers that share nothing. */
async function friends(browser: Browser, home: string, theirs = browser) {
  const open = async (browser: Browser) => (await browser.newContext({ baseURL: home, viewport: { width: 1280, height: 760 } })).newPage();
  const [a, b] = [await open(browser), await open(theirs)];
  return { a, b, close: () => Promise.all([a, b].map((page) => page.context().close())) };
}

/**
 * No number of the bar, nor one on the row over the map, moves anything as it changes, at any width, and at the usual ones all
 * of the bar is in one row. The match is paused: what is shown here stands until the next update. `limited`: as if it had the
 * longest time limit, and the score of three nations.
 */
async function still(page: Page, limited = false) {
  const usual = [...(limited ? [] : [1280]), 1366, 1440, 1536, 1600, 1920]; // all that is too much for 1280
  const widths = new Set([...Array.from({ length: 16 }, (_, i) => 360 + 40 * i), ...Array.from({ length: 70 }, (_, i) => 1000 + 10 * i), ...usual]);
  let row = 0;
  for (const width of [...widths].sort((a, b) => b - a)) {
    await page.setViewportSize({ width, height: 760 });
    const seen = await page.evaluate(async (limited) => {
      type Inner = { store: { books: object; scores: number[]; tick: number; timeLimit: number; status: object; stockpile?: unknown }; topbar: { update(...args: unknown[]): void } };
      const { store, topbar } = window.sandtable as unknown as Inner;
      const was = { books: store.books, scores: store.scores, tick: store.tick, status: store.status };
      if (limited) store.status = { ...store.status, timeLimit: 150 * 24 };
      const sides = limited ? [1, 2, 3] : was.scores;
      const badges = [...document.querySelectorAll<HTMLElement>(".mapbar .badge")].map((e) => ({ e, hidden: e.hidden, text: e.textContent }));
      const boxes = (css: string) => [...document.querySelectorAll(css)].map((e) => e.getBoundingClientRect()).map(({ x, y, width, height }) => `${x} ${y} ${width} ${height}`).join();
      const show = async (high: boolean) => {
        const n = high ? 888 : 0;
        store.books = { potential: n, made: n, repaired: high ? 8888 : 0, built: 0, mustered: 0, wasted: 0 };
        store.stockpile = () => ({ stock: high ? 888_000 : 0, storage: 1_000_000 }); // over that of the class
        store.scores = sides.map((_, i) => (high ? 888.25 + i / 4 : 8 + i)); // and about even, which shows decimals
        store.tick = store.timeLimit ? store.timeLimit - 24 * (limited ? 149 : 20) - (high ? 23 : 0) : was.tick;
        topbar.update(store, "open", false, true);
        const share = document.querySelector<HTMLElement>(".standing .value")!;
        share.textContent = high ? "100%+" : "9%";
        for (const { e } of badges) [e.hidden, e.textContent] = [!high, "88"];
        for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
        return { at: [boxes(".topbar, .topbar > *, .economy > *, .score > *, canvas.map"), boxes(".mapbar .renew")], text: document.querySelector(".topbar")!.textContent, high: document.querySelector<HTMLElement>(".topbar")!.offsetHeight };
      };
      const all = [await show(false), await show(true), await show(false)];
      Object.assign(store, was);
      delete store.stockpile;
      for (const { e, hidden, text } of badges) [e.hidden, e.textContent] = [hidden, text];
      topbar.update(store, "open", false, true);
      return all;
    }, limited);
    const [low, high, again] = seen;
    expect(high!.text).toMatch(/\d{3},\d{3}.*−8,888\/시간/);
    // On a phone the row over the map is too narrow for its own numbers, and the button is under it.
    const at = (seen: typeof low) => (width > 780 ? seen!.at : seen!.at[0]);
    for (const other of [high, again]) expect(at(other), `${width} wide`).toEqual(at(low));
    row ||= low!.high;
    if (usual.includes(width)) expect(low!.high, `one row, ${width} wide`).toBe(row);
  }
  await page.setViewportSize({ width: 1280, height: 760 });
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
  const { a, b, close } = await friends(browser, url(8184));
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
    // One who thinks while it stands still gives orders all over the map, in a window of any size.
    for (const [width, height] of [[1024, 700], [800, 600], [390, 800], [1280, 760]]) {
      await a.setViewportSize({ width, height });
      for (const mode of ["economy", "political"]) {
        await a.locator(`.mapmodes [data-mode="${mode}"]`).click();
        const over = await a.evaluate(() => {
          const r = document.querySelector(".standstill")!.getBoundingClientRect();
          const under = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)!;
          const hit = [...document.querySelectorAll(".game button, .game input, .game select")].filter((b) => {
            const q = b.getBoundingClientRect();
            return q.width && q.left < r.right && q.right > r.left && q.top < r.bottom && q.bottom > r.top;
          });
          return { taken: !!under.closest(".standstill"), hit: hit.map((b) => b.textContent), out: r.left < 0 || r.right > innerWidth };
        });
        expect(over, `${width} ${mode}`).toEqual({ taken: false, hit: [], out: false });
      }
      await shot(a, `1-paused-${width}`);
    }
    await a.waitForTimeout(6000); // longer than any notice is up
    await expect(stopped(a)).toBeVisible();
    await goOn(a);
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
    expect(await a.evaluate(() => window.sandtable.store.isHost), "after their own reload as well").toBe(true);
    const [host, guest, name] = [a, b, minsu];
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

  await test.step("the numbers move nothing, with a time limit", async () => {
    await b.keyboard.press("Space");
    for (const page of [a, b]) await paused(page, true);
    await expect(a.locator(".score")).toBeVisible();
    for (const page of [a, b]) await still(page);
  });
  await close();
});

test("a friend who is lost stops the match, and one who leaves does not", async ({ browser }) => {
  // The friend has a browser of their own, as all of it is to freeze.
  const theirs = await browser.browserType().launch();
  const { a, b, close } = await friends(browser, url(8186), theirs);
  await gather(a, b);
  await start(a);
  await runs(b);
  const [minsu, younghee] = ["민수(Fuzaldhas Pact)", "영희(Madrost Compact)"];
  const chip = a.locator(".players .player", { hasText: "영희" });
  const resume = async (page: Page) => {
    await goOn(page);
    await Promise.all([a, b].map((p) => paused(p, false)));
  };
  /** Until it stands still for them, by a clock that does not jump. */
  const lostIn = async (act: () => unknown, text: string) => {
    const from = performance.now();
    await act();
    await expect(stopped(a)).toHaveText(new RegExp(`^${text.replace(/[()]/g, "\\$&")}`), { timeout: 15_000 });
    expect(performance.now() - from, "told within ten seconds").toBeLessThan(10_000);
  };
  const back = async () => {
    await expect(stopped(a)).toContainText(`${younghee}가 돌아왔습니다. 재개를 누르면 이어집니다.`, { timeout: 15_000 });
    await expect(chip.locator(".absent")).toHaveCount(0);
    await expect(stopped(b)).toContainText("내 연결이 끊긴 동안 판을 멈췄습니다.");
    await paused(a, true); // that is up to them
  };

  /** Sends a signal to all processes of their browser. */
  const signals = async () => {
    const cdp = await theirs.newBrowserCDPSession();
    const { processInfo } = await cdp.send("SystemInfo.getProcessInfo");
    return (signal: NodeJS.Signals) => {
      for (const { id } of processInfo) try { process.kill(id, signal); } catch { /* gone meanwhile */ }
    };
  };

  await test.step("a reload is nothing to tell", async () => {
    const seen = await a.evaluateHandle(() => {
      const seen: unknown[] = [];
      window.sandtable.store.subscribe(() => {
        const { paused, players } = window.sandtable.store.status!;
        if (paused || players.length !== 2 || players.some((p) => p.absence)) seen.push(players);
      });
      return seen;
    });
    await b.reload();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await runs(a, 40); // four seconds
    expect(await seen.evaluate((list) => list)).toEqual([]);
    await expect(toast(a, "영희")).toHaveCount(0);
  });

  await test.step("the connection of one goes: the match stops, and says for whom", async () => {
    await lostIn(() => b.context().setOffline(true), younghee);
    await expect(chip.locator(".absent")).toHaveText("끊김", { timeout: 15_000 });
    await expect(stopped(a)).toContainText(`${younghee}의 연결이 끊겨 판을 멈췄습니다. 기다리거나, 재개를 눌러 이어 갈 수 있습니다.`);
    await expect(chip.locator(".absent")).toHaveAttribute("title", /지휘하는 사람 없이 남습니다/);
    await shot(a, "4-lost");
    await a.setViewportSize({ width: 390, height: 760 });
    await shot(a, "4-lost-390");
    await a.setViewportSize({ width: 1280, height: 760 });
    await b.context().setOffline(false);
    await back();
    await shot(a, "5-back");
    await shot(b, "6-was-lost");
    await resume(b);
    await expect(toast(a, `${younghee}가 판을 다시 흐르게 했습니다`)).toBeVisible();
  });

  await test.step("their whole computer freezes, and says nothing more: the same", async () => {
    const all = await signals();
    try {
      await lostIn(() => all("SIGSTOP"), `${younghee}의 응답이 없어 판을 멈췄습니다.`);
      await expect(chip.locator(".absent")).toHaveText("응답 없음");
      await shot(a, "7-silent");
    } finally {
      all("SIGCONT");
    }
    await back();
  });

  await test.step("the other one may go on without them, and hears when they come back", async () => {
    await resume(a);
    await lostIn(() => b.context().setOffline(true), younghee);
    await expect(chip.locator(".absent")).toHaveText("끊김", { timeout: 15_000 });
    await goOn(a);
    await paused(a, false);
    await runs(a, 30);
    await paused(a, false);
    await expect(stopped(a)).toBeHidden();
    await b.context().setOffline(false);
    await expect(toast(a, `${younghee}가 돌아왔습니다`)).toBeVisible({ timeout: 15_000 });
    await expect(toast(a, "영희")).toHaveCount(1);
  });

  await test.step("one leaves by the button, and joins again", async () => {
    await b.waitForFunction(() => window.sandtable.store.joined);
    await b.getByRole("button", { name: "나가기", exact: true }).click();
    await expect(toast(a, `${younghee}가 나갔습니다`)).toBeVisible();
    await expect(chip).toHaveCount(0);
    await shot(a, "8-left");
    await runs(a, 40);
    await paused(a, false);
    await join(b, "영희", "madrost");
    await expect(toast(a, `${younghee}가 들어왔습니다`)).toBeVisible();
    await expect(toast(b, minsu), "who was there already is no news").toHaveCount(0);
  });

  await test.step("their frozen browser is ended: they did not come back before they were gone", async () => {
    const said = await a.evaluateHandle(() => {
      const said: string[] = [];
      const look = () => {
        const text = document.querySelector<HTMLElement>(".standstill:not([hidden])")?.textContent ?? "";
        if (text !== (said.at(-1) ?? "")) said.push(text);
      };
      new MutationObserver(look).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
      return said;
    });
    await runs(a);
    const all = await signals();
    await lostIn(() => all("SIGSTOP"), `${younghee}의 응답이 없어 판을 멈췄습니다.`);
    all("SIGKILL");
    await expect(chip.locator(".absent")).toHaveText("끊김", { timeout: 10_000 });
    await expect(stopped(a)).toContainText(`${younghee}의 연결이 끊겨 판을 멈췄습니다.`);
    await expect(toast(a, "돌아왔습니다")).toHaveCount(0);
    const texts = await said.evaluate((list) => list.filter((text) => text));
    expect(texts.filter((text) => text.includes("돌아왔")), texts.join(" / ")).toEqual([]);
    // It stopped for them once, and not again as the connection went.
    await goOn(a);
    await runs(a, 40);
    await paused(a, false);
  });
  await close();
  await theirs.close();
});

test("a host who was away is the host again when they come back, and all are told who it is", async ({ browser }) => {
  const { a, b, close } = await friends(browser, url(8189));
  const [minsu, younghee] = ["민수(Fuzaldhas Pact)", "영희(Madrost Compact)"];
  const isHost = (page: Page, yes: boolean) => expect.poll(() => page.evaluate(() => window.sandtable.store.isHost), { timeout: 15_000 }).toBe(yes);
  const tag = (page: Page) => page.locator(".players .player", { has: page.locator(".tag", { hasText: "호스트" }) });
  const joined = (page: Page) => page.waitForFunction(() => window.sandtable?.store.joined);

  await test.step("in the lobby: the list shows it", async () => {
    await gather(a, b);
    await a.reload();
    await joined(a);
    await isHost(a, true);
    await isHost(b, false);
    await expect(b.locator(".lobby li", { hasText: "호스트" })).toContainText("민수");
    await expect(a.locator(".lobby button.primary")).toBeVisible();
  });
  await start(a);
  await runs(b);

  await test.step("a reload of the host passes nothing on, and nobody is told", async () => {
    const hosts = await b.evaluateHandle(() => {
      const hosts = new Set<number>();
      window.sandtable.store.subscribe(() => hosts.add(window.sandtable.store.status!.hostFaction));
      return hosts;
    });
    await a.reload();
    await joined(a);
    await runs(b, 40); // four seconds
    expect(await hosts.evaluate((set) => set.size)).toBe(1);
    await isHost(a, true);
    for (const page of [a, b]) await expect(toast(page, "호스트가 됐습니다")).toHaveCount(0);
  });

  await test.step("lost for longer: the friend is the host, and picks the speed", async () => {
    await a.context().setOffline(true);
    await expect(toast(b, "내가 호스트가 됐습니다")).toBeVisible({ timeout: 15_000 });
    await expect(tag(b)).toContainText("영희");
    await expect(b.locator(".renew")).toBeVisible();
    await shot(b, "host-1-passed");
    await goOn(b);
    await b.locator(".speed", { hasText: "3" }).click();
    await expect(b.locator(".speed.active")).toHaveText("3");
  });

  await test.step("they come back, and are the host again", async () => {
    await a.context().setOffline(false);
    await expect(toast(b, `${minsu}가 호스트가 됐습니다`)).toBeVisible({ timeout: 15_000 });
    await shot(b, "host-2-back");
    await isHost(a, true);
    await expect(b.locator(".renew")).toBeHidden();
    await expect(toast(a, "호스트가 됐습니다"), "they never were anything else, as far as they saw").toHaveCount(0);
  });

  await test.step("they leave by the button: it passes at once", async () => {
    await a.getByRole("button", { name: "나가기", exact: true }).click();
    await expect(toast(b, "내가 호스트가 됐습니다")).toBeVisible();
    await join(a, "민수", "fuzaldhas");
    await expect(toast(b, `${minsu}가 호스트가 됐습니다`)).toBeVisible();
    await expect(toast(b, "호스트가 됐습니다")).toHaveCount(1);
    await isHost(a, true);
    // The friend going and coming changes nothing.
    await b.reload();
    await joined(b);
    await isHost(a, true);
    await expect(toast(a, `${younghee}가 호스트`)).toHaveCount(0);
  });

  await test.step("it passed to one who was away as well: they are told as they come back", async () => {
    await b.context().setOffline(true);
    // A browser that is offline may keep the socket open: then they are only not heard from.
    await expect(a.locator(".players .absent")).toHaveText(/끊김|응답 없음/, { timeout: 15_000 });
    await a.getByRole("button", { name: "나가기", exact: true }).click();
    await b.context().setOffline(false);
    await expect(toast(b, "내가 호스트가 됐습니다")).toBeVisible({ timeout: 15_000 });
    await isHost(b, true);
  });
  await close();
});

test("a match begins paused for a friend who reads the guide", async ({ browser }) => {
  const { a, b, close } = await friends(browser, url(8187));
  await gather(a, b);
  const nation = "영희(Madrost Compact)";
  await expect(a.locator(".lobby .reader")).toHaveCount(0);
  await b.locator(".lobby").getByLabel("첫 판 따라 하기").check();
  await expect(a.locator(".lobby li", { hasText: "영희" }).locator(".reader")).toHaveText("따라 하기");
  await start(a);
  await paused(a, true);
  await expect(stopped(a)).toContainText(`${nation}가 첫 판 따라 하기를 읽고 있어 판을 멈춰 두었습니다.`);
  await expect(stopped(b), "the guide says it").toBeHidden();
  await expect(a.locator(".players .player", { hasText: "영희" }).locator(".reader")).toBeVisible();
  await shot(a, "9-reading");
  await shot(b, "10-reader");

  await b.reload();
  await b.waitForFunction(() => window.sandtable?.store.joined);
  await a.waitForTimeout(1000);
  await expect(toast(a, "끝냈습니다"), "a reload does not end it").toHaveCount(0);
  await expect(stopped(a)).toContainText("읽고 있어");

  await b.locator(".guide").getByRole("button", { name: "건너뛰기" }).click();
  await expect(toast(a, `${nation}가 첫 판 따라 하기를 끝냈습니다`)).toBeVisible();
  for (const page of [a, b]) await expect(stopped(page)).toContainText("이제 첫 판 따라 하기를 읽는 사람이 없습니다. 재개를 누르면 시작합니다.");
  await shot(a, "11-read");
  await paused(a, true);
  await goOn(a);
  await runs(b);
  await close();
});

test("a friend who comes late reads how to get a nation of their own, and has one once the host opens a new match", async ({ browser }) => {
  test.setTimeout(180_000);
  const { a, b, close } = await friends(browser, url(8188));
  await join(a, "민수", "france");
  await expect(a.locator(".lobby-fills")).toHaveText("시작하면 빈 나라는 컴퓨터가 맡습니다. 나라를 따로 맡을 사람은 시작하기 전에 들어와야 합니다.");
  await shot(a, "12-lobby");
  await a.setViewportSize({ width: 1280, height: 400 }); // too low for the whole lobby: the button is not under the corps
  await shot(a, "12-lobby-low");
  const bottom = (css: string) => a.locator(css).evaluate((e) => e.getBoundingClientRect().bottom);
  expect(await bottom(".lobby button.primary"), "nothing of it is under the corps").toBeLessThanOrEqual(await bottom(".lobby"));
  await start(a); // one click, and nothing asked
  await a.setViewportSize({ width: 1280, height: 760 });
  await runs(a);
  const waits = a.locator(".mapbar .newcomer");
  await expect(waits, "nobody is there").toBeHidden();

  await b.goto("/");
  const why = b.locator(".join-full");
  await expect(why).toHaveText("판이 이미 시작됐습니다. 민수가 맡은 프랑스에 함께 맡기를 청하면 지금 들어갈 수 있습니다. 나라를 따로 맡으려면 호스트(민수)에게 새 판을 열어 달라고 하세요.");
  const enter = b.getByRole("button", { name: "참가하기" });
  await expect(enter, "they can only ask (late.spec.ts)").toHaveCount(0);
  await b.getByLabel("이름").fill("영희");
  await b.evaluate(() => Object.assign(window, { same: true }));
  await shot(b, "13-late");
  await expect(waits).toBeVisible({ timeout: 10_000 });
  await expect(waits).toHaveText("누군가 들어오려고 기다립니다. 새 판을 열면 들어올 수 있습니다.");

  await test.step("the host is told of it while they have the page open, and not of a reload of their own", async () => {
    await b.goto("about:blank");
    await expect(waits).toBeHidden({ timeout: 10_000 });
    const said = await a.evaluateHandle(() => {
      const said: boolean[] = [];
      window.sandtable.store.subscribe(() => said.push(window.sandtable.store.status!.newcomer));
      return said;
    });
    await runs(a, 30);
    expect(await said.evaluate((list) => list.includes(true))).toBe(false);
    await a.reload();
    await a.waitForFunction(() => window.sandtable?.store.joined);
    await a.waitForTimeout(3000);
    await expect(waits).toBeHidden();
    // Nor of a second tab of their own browser, for as long as the first one sits in the match.
    const second = await a.context().newPage();
    const asked: string[] = [];
    second.on("request", (r) => void (r.url().includes("/api/match") && asked.push(r.url())));
    await second.goto("/");
    await expect(second.locator(".join-full")).toContainText("판이 이미 시작됐습니다.");
    await expect.poll(() => asked.length, { timeout: 15_000 }).toBeGreaterThan(3);
    expect(asked.filter((url) => url.includes("waiting"))).toEqual([]);
    await expect(waits).toBeHidden();
    const seats = () => second.evaluate(async () => (await navigator.locks.query()).held!.length);
    expect(await seats()).toBe(1);
    await a.getByRole("button", { name: "나가기", exact: true }).click();
    await expect.poll(seats, { message: "who leaves sits there no more" }).toBe(0);
    await second.close();
    await join(a, "민수", "france");
    await b.goto("/");
    await expect(waits).toBeVisible({ timeout: 10_000 });
    await b.getByLabel("이름").fill("영희");
    await b.evaluate(() => Object.assign(window, { same: true }));
  });

  await test.step("the button changes nothing of the bar and the map, and lies on nothing", async () => {
    await expect(a.locator(".topbar .renew"), "the bar is as it was without it").toHaveCount(0);
    await a.locator(".pause", { hasText: "일시정지" }).click();
    await paused(a, true);
    for (const width of [390, 640, 700, 780, 781, 800, 1024, 1280, 1366, 1440, 1920]) {
      await a.setViewportSize({ width, height: 760 });
      const { shown, without, under } = await a.evaluate(async () => {
        const renew = document.querySelector<HTMLElement>(".mapbar .renew")!;
        const box = (e: Element) => e.getBoundingClientRect();
        const note = document.querySelector<HTMLElement>(".mapbar .newcomer")!;
        const all = () => [...document.querySelectorAll(".topbar, .topbar > *, canvas.map, .mapbar > :not(.renew, .newcomer)")].map((e) => JSON.stringify(box(e))).join();
        for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
        const shown = all();
        renew.style.display = note.style.display = "none";
        const without = all();
        renew.style.display = note.style.display = "";
        // With the panel of what is selected and a long legend, which the host may have open at any time.
        const [panel, legend] = [".panel", ".legend"].map((css) => document.querySelector<HTMLElement>(css)!);
        const was = [panel!.hidden, legend!.hidden, legend!.innerHTML] as const;
        panel!.hidden = legend!.hidden = false;
        legend!.innerHTML = "<span>전선을 지키는 곳</span>".repeat(12);
        const under = [renew, note].flatMap((mine) => [...document.querySelectorAll(".mapbar > *, .panel, .legend, .topbar, .armybar")].filter((e) => {
          const [o, r] = [box(e), box(mine)];
          return e !== mine && o.width > 0 && o.left < r.right && r.left < o.right && o.top < r.bottom && r.top < o.bottom;
        }));
        // The legend alone, as long as a corps is selected: the note is still there to read.
        panel!.hidden = true;
        if (!box(note).width) under.push(note);
        [panel!.hidden, legend!.hidden, legend!.innerHTML] = was;
        // Where nothing is open, the note is there to read.
        if (!box(note).width || box(note).right > innerWidth) under.push(note);
        return { shown, without, under: under.map((e) => e.className) };
      });
      expect(shown, `${width}`).toBe(without);
      expect(under, `${width}`).toEqual([]);
      await shot(a, `14-map-${width}`);
    }
    // The legends the game shows by itself for as long as the map or the selection stays: the note is there, and on neither.
    // And with what a host reads who was away, which has a button.
    for (const what of ["economy", "corps", "stopped"]) {
      if (what === "economy") await a.locator('.mapmodes [data-mode="economy"]').click();
      if (what === "corps") await a.locator(".army[data-army]").first().click();
      if (what === "stopped") {
        await a.keyboard.press("Escape");
        await goOn(a);
        await a.goto("about:blank");
        await a.waitForTimeout(4000); // one who is back sooner has stopped nothing
        await a.goto("/");
        await expect(a.locator(".banner.stopped")).toBeVisible({ timeout: 15_000 });
        await expect(waits).toBeVisible({ timeout: 10_000 });
      }
      for (const width of [390, 780, 800, 950, 951, 1280, 1300, 1301, 1440]) {
        if (what === "corps" && width <= 950) continue; // its panel, which has buttons, lies there
        await a.setViewportSize({ width, height: 760 });
        await expect(waits, `${what} ${width}`).toBeVisible();
        const on = await waits.evaluate((note) => {
          const r = note.getBoundingClientRect();
          return [...document.querySelectorAll(".legend, .mapbar > :not(.newcomer), .banner, .standstill, .topbar, .armybar")].filter((e) => {
            const o = e.getBoundingClientRect();
            return o.width > 0 && o.left < r.right && r.left < o.right && o.top < r.bottom && r.top < o.bottom;
          }).map((e) => e.className);
        });
        expect(on, `${what} ${width}`).toEqual([]);
        await shot(a, `14-${what}-${width}`);
      }
      if (what !== "stopped") await a.locator('.mapmodes [data-mode="political"]').click();
    }
    await a.setViewportSize({ width: 1280, height: 760 });
    await goOn(a);
    await runs(a); // or the press is still on its way when the network goes, and arrives after it is back
  });

  await test.step("while the host is lost, nobody is sent to their seat", async () => {
    await a.context().setOffline(true);
    await expect(b.locator('.faction[data-key="france"]')).toContainText("끊김 · 민수", { timeout: 20_000 });
    await expect(why, "there is no host to ask").toHaveText("비어 있는 나라는 연결이 끊긴 민수의 자리입니다. 그 사람이 돌아올 수 있으니, 대신 이어서 둘 때에만 앉으세요.");
    await expect(b.getByRole("button", { name: "그만두고 처음으로" }), "it is not for them to end").toBeHidden();
    await expect(b.locator('.faction[aria-checked="true"]'), "nor is it picked").toHaveCount(0);
    await shot(b, "13-host-lost");
    await b.waitForTimeout(3500); // the match stops for one who is away for three seconds: one who is back before that finds it running
    await a.context().setOffline(false);
    await expect(b.locator('.faction[data-key="france"]')).toContainText("함께 맡기", { timeout: 20_000 });
    await goOn(a);
    await runs(a);
  });

  await test.step("the host is asked once, and may think better of it", async () => {
    const key = () => a.evaluate(() => window.sandtable.store.matchKey);
    const was = await key();
    await a.locator(".renew").click();
    await expect(a.locator(".confirm p"), "nobody else is in it").toHaveText("지금 판은 여기서 그만두고 이어서 할 수 없습니다. 기다리던 사람은 대기실에서 들어올 수 있습니다.");
    await shot(a, "14-ask");
    await a.getByRole("button", { name: "이 판을 계속합니다" }).click();
    await runs(a);
    expect(await key()).toBe(was);
    await a.evaluate(() => (window.sandtable as unknown as { announce(text: string, kind: string, ms: number): void }).announce("옛 소식", "info", 60_000));
    await expect(toast(a, "옛 소식")).toBeVisible();
    await a.locator(".renew").click();
    await a.getByRole("button", { name: "새 판을 엽니다" }).click();
    await expect(a.locator(".lobby")).toBeVisible();
    await expect(toast(a, "옛 소식"), "news of the last match").toHaveCount(0);
    expect(await key()).not.toBe(was);
    expect(await a.evaluate(() => window.sandtable.store.status!.players.map((p) => p.name))).toEqual(["민수"]);
    await expect(a.locator(".lobby-over"), "they know").toBeHidden();
  });

  await test.step("the page of the friend lets them in by itself", async () => {
    await expect(why).toHaveText("이제 들어갈 수 있습니다. 나라를 고르세요.");
    await shot(b, "15-open");
    await b.locator('.faction[data-key="italy"]').click();
    await enter.click();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    expect(await b.evaluate(() => "same" in window), "never loaded again").toBe(true);
    await expect(a.locator(".lobby-fills"), "no nation is left for the computer").toBeHidden();
    await start(a);
    await runs(b);
    await expect(b.locator(".renew"), "for the host only").toBeHidden();
  });

  await test.step("the friend is told who opened the next one, and keeps their nation", async () => {
    await a.locator(".renew").click();
    await expect(a.locator(".confirm p")).toContainText("들어와 있는 사람은 모두 나라를 그대로 잡고 대기실로 돌아가며");
    await a.getByRole("button", { name: "새 판을 엽니다" }).click();
    await expect(b.locator(".lobby-over")).toHaveText("민수(프랑스)가 새 판을 열어 대기실로 돌아왔습니다.");
    await expect(b.locator(".lobby li")).toHaveCount(2);
    await shot(b, "16-next");
  });

  await test.step("who comes after the end of a match with the computer is sent to the host as well", async () => {
    await b.getByRole("button", { name: "나가기", exact: true }).click();
    await expect(a.locator(".lobby li .tag", { hasText: "컴퓨터" })).toHaveCount(1);
    await start(a);
    await a.locator(".surrender").click();
    await a.getByRole("button", { name: "항복합니다" }).click();
    await expect(why).toContainText("판이 끝났습니다. 빈 나라가 없어 지금은 들어갈 수 없습니다. 호스트(민수)에게 다시 하기를 눌러 달라고 하세요.");
    await shot(b, "17-ended");
    const waiting = a.locator(".result .newcomer");
    const again = a.getByRole("button", { name: "다시 하기" });
    const at = (await again.boundingBox())!;
    await expect(waiting, "not yet").toBeHidden();
    await expect(waiting).toBeVisible({ timeout: 10_000 });
    expect(await again.boundingBox(), "nothing moves under the pointer").toEqual(at);
    await expect(waiting).toHaveText("누군가 들어오려고 기다립니다. 다시 하기를 누르면 들어올 수 있습니다.");
    await shot(a, "17-ended-host");
    await b.goto("about:blank");
    await expect(waiting).toBeHidden({ timeout: 10_000 });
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
      for (const t of document.querySelectorAll(".toast, .banner.stopped:not([hidden]), .standstill:not([hidden])")) if (!seen.includes(t.textContent!)) seen.push(t.textContent!);
    }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  });
  await join(page, "민수", "france");
  await start(page);
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await page.keyboard.press("Space");
  await runs(page);
  await page.keyboard.press("Space");
  await settled(page);
  await expect(page.locator(".banner:visible")).toHaveCount(0);
  await shot(page, "alone-paused");
  await page.keyboard.press("Space");
  await paused(page, false);
  await page.locator(".speed", { hasText: "4" }).click();
  await runs(page, 10);
  await page.reload();
  await page.waitForFunction(() => window.sandtable?.store.joined);
  await runs(page);
  // Under another name, they are still the one who paused it.
  await page.keyboard.press("Space");
  await paused(page, true);
  await page.getByRole("button", { name: "나가기", exact: true }).click();
  await join(page, "민수2", "france");
  await paused(page, true);
  await expect(stopped(page)).toBeHidden();
  await expect(page.locator(".players .player:not(.opponents)")).toHaveCount(1);
  const seen = await page.evaluate(() => (window as unknown as { seen: string[] }).seen);
  expect(seen.filter((text) => /민수|판을|배속|연결|따라 하기/.test(text))).toEqual([]);
  await test.step("the numbers move nothing, without a time limit", () => still(page));
  await test.step("nor with one where three nations have a score, and can surrender", () => still(page, true));
  await page.context().close();
});
