// The cards of the corps at the bottom: nothing on them is cut off without a word, and the one that is picked is in view.

import { expect, type Page, test } from "@playwright/test";
import { ProductionProgress, Wait } from "../src/gen/sandtable/v1/staff_pb";
import { join, pause, resume, settled, shot } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8173), viewport: { width: 1440, height: 860 } });

const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const ids = (page: Page) => page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));

test("the cards say all there is to say, and the one that is picked is in view", async ({ page }) => {
  page.setDefaultTimeout(20_000);
  await join(page, "alice", "germany");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);

  await test.step("nine corps, of which the last are out of view", async () => {
    const n = (await ids(page)).length;
    const spare = await page.evaluate(() => {
      const { store } = window.sandtable;
      return store.divisions.filter((d) => d.own && !store.isShip(d)).map((d) => d.id).slice(0, 9);
    });
    for (const id of spare.slice(n)) {
      await page.evaluate((id) => {
        const g = window.sandtable;
        g.selected.clear();
        g.selected.add(id);
      }, id);
      await page.keyboard.press("Control+9");
    }
    await resume(page);
    await expect.poll(() => ids(page)).toHaveLength(9);
    await pause(page);
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
  });

  await test.step("what stands on a card is not cut off, and what has no room ends in dots", async () => {
    const corps = await ids(page);
    // The longest there is to say: a corps gathers with some left behind, comes first, and raises nothing.
    await page.evaluate(([id, apart, noHub]) => {
      const { store } = window.sandtable;
      const army = store.army(id)!;
      Object.assign(army, { destination: 1, wait: apart });
      store.production = { ...store.production, receivers: [{ army: id, progress: noHub } as never] };
      store.supply = { ...store.supply, favored: [id] };
      window.sandtable["updateArmies"]();
    }, [corps[1], Wait.APART, ProductionProgress.NO_HUB] as const);
    const box = card(page, corps[1]);
    await expect(box.locator(".army-receives")).toHaveText("새 사단 막힘");
    const cut = () => box.evaluate((b) => [...b.querySelectorAll<HTMLElement>(".army-lead > *, .army-line > *")]
      .filter((e) => e.scrollWidth > e.clientWidth || e.getBoundingClientRect().right > b.getBoundingClientRect().right).map((e) => e.textContent));
    await shot(page, "cards-1440");
    expect(await cut()).toEqual([]);
    await expect(box).toHaveAttribute("title", /^제2군단 · 군단장 없음 · 균형 · 새 사단 막힘 · 사단 \d+ · .+ · 먼저$/);
    // A longer word yet: it ends in dots within the card, and is whole in the hint.
    const dots = await box.locator(".army-line > :nth-child(2)").evaluate((e) => {
      e.textContent = "아주 긴 말이 여기에 들어가면 카드에 자리가 없습니다";
      return { style: getComputedStyle(e).textOverflow, over: e.scrollWidth > e.clientWidth, out: e.getBoundingClientRect().right > e.closest(".army")!.getBoundingClientRect().right };
    });
    expect(dots).toEqual({ style: "ellipsis", over: true, out: false });
  });

  await test.step("a digit brings its card into view on a narrow screen, and it stays there while the match goes on", async () => {
    await page.setViewportSize({ width: 1024, height: 768 });
    const corps = await ids(page);
    for (const n of [9, 1, 6, 9, 4]) {
      await page.keyboard.press(String(n));
      await expect(card(page, corps[n - 1]), `corps ${n}`).toBeInViewport({ ratio: 0.95 });
    }
    // With a wider screen it is another place, and back.
    await page.keyboard.press("9");
    await page.setViewportSize({ width: 1440, height: 860 });
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    await page.setViewportSize({ width: 1024, height: 768 });
    await expect(card(page, corps[8])).toBeInViewport({ ratio: 0.95 });
    // What it waits for, below its orders, may be longer than the window: it ends in dots there, and is whole in the hint.
    const line = await page.locator(".summary-line").evaluate((e) => {
      const said = document.createElement("span");
      said.textContent = "아주 긴 말이 여기에 들어가면 자리가 없습니다 · ".repeat(6);
      e.replaceChildren(said);
      return { style: getComputedStyle(e).textOverflow, over: e.scrollWidth > e.clientWidth, out: e.getBoundingClientRect().right > innerWidth };
    });
    expect(line).toEqual({ style: "ellipsis", over: true, out: false });
    await resume(page);
    await page.waitForFunction((t) => window.sandtable.store.tick > t + 5, await page.evaluate(() => window.sandtable.store.tick));
    await expect(card(page, corps[8])).toBeInViewport({ ratio: 0.95 });
    await pause(page);
    await shot(page, "cards-1024");
    // A field army is founded: all cards are built anew, and its frame pushes the one that is in view aside.
    const send = (cmd: object) => page.evaluate((cmd) => void window.sandtable["sendToArmy"](cmd as never), cmd);
    const found = async (corps: number) => {
      await send({ case: "createField", value: { armyId: corps } });
      await expect.poll(() => page.evaluate((id) => window.sandtable.store.army(id)!.parent, corps)).not.toBe(0);
      await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    };
    await found(corps[1]);
    await expect(card(page, corps[8])).toBeInViewport({ ratio: 0.95 });
    // Looked for elsewhere by hand, the same digit brings it back.
    await card(page, corps[8]).evaluate((b) => b.closest<HTMLElement>(".card-row")!.scrollTo({ left: 0 }));
    await expect(card(page, corps[8])).not.toBeInViewport({ ratio: 0.95 });
    // It stays there when all of them are built anew for another field army, and when a line comes to a card or goes, which makes
    // them higher or lower.
    const bar = page.locator(".army-cards");
    const own = card(page, corps[1]).locator(".army-own");
    const high: number[] = [];
    const stays = async () => {
      await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
      high.push((await bar.boundingBox())!.height);
      await expect(card(page, corps[8])).not.toBeInViewport({ ratio: 0.95 });
    };
    await found(corps[2]);
    await stays();
    await send({ case: "moveArmy", value: { armyId: corps[1], destination: await page.evaluate((id) => {
      const { store } = window.sandtable;
      return store.divisions.find((d) => d.own && d.army !== id && !store.isShip(d))!.province;
    }, corps[1]), append: false } });
    await expect(own).toHaveText("독자 명령");
    await stays();
    await send({ case: "cancelOrders", value: { armyId: corps[1] } });
    await expect(own).toHaveCount(0);
    await stays();
    expect(high[1]).toBeGreaterThan(high[0]);
    expect(high[2]).toBe(high[0]);
    await page.waitForTimeout(700);
    await page.keyboard.press("9");
    await expect(card(page, corps[8])).toBeInViewport({ ratio: 0.95 });
  });
  await page.keyboard.press("Escape");
});
