// The scenes of stage D of issue #37 on the symmetric map: two players play a
// match from the lobby to the end of its time, the result says who gathers
// more, the host opens the next match, and a surrender ends that one at once.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { DefeatCause, MatchPhase } from "../src/gen/sandtable/v1/sandtable_pb";
import { join, largestFactory, settled } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8102", viewport: { width: 1440, height: 860 } });
test.setTimeout(120_000);

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/duel-${name}.png` });
}

/** Every corps is sent to destroy the enemy on the mainland, with the keys and one click each. */
async function attack(page: Page) {
  for (const key of ["1", "2", "3"]) {
    await page.keyboard.press(key);
    await page.keyboard.press("r");
    await expect(page.locator(".queue .edit")).toHaveCount(0);
    // The bar of the corps has made the map smaller by now.
    await page.waitForFunction(() => window.sandtable.drawn);
    const target = await largestFactory(page, await page.evaluate(() => 3 - window.sandtable.store.factionId));
    const at = await page.evaluate((id) => window.sandtable.screenOf(id)!, target);
    await page.mouse.click(at.x, at.y);
    await page.locator(".attack").click();
  }
  await page.keyboard.press("Escape");
}

const ended = (page: Page) =>
  page.waitForFunction((phase) => window.sandtable.store.status?.phase === phase, MatchPhase.ENDED, { timeout: 60_000 });
const result = (page: Page) => page.evaluate(() => window.sandtable.store.status!.result!);

test("a match from the lobby to the end, another, and a surrender", async ({ context }) => {
  const a = await context.newPage();
  const b = await context.newPage();
  const factions = async (page: Page) => page.locator(".faction").evaluateAll((list) => list.map((f) => (f as HTMLElement).dataset.key!));
  await a.goto("/");
  await expect(a.locator(".faction")).toHaveCount(2);
  const [first, second] = await factions(a);
  await join(a, "alice", first);
  await join(b, "bob", second);
  const both = [a, b];

  await test.step("both start alike, and the time that is left shows in the words of the clock", async () => {
    for (const page of both) await expect(page.locator(".remaining")).toHaveText("남은 시간50일");
    const [x, y] = await Promise.all(both.map((page) => page.evaluate(() => {
      const s = window.sandtable.store;
      const own = s.divisions.filter((d) => d.own);
      return { land: s.provinces.filter((p) => p.controller === s.factionId).length, divisions: own.length, ...s.stockpile() };
    })));
    expect(x).toEqual(y);
    expect(x).toMatchObject({ land: 400, divisions: 30 });
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await expect(a.locator(".surrender")).toBeVisible();
    for (const page of both) {
      await expect(page.locator(".toast", { hasText: "시간이 끝날 때 집결이 많은 쪽이 이깁니다" })).toHaveCount(1);
      await expect(page.locator(".score")).toHaveText("집결136:136");
      await expect(page.locator(".gathered")).toBeHidden(); // it is the score now
      await expect(page.locator(".speed.active")).toHaveText("2");
    }
    // The books behind the score are those of now, not of the lobby.
    await expect.poll(() => a.evaluate(() => {
      const { potential } = window.sandtable.store.books;
      const title = document.querySelector<HTMLElement>(".score")!.title;
      return potential > 0 && title.includes(`온전히 돌면 ${Math.floor(potential).toLocaleString("ko-KR")}`);
    })).toBe(true);
  });

  await test.step("points that decide nothing are not on the map", async () => {
    const drawn = await a.evaluate(() => {
      const g = window.sandtable as unknown as {
        renderer: { width: number; height: number; draw(...args: unknown[]): void };
        store: { static: { provinces: { vp: number }[]; timeLimit: number } };
        geometry: { sites: { x: number; y: number }[]; spacing: number[] };
        cam: { x: number; y: number; scale: number };
        hl: object;
      };
      const st = g.store.static;
      const { fillText } = CanvasRenderingContext2D.prototype;
      // A province with points, in the middle of the map and large enough for the number.
      const at = st.provinces.findIndex((p) => p.vp > 0);
      const view = { ...g.cam };
      g.cam.scale = 80 / g.geometry.spacing[at];
      g.cam.x = g.geometry.sites[at].x - g.renderer.width / 2 / g.cam.scale;
      g.cam.y = g.geometry.sites[at].y - g.renderer.height / 2 / g.cam.scale;
      const count = (timeLimit: number) => {
        const texts: string[] = [];
        CanvasRenderingContext2D.prototype.fillText = function (t: string) { texts.push(t); };
        const limit = st.timeLimit;
        st.timeLimit = timeLimit;
        g.renderer.draw(g.store, g.cam, g.hl, performance.now());
        st.timeLimit = limit;
        CanvasRenderingContext2D.prototype.fillText = fillText;
        return texts.filter((t) => t === String(st.provinces[at].vp)).length;
      };
      const counts = { timed: count(1200), untimed: count(0) };
      Object.assign(g.cam, view);
      return counts;
    });
    expect(drawn.timed).toBe(0);
    expect(drawn.untimed).toBeGreaterThan(0);
  });

  await test.step("the time runs out", async () => {
    await attack(a);
    await attack(b);
    await a.locator(".speed", { hasText: "5" }).click();
    await a.waitForFunction(() => window.sandtable.store.tick > 500);
    await expect(a.locator(".remaining .value")).toHaveText(/^\d+일( \d+시간)?$/);
    await shot(a, "1-remaining");
    // What is lost is told while it happens.
    await expect(a.locator(".toast.link", { hasText: /소멸|빼앗김/ }).first()).toBeVisible({ timeout: 30_000 });
    await shot(a, "1-lost");
    for (const page of both) await ended(page);
    const [x, y] = await Promise.all(both.map(result));
    expect(x).toEqual(y);
    expect(await a.evaluate(() => window.sandtable.store.tick)).toBe(1200);
    const [p, q] = x.factions;
    expect(x.winner).toBe(p.gathered === q.gathered ? 0 : p.gathered > q.gathered ? p.factionId : q.factionId);
    const texts = async (page: Page) => (await page.locator(".score").textContent())!.replace("집결", "").split(":");
    expect(await texts(b)).toEqual((await texts(a)).reverse());
    const told = await Promise.all(both.map((page) => page.evaluate(() => window.sandtable.store.scores)));
    expect(told).toEqual([[p.gathered, q.gathered], [p.gathered, q.gathered]]);
    const verdict = (mine: number) => (x.winner === 0 ? "무승부" : x.winner === mine ? "승리" : "패배");
    for (const [i, page] of both.entries()) {
      await expect(page.locator(".result h2")).toHaveText(verdict(i + 1));
      const gathered = Math.floor(p.gathered + 1e-6).toLocaleString("ko-KR");
      await expect(page.locator(".result tbody tr").first()).toContainText(`${gathered}/시간${p.lost}`);
      await expect(page.locator(".surrender")).toBeHidden();
      await expect(page.locator(".remaining")).toContainText("끝남");
    }
    await shot(a, "2-result");
    await shot(b, "2-result-other");
    // What was sent too late does not count: the match stands still.
    await b.keyboard.press("1");
    await b.locator(".cancel").click({ force: true });
    await expect.poll(() => b.evaluate(() => window.sandtable.store.tick)).toBe(1200);
  });

  await test.step("the map can be looked at behind the result, and only the host goes on", async () => {
    await a.getByRole("button", { name: "지도 보기" }).click();
    await expect(a.locator(".result table")).toBeHidden();
    await a.getByRole("button", { name: "결과 보기" }).click();
    await expect(b.locator(".result .primary")).toBeHidden();
    await expect(b.locator(".result")).toContainText("호스트가 다시 하기를 누르면");
  });

  await test.step("the host opens a new match, with nothing left of the old one", async () => {
    await a.keyboard.press("1");
    await a.locator(".result .primary").click();
    for (const page of both) {
      await expect(page.locator(".lobby")).toBeVisible();
      await expect(page.locator(".result")).toBeHidden();
      const state = await page.evaluate(() => {
        const s = window.sandtable.store;
        const orders = s.armies.reduce((n, army) => n + army.queue.length, 0);
        return { tick: s.tick, own: s.divisions.filter((d) => d.own).length, orders, army: window.sandtable.army };
      });
      expect(state).toEqual({ tick: 0, own: 30, orders: 0, army: 0 });
      await expect(page.locator(".speed.active")).toHaveText("2");
      await expect(page.locator(".score")).toHaveText("집결136:136");
    }
    await shot(a, "3-again");
    await a.locator(".lobby button.primary").click();
    await b.waitForFunction(() => window.sandtable.store.tick > 5);
  });

  await test.step("a surrender is asked twice, and ends the match at once", async () => {
    await b.locator(".surrender").click();
    await expect(b.locator(".confirm")).toContainText("되돌릴 수 없습니다");
    // A click on the text takes the focus, and the keys still do not reach the map.
    await b.locator(".confirm p").click();
    await b.keyboard.press("1");
    await b.keyboard.press("Space");
    await b.keyboard.press("Escape");
    await expect(b.locator(".confirm")).toBeHidden();
    const at = await b.evaluate(() => window.sandtable.store.tick);
    await b.waitForFunction((tick) => window.sandtable.store.tick > tick + 2, at);
    expect(await b.evaluate(() => window.sandtable.army)).toBe(0);
    // The question goes when the match ends under it.
    await a.locator(".surrender").click();
    await expect(a.locator(".confirm")).toBeVisible();
    expect(await b.evaluate(() => window.sandtable.store.status!.defeats)).toEqual([]);
    await b.locator(".surrender").click();
    await shot(b, "4-ask");
    await b.getByRole("button", { name: "항복합니다" }).click();
    for (const page of both) await ended(page);
    expect((await result(a)).winner).toBe(1);
    expect(await a.evaluate(() => window.sandtable.store.status!.defeats)).toMatchObject([{ factionId: 2, cause: DefeatCause.SURRENDERED }]);
    await expect(a.locator(".confirm")).toBeHidden();
    await expect(a.locator(".result h2")).toHaveText("승리");
    await expect(b.locator(".result h2")).toHaveText("패배");
    await expect(b.locator(".result tbody tr").nth(1)).toContainText("항복");
    await shot(b, "4-surrendered");
  });
});

test("a paused match takes the surrender when it goes on", async ({ context }) => {
  const a = await context.newPage();
  await a.goto("/");
  const key = await a.locator(".faction").first().getAttribute("data-key");
  await join(a, "carol", key!);
  // The match of the test before has ended; its host has left.
  await a.locator(".result .primary").click();
  await a.locator(".lobby button.primary").click();
  await a.locator(".pause").click();
  await settled(a);
  await a.locator(".surrender").click();
  await a.getByRole("button", { name: "항복합니다" }).click();
  await expect(a.locator(".toast", { hasText: "다시 흐르면" })).toBeVisible();
  await expect(a.locator(".surrender")).toBeDisabled();
  expect(await a.evaluate(() => window.sandtable.store.status!.defeats)).toEqual([]);
  await a.locator(".pause").click();
  await ended(a);
  await expect(a.locator(".result h2")).toHaveText("패배");
});
