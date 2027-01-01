// A match that is over is watched again on the whole map (issue #74): two players on the symmetric
// map fight for a few days, one gives up, and both look at it, each at their own moment.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { MatchPhase } from "../src/gen/sandtable/v1/sandtable_pb";
import { arrive, fitted, join } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8144), viewport: { width: 1440, height: 860 } });
test.setTimeout(120_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/issue74-${name}.png` });
const drawn = (page: Page, tick?: number) =>
  page.waitForFunction((tick) => {
    const r = window.sandtable.replay;
    return r?.drawn && (tick === undefined || r.store.tick === tick);
  }, tick);
const ended = (page: Page) => page.waitForFunction((phase) => window.sandtable.store.status?.phase === phase, MatchPhase.ENDED);
const camera = (page: Page) => page.evaluate(() => {
  const { x, y, scale } = window.sandtable.replay!.cam;
  return { x, y, scale };
});
/** Drags the slider to a share of its way. */
async function drag(page: Page, share: number) {
  const slider = page.getByRole("slider", { name: "시간" });
  const box = (await slider.boundingBox())!;
  const at = await slider.evaluate((e) => Number((e as HTMLInputElement).value) / Number((e as HTMLInputElement).max));
  const x = (s: number) => box.x + 8 + (box.width - 16) * s;
  await page.mouse.move(x(at), box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(x((at + share) / 2), box.y + box.height / 2);
  await page.mouse.move(x(share), box.y + box.height / 2);
  await page.mouse.up();
}

test("a match that is over is watched again, without fog", async ({ context }) => {
  const [a, b] = [await context.newPage(), await context.newPage()];
  await arrive(a);
  await expect(a.locator(".faction")).toHaveCount(2);
  const [first, second] = await a.locator(".faction").evaluateAll((f) => f.map((e) => (e as HTMLElement).dataset.key!));
  await join(a, "alice", first);
  await join(b, "bob", second);
  const open = (page: Page) => page.locator(".result .watch");
  /** What the scenario begins with, by the eyes of both sides. */
  const start = await Promise.all([a, b].map((page) => page.evaluate(() => {
    const { divisions } = window.sandtable.store;
    return divisions.filter((d) => d.own).map((d) => [d.id, d.province]);
  })));
  /** What the keys and the mouse change in the game. */
  const game = () => a.evaluate(() => {
    const { cam, army, tool } = window.sandtable;
    return { x: cam.x, y: cam.y, scale: cam.scale, army, tool };
  });
  let left: Awaited<ReturnType<typeof game>>;
  let end = 0;

  await test.step("while it goes on there is no way in", async () => {
    await a.locator(".lobby button.primary").click();
    // In the lobby the page takes no orders, and it is there until the server has answered.
    await expect(a.locator(".lobby")).toBeHidden();
    for (const key of ["1", "2", "3"]) {
      await a.keyboard.press(key);
      await a.keyboard.press("r");
      await fitted(a); // the tools of the corps take room from the map
      const at = await a.evaluate(() => {
        const g = window.sandtable;
        const enemy = g.store.provinces.map((p, id) => ({ id, ...p })).filter((p) => p.controller === 3 - g.store.factionId);
        return g.screenOf(enemy.sort((p, q) => q.factory - p.factory)[0].id)!;
      });
      await a.mouse.click(at.x, at.y);
      await a.locator(".attack").click();
    }
    await a.keyboard.press("Escape");
    await a.locator(".speed", { hasText: "5" }).click();
    await a.waitForFunction(() => window.sandtable.store.tick > 150);
    for (const page of [a, b]) await expect(page.locator(".watch:visible")).toHaveCount(0);
    await b.locator(".surrender").click();
    await b.getByRole("button", { name: "항복합니다" }).click();
    for (const page of [a, b]) await ended(page);
    end = await a.evaluate(() => window.sandtable.store.tick);
  });

  await test.step("it opens at the beginning, with the divisions of both and no fog", async () => {
    left = await game();
    for (const page of [a, b]) {
      await open(page).click();
      await drawn(page, 0);
      const seen = await page.evaluate(() => {
        const { store } = window.sandtable.replay!;
        return {
          at: [1, 2].map((faction) => store.divisions.filter((d) => d.faction === faction).map((d) => [d.id, d.province])),
          fog: store.provinces.filter((p) => !p.visible).length, own: store.divisions.filter((d) => d.own).length,
        };
      });
      expect(seen).toEqual({ at: start, fog: 0, own: 0 });
      await expect(page.locator(".replay-time")).toContainText("1일차");
      await expect(page.locator(".replay .armybar, .replay .topbar")).toHaveCount(0);
      await expect(page.locator(".replay .mapmodes button")).toHaveText(["정치", "지형"]);
    }
    await shot(a, "1-start");
  });

  await test.step("what the paces mean can be read, also where the window is narrow", async () => {
    const { width, height } = a.viewportSize()!;
    for (const narrow of [380, 820, width]) {
      await a.setViewportSize({ width: narrow, height });
      await expect(a.locator(".replay-paces")).toHaveText(/^1초에\s*6시간\s*1일\s*5일\s*20일$/);
      const boxes = await a.locator(".replay-bar > *, .replay-paces > *").evaluateAll((all) => all.map((e) => e.getBoundingClientRect()).map((b) => [b.left, b.right, b.height]));
      expect(Math.min(...boxes.map(([left]) => left)), `${narrow}`).toBeGreaterThanOrEqual(0);
      expect(Math.max(...boxes.map(([, right]) => right)), `${narrow}`).toBeLessThanOrEqual(narrow);
      const middles = await a.locator(".replay-paces > *").evaluateAll((all) => all.map((e) => e.getBoundingClientRect()).map((b) => (b.top + b.bottom) / 2));
      expect(Math.max(...middles) - Math.min(...middles), `${narrow}: in one row`).toBeLessThan(2);
      await shot(a, `paces-${narrow}`);
    }
  });

  await test.step("the bar goes to any moment, each player to their own", async () => {
    await drag(a, 1);
    // The last tick is after the surrender: whose divisions are gone.
    await drawn(a, end);
    expect(await a.evaluate(() => new Set(window.sandtable.replay!.store.divisions.map((d) => d.faction)).size)).toBe(1);
    await drag(a, 0.6);
    await drawn(a);
    const at = await a.evaluate(() => window.sandtable.replay!.store.tick);
    expect(Math.abs(at / end - 0.6)).toBeLessThan(0.05);
    expect(await a.evaluate(() => window.sandtable.replay!.store.divisions.filter((d) => d.faction === 2).length)).toBeGreaterThan(20);
    expect(await b.evaluate(() => window.sandtable.replay!.store.tick)).toBe(0);
    await shot(a, "2-middle");
  });

  await test.step("the keys are the map's and the player's after the bar was dragged", async () => {
    const [tick, before] = [await a.evaluate(() => window.sandtable.replay!.store.tick), await camera(a)];
    await a.keyboard.press("ArrowRight");
    await a.keyboard.press("d");
    await expect.poll(async () => (await camera(a)).x).toBeGreaterThan(before.x);
    expect(await a.evaluate(() => window.sandtable.replay!.replay.target)).toBe(tick);
    for (const key of ["1", "f", "g", "r", "v", "c", "x"]) await a.keyboard.press(key);
    await a.keyboard.press("-");
    await expect(a.locator(".replay-paces .active")).toHaveText("6시간");
    await a.keyboard.press("Space");
    await a.waitForFunction((tick) => window.sandtable.replay!.store.tick > tick + 2, tick);
    await a.keyboard.press("Space");
    await expect(a.locator(".replay .play")).toHaveText("재생");
    await drawn(a);
    // It stands still at the end.
    await drag(a, 0.97);
    await a.locator(".replay-paces button", { hasText: "20일" }).click();
    await a.locator(".replay .play").click();
    await drawn(a, end);
    await expect(a.locator(".replay .play")).toHaveText("재생");
    // Who comes by Tab moves the bar.
    await a.locator(".replay .first").focus();
    await a.keyboard.press("Tab");
    await a.keyboard.press("Tab");
    await a.keyboard.press("ArrowLeft");
    await drawn(a, end - 1);
  });

  await test.step("a province tells who stands there, and goes on telling as time moves", async () => {
    await a.locator(".replay .first").click();
    await drawn(a, 0);
    const [id, province] = start[1][0];
    // Close enough for the counters, with the province in the middle.
    await a.evaluate((province) => {
      const g = window.sandtable.replay!;
      const at = g.screenOf(province);
      const r = document.querySelector(".replay canvas")!.getBoundingClientRect();
      g.cam.pan(r.left + r.width / 2 - at.x, r.top + r.height / 2 - at.y);
    }, province);
    await a.mouse.move(720, 400);
    for (let i = 0; i < 6; i++) await a.mouse.wheel(0, -300);
    const at = await a.evaluate((province) => window.sandtable.replay!.screenOf(province), province);
    // What was there when the button went down counts, though the map moves on before it is up.
    await a.mouse.move(at.x, at.y);
    await a.mouse.down();
    await a.evaluate(() => {
      const g = window.sandtable.replay!;
      g.cam.pan(-400, 0);
    });
    await a.mouse.up();
    await a.evaluate(() => window.sandtable.replay!.cam.pan(400, 0));
    const names = await a.evaluate((province) =>
      window.sandtable.replay!.store.divisions.filter((d) => d.province === province).map((d) => d.name), province);
    expect(names.length).toBeGreaterThan(0);
    await expect(a.locator(".replay-divisions .name")).toHaveText(names);
    await expect(a.locator(".replay-panel h3")).toContainText(`사단 ${names.length}`);
    await expect(a.locator(".replay-divisions .state").first()).toContainText("병력");
    await expect(a.locator(".replay-panel button:not(.close)")).toHaveCount(0);
    await shot(a, "3-province");
    await drag(a, 1);
    await drawn(a, end);
    await expect(a.locator(".replay-panel")).toContainText("부대가 없습니다");
    expect(await a.evaluate((id) => window.sandtable.replay!.store.division(id), id)).toBeUndefined();
    await a.keyboard.press("Escape");
    await expect(a.locator(".replay-panel")).toBeHidden();
  });

  const empty = { x: 60, y: 420 };
  await test.step("the left button moves the map there, and draws a rectangle again in the game", async () => {
    const dragMap = async () => {
      await a.mouse.move(empty.x, empty.y);
      await a.mouse.down();
      await a.mouse.move(empty.x + 60, empty.y + 40, { steps: 3 });
    };
    const before = await camera(a);
    await dragMap();
    await a.mouse.up();
    expect((await camera(a)).x).toBeLessThan(before.x);
    await a.getByRole("button", { name: "그만 보기" }).click();
    await expect(a.locator(".replay")).toHaveCount(0);
    await expect(open(a), "it was the mouse").not.toBeFocused();
    await expect(a.locator(".result h2")).toHaveText("승리");
    expect(await game(), "nothing done there reached the game").toEqual(left);
    await dragMap();
    await expect(a.locator(".marquee")).toBeVisible();
    await a.mouse.up();
    expect((await game()).x).toBe(left.x);
    // The game shows its own last view, not what was watched.
    expect(await a.evaluate(() => window.sandtable.store.tick)).toBe(end);
  });

  await test.step("the host goes on, and the other hears why the watching is over", async () => {
    await expect(b.locator(".replay")).toBeVisible();
    await a.locator(".result .primary").click();
    await expect(b.locator(".replay")).toHaveCount(0);
    await expect(b.locator(".result .next-match")).toContainText("호스트가 새 판을 열었습니다");
    for (const page of [a, b]) await expect(page.locator(".watch:visible")).toHaveCount(0);
  });
});

test("who comes after the end watches it from the lobby, and without an answer is told so", async ({ context, browser }) => {
  const page = await context.newPage();
  await arrive(page);
  const key = await page.locator(".faction").first().getAttribute("data-key");
  await join(page, "carol", key!);
  // The host of the test before has left, and its next match waits in the lobby.
  await page.locator(".lobby button.primary").click();
  await page.waitForFunction(() => window.sandtable.store.tick > 5);
  await page.locator(".surrender").click();
  await page.getByRole("button", { name: "항복합니다" }).click();
  await ended(page);
  await page.close();

  // Another person: this browser knows who played.
  const theirs = await browser.newContext();
  const late = await theirs.newPage();
  await join(late, "dave", key!);
  await expect(late.locator(".result")).toBeHidden();
  await late.locator(".lobby .watch").click();
  await drawn(late, 0);
  await theirs.setOffline(true);
  await drag(late, 0.5);
  const unheard = late.locator(".replay-message:visible", { hasText: "받지 못했습니다" });
  const time = late.locator(".replay-time");
  const start = /^1일차 00시 \//;
  await expect(unheard).toBeVisible();
  await expect(time, "the moment of the map").toHaveText(start);
  await theirs.setOffline(false);
  await drawn(late);
  await expect(unheard).toHaveCount(0);
  await expect(time).not.toHaveText(start);
  await late.locator(".replay .first").click();
  await drawn(late, 0);

  // Nor does it wait for ever for an answer that hangs.
  let hung = 0;
  await late.route("**/api/replay", () => void hung++);
  await drag(late, 0.5);
  await expect(unheard).toBeVisible({ timeout: 8000 });
  await expect(time).toHaveText(start);
  expect(hung).toBeGreaterThan(0);
  await late.unroute("**/api/replay");
  await drawn(late);
  await expect(unheard).toHaveCount(0);
  await expect(time).not.toHaveText(start);

  // A match that does not come out as its record says is not shown.
  await late.getByRole("button", { name: "그만 보기" }).press("Enter");
  await expect(late.locator(".lobby .watch"), "whoever works it by the keyboard goes on from there").toBeFocused();
  await late.route("**/api/replay", (route) => route.fulfill({ contentType: "application/x-protobuf", body: Buffer.from([0x08, 0x0a, 0x10, 0x05, 0x18, 0x01]) }));
  await late.locator(".lobby .watch").click();
  await expect(late.locator(".replay-message:visible", { hasText: "기록과 맞지 않아" })).toBeVisible();
  // Nobody knows who stood there: it does not say that nobody did.
  await late.mouse.click(720, 200);
  await expect(late.locator(".replay-panel")).toBeHidden();
  await expect(late.getByRole("slider", { name: "시간" })).toBeDisabled();
  await shot(late, "4-broken");
  await late.getByRole("button", { name: "그만 보기" }).click();
  await expect(late.locator(".lobby")).toBeVisible();
  await theirs.close();
});
