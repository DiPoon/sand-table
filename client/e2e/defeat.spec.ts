// A nation beaten to the end on the map of Europe (issue #46, piece C), while
// the match runs: Germany sends every corps at Poland, Poland surrenders once
// most of its factories are gone, and the corner it still held is Germany's.
// Everybody is told, Poland's player sees the result, and the others play on.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { DefeatCause } from "../src/gen/sandtable/v1/sandtable_pb";
import { applied, clickCell, join, pause, redrawn, resume, stroke, written } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: process.env.SANDTABLE_URL ?? url(8108), viewport: { width: 1280, height: 760 } });

async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/defeat-${name}.png` });
}

/** How many provinces a faction holds, and the levels of its factories together. */
const holdings = (page: Page, faction: number) => page.evaluate((faction) => {
  const own = window.sandtable.store.provinces.filter((p) => p.controller === faction);
  return { land: own.length, factories: own.reduce((n, p) => n + p.factory, 0) };
}, faction);

/** What one frame writes on the map: names of provinces, and bare numbers that are not of divisions. */
async function onMap(page: Page) {
  const known = new Set(await page.evaluate(() => window.sandtable.store.static!.provinces.map((p) => p.name)));
  const texts = await written(page);
  return {
    names: texts.filter(({ text }) => known.has(text)).map(({ text }) => text),
    numbers: texts.filter(({ text, of }) => of !== "stack" && /^\d+$/.test(text)),
  };
}

test("a nation that lost most of its factories surrenders, and its last corner changes hands", async ({ page }) => {
  test.setTimeout(300_000);
  const poland = await page.context().newPage();
  const danube = await page.context().newPage();
  await join(page, "alice", "germany");
  await join(poland, "bob", "poland");
  await join(danube, "carol", "danube");
  const all = [page, poland, danube];
  await page.locator(".lobby button.primary").click();
  for (const p of all) await expect(p.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const id = await page.evaluate(() => Object.fromEntries(window.sandtable.store.static!.factions.map((f) => [f.key, f.id])));
  const start = { germany: await holdings(page, id.germany), poland: await holdings(page, id.poland) };

  await test.step("the whole map names its largest cities and numbers nothing", async () => {
    const { names, numbers } = await onMap(page);
    expect(numbers).toEqual([]);
    for (const city of ["런던", "파리", "베를린", "모스크바"]) expect(names).toContain(city);
    expect(names.length).toBeLessThanOrEqual(12);
    await shot(page, "1-cities");
    // As far out as it goes, the great cities keep their names and the small ones lose theirs.
    const back = await page.evaluate(() => {
      const { cam } = window.sandtable;
      const before = { x: cam.x, y: cam.y, scale: cam.scale };
      cam.zoomAt({ x: 640, y: 320 }, 0.01);
      return before;
    });
    const far = await onMap(page);
    for (const city of ["런던", "파리", "베를린", "모스크바"]) expect(far.names).toContain(city);
    const least = await page.evaluate((names) => {
      const { static: st, provinces } = window.sandtable.store;
      return Math.min(...names.map((name) => provinces[st!.provinces.findIndex((p) => p.name === name)].factory));
    }, far.names);
    expect(least).toBeGreaterThanOrEqual(7);
    await page.screenshot({ path: "test-results/screens/defeat-1-far.png" });
    await page.evaluate((view) => Object.assign(window.sandtable.cam, view), back);
  });

  await test.step("every corps destroys Poland", async () => {
    const target = await page.evaluate((poland) => {
      const g = window.sandtable;
      const { provinces } = g.store;
      const clear = (p: number) => {
        const at = g.screenOf(p)!;
        return g.probe(at.x, at.y).province === p && document.elementFromPoint(at.x, at.y) instanceof HTMLCanvasElement;
      };
      return provinces.findIndex((p, i) => p.controller === poland && p.factory === 0 && clear(i));
    }, id.poland);
    const corps = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
    for (const [nth, army] of corps.entries()) {
      await page.keyboard.press(String(nth + 1));
      await page.keyboard.press("r");
      await redrawn(page);
      await clickCell(page, target);
      expect((await applied(page, army)).queue[0].nations).toEqual([id.poland]);
      await page.locator(".attack").click();
    }
    await page.keyboard.press("Escape");
    await shot(page, "2-orders");
  });

  // Someone is in the middle of painting an area when it happens.
  const painted = await danube.evaluate(() => {
    const g = window.sandtable;
    const s = g.store;
    const clear = (p: number) => {
      const at = g.screenOf(p)!;
      return g.probe(at.x, at.y).province === p && document.elementFromPoint(at.x, at.y) instanceof HTMLCanvasElement;
    };
    const own = s.provinces.flatMap((p, i) => (p.own && clear(i) ? [i] : []));
    const from = own.find((p) => s.static!.neighbours[p].some((q) => own.includes(q)))!;
    return [from, s.static!.neighbours[from].find((q) => own.includes(q))!];
  });

  // The staff of a page gives its orders when it gets to it, so that no two runs of this war are the same: as a rule about a third
  // of Poland is left when it falls, but it can be that its last city is the last it has.
  let why = "";
  let left = 0;
  await test.step("Poland surrenders, and the land it has left is Germany's", async () => {
    await danube.keyboard.press("1");
    await danube.keyboard.press("g");
    await redrawn(danube);
    await stroke(danube, painted[0], painted[1]);
    // How far Poland is from that is told all the way, and never that it is there before it is.
    await page.locator(".standing").click();
    const line = page.locator('.nations li[data-key="poland"]');
    await expect(line).toContainText("100%");
    await page.evaluate(() => {
      const seen: string[] = ((window as unknown as { seen: string[] }).seen = []);
      const list = document.querySelector(".nations ul")!;
      new MutationObserver(() => {
        const text = list.querySelector('[data-key="poland"]')?.textContent ?? "";
        if (text !== seen.at(-1)) seen.push(text);
      }).observe(list, { childList: true, subtree: true });
    });
    await resume(page);
    await page.waitForFunction((poland) => window.sandtable.store.status!.defeats.some((d) => d.factionId === poland), id.poland, { timeout: 240_000 });
    await pause(page);
    await expect(line).toContainText("졌습니다");
    await expect(page.locator(".standing .value")).toHaveText("100% 이상"); // Germany's own, with what it took
    const seen = await page.evaluate(() => (window as unknown as { seen: string[] }).seen);
    const shares = seen.flatMap((text) => /(\d+)%항복까지 (\d+)레벨/.exec(text)?.slice(1).map(Number) ?? []);
    expect(shares.length).toBeGreaterThan(4);
    for (let i = 0; i < shares.length; i += 2) {
      expect(shares[i]).toBeGreaterThanOrEqual(20);
      expect(shares[i + 1]).toBeGreaterThan(0);
    }
    await shot(page, "3-nations");
    await page.locator(".nations-close").click();
    const [fall] = await page.evaluate(() => window.sandtable.store.status!.defeats);
    ({ left } = fall);
    expect(fall).toMatchObject({ factionId: id.poland, heir: left ? id.germany : 0 });
    // As a rule too few factories are left first. The war goes a little differently with each tick an
    // order takes, and the last cities can fall together with the last divisions.
    expect([DefeatCause.OVERRUN, DefeatCause.DESTROYED]).toContain(fall.cause);
    if (fall.cause === DefeatCause.OVERRUN) expect(shares.at(-2)).toBeLessThan(45);
    why = fall.cause === DefeatCause.OVERRUN ? "생산 시설을 거의 다 잃고 항복했습니다." : "땅에 선 사단과 생산 시설이 하나도 남지 않았습니다. 군함과 바다 위의 사단은 세지 않습니다.";
    console.log(`Poland fell at tick ${await page.evaluate(() => window.sandtable.store.tick)} with ${left} of ${start.poland.land} provinces left`);
    for (const p of all) {
      await p.waitForFunction((poland) => !window.sandtable.store.provinces.some((v) => v.controller === poland), id.poland);
      expect(await p.evaluate((poland) => window.sandtable.store.divisions.filter((d) => d.faction === poland).length, id.poland)).toBe(0);
    }
    const now = await holdings(page, id.germany);
    expect(now.land).toBeGreaterThanOrEqual(start.germany.land + left);
    expect(now.factories).toBeGreaterThanOrEqual(start.germany.factories + start.poland.factories * 0.8);
    const news = (land: string) => `폴란드·발트 — ${why}${left ? ` 남은 땅 ${left}칸${land}` : ""}`;
    await expect(page.locator(".toast", { hasText: "폴란드·발트 —" })).toHaveText(news("을 넘겨받았습니다."));
    await expect(danube.locator(".toast", { hasText: "폴란드·발트 —" })).toHaveText(news("이 독일에 넘어갔습니다."));
    await shot(page, "3-surrendered");
    await shot(danube, "3-told");
  });

  await test.step("the area being painted is still in hand", async () => {
    await danube.mouse.up();
    await expect.poll(() => danube.evaluate(() => {
      const [first] = window.sandtable.store.corps();
      return window.sandtable.ordersOf(first.id)!.queue.at(-1)?.targets.length ?? 0;
    })).toBeGreaterThanOrEqual(2);
  });

  await test.step("its player sees the result, and the others play on", async () => {
    await expect(poland.locator(".result")).toBeVisible();
    await expect(poland.locator(".result h2")).toHaveText("패배");
    await expect(poland.locator(".result")).toContainText(why);
    await expect(poland.locator(".result")).toContainText(left ? `남은 땅 ${left}칸이 독일에 넘어갔습니다.` : why);
    if (!left) await expect(poland.locator(".result")).not.toContainText("남은 땅");
    await expect(poland.locator(".result")).toContainText("나머지 나라가 판을 이어 갑니다.");
    await expect(poland.locator(".watch:visible")).toHaveCount(0); // the whole map is for when it is over
    await shot(poland, "4-result");
    await expect(page.locator(".result")).toBeHidden();
    const at = await page.evaluate(() => window.sandtable.store.tick);
    await resume(page);
    await page.waitForFunction((t) => window.sandtable.store.tick > t + 5, at);
    await pause(page);
  });

  await test.step("the corps sent at Poland are done, and go nowhere else", async () => {
    const left = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.queue.length));
    expect(left.every((n) => n === 0)).toBe(true);
    await page.keyboard.press("1");
    await shot(page, "5-over");
  });
});
