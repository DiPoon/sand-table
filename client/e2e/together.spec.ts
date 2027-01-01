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

test("a friend who comes late reads why they cannot join, and joins once the host opens a new match", async ({ browser }) => {
  const { a, b, close } = await friends(browser, url(8188));
  await join(a, "민수", "france");
  await expect(a.locator(".lobby-fills")).toHaveText("시작하면 빈 나라는 상대가 맡습니다. 같이 할 사람은 시작하기 전에 들어와야 합니다.");
  await shot(a, "12-lobby");
  await a.setViewportSize({ width: 1280, height: 400 }); // too low for the whole lobby: the button is not under the corps
  await shot(a, "12-lobby-low");
  const bottom = (css: string) => a.locator(css).evaluate((e) => e.getBoundingClientRect().bottom);
  expect(await bottom(".lobby button.primary"), "nothing of it is under the corps").toBeLessThanOrEqual(await bottom(".lobby"));
  await start(a); // one click, and nothing asked
  await a.setViewportSize({ width: 1280, height: 760 });
  await runs(a);

  await b.goto("/");
  const why = b.locator(".join-full");
  await expect(why).toContainText("판이 이미 시작됐습니다. 빈 나라가 없어 지금은 들어갈 수 없습니다. 호스트(민수)에게 새 판을 열어 달라고 하세요.");
  const enter = b.getByRole("button", { name: "참가하기" });
  await expect(enter).toBeDisabled();
  await b.getByLabel("이름").fill("영희");
  await b.evaluate(() => Object.assign(window, { same: true }));
  await shot(b, "13-late");

  await test.step("the button moves neither of those beside it, however wide the window is", async () => {
    await a.locator(".pause", { hasText: "일시정지" }).click(); // the next step is for the numbers
    await paused(a, true);
    for (let width = 360; width <= 1480; width += 40) {
      await a.setViewportSize({ width, height: 760 });
      const [shown, without] = await a.evaluate(async () => {
        const renew = document.querySelector<HTMLElement>(".renew")!;
        const at = () => [".surrender", ".leave"].map((c) => document.querySelector(c)!.getBoundingClientRect()).map(({ x, y }) => `${x} ${y}`).join(", ");
        for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
        const shown = at();
        renew.style.display = "none";
        const without = at();
        renew.style.display = "";
        return [shown, without];
      });
      expect(shown, `${width}`).toBe(without);
      if ([400, 800, 1000, 1120].includes(width)) await shot(a, `14-bar-${width}`);
    }
    await a.setViewportSize({ width: 1280, height: 760 });
    await goOn(a);
  });

  await test.step("no number of the bar moves anything as it changes, at any width", async () => {
    await a.locator(".pause", { hasText: "일시정지" }).click();
    await paused(a, true);
    const widths = [...Array.from({ length: 16 }, (_, i) => 360 + 40 * i), ...Array.from({ length: 41 }, (_, i) => 1000 + 10 * i)];
    for (const width of widths) {
      await a.setViewportSize({ width, height: 760 });
      const [low, high, high2, low2] = await a.evaluate(async () => {
        const game = window.sandtable as unknown as { store: Record<string, unknown>; topbar: { update(...args: unknown[]): void } };
        const { store, topbar } = game;
        const { books } = store;
        const show = async (made: number, potential: number, spent: number, stock: number, share: string) => {
          store.books = { potential, made, repaired: spent, built: 0, mustered: 0, wasted: 0 };
          store.stockpile = () => ({ stock, storage: 1_000_000 }); // over that of the class
          topbar.update(store, "open", false, true);
          document.querySelector(".standing .value")!.textContent = share; // until the next update
          for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
          const items = [...document.querySelectorAll<HTMLElement>(".topbar, .topbar > *, .economy > *")].map((e) => e.getBoundingClientRect());
          return { at: items.map(({ x, y, width, height }) => `${x} ${y} ${width} ${height}`).join(", "), text: document.querySelector(".economy")!.textContent };
        };
        const few = () => show(0, 0, 0, 0, "9%");
        const many = () => show(1234, 5678, 9876, 987_654, "100%");
        const seen = [await few(), await many(), await many(), await few()];
        store.books = books;
        delete store.stockpile;
        topbar.update(store, "open", false, true);
        return seen;
      });
      expect(low!.text).toMatch(/\+0.*−0/);
      expect(high!.text).toMatch(/\d{3},\d{3}.*\+1,234 \/ 5,678.*−9,876/);
      for (const other of [high, high2, low2]) expect(other!.at, `${width}`).toBe(low!.at);
    }
    await a.setViewportSize({ width: 1280, height: 760 });
    await goOn(a);
  });

  await test.step("while the host is lost, nobody is sent to their seat", async () => {
    await a.context().setOffline(true);
    await expect(b.locator('.faction[data-key="france"]')).toContainText("끊김 · 민수", { timeout: 20_000 });
    await expect(why).toContainText("새 판을 열어 달라고 하세요.");
    await shot(b, "13-host-lost");
    await a.context().setOffline(false);
    await expect(b.locator('.faction[data-key="france"]')).toContainText("민수 사용 중", { timeout: 20_000 });
    await goOn(a);
    await runs(a);
  });

  await test.step("the host is asked once, and may think better of it", async () => {
    const key = () => a.evaluate(() => window.sandtable.store.matchKey);
    const was = await key();
    await a.locator(".renew").click();
    await expect(a.locator(".confirm p"), "nobody else is there").toHaveText("지금 판은 여기서 그만두고 이어서 할 수 없습니다.");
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
    await expect(a.locator(".lobby li .tag", { hasText: "상대" })).toHaveCount(1);
    await start(a);
    await a.locator(".surrender").click();
    await a.getByRole("button", { name: "항복합니다" }).click();
    await expect(why).toContainText("판이 끝났습니다. 빈 나라가 없어 지금은 들어갈 수 없습니다. 호스트(민수)에게 다시 하기를 눌러 달라고 하세요.");
    await shot(b, "17-ended");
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
  await page.context().close();
});
