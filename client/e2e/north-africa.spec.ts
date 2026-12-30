// The map of one theater (issue #269): two nations, one front between them, and all of it on one screen, near enough to pick a
// division and send it. Whoever plays alone is attacked: the other nation is led by an opponent. What is destroyed is told (issue #291).
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { clickCell, fitted, focus, join, pause, redrawn, run } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of North Africa on its own server");
test.use({ baseURL: url(8182), viewport: { width: 1440, height: 900 } });

const shot = async (page: Page, name: string) => {
  await page.screenshot({ path: `test-results/screens/north-africa-${name}.png` });
};

/** The own provinces that touch the enemy, and those of them that are on the map and under nothing. */
const front = (page: Page) => page.evaluate(() => {
  const g = window.sandtable;
  const { store } = g;
  const { neighbours } = store.static!;
  const other = (p: number) => { const by = store.provinces[p].controller; return by !== 0 && by !== store.factionId; };
  const all = store.provinces.flatMap((p, at) => (p.controller === store.factionId && neighbours[at].some(other) ? [at] : []));
  return { all, open: all.filter((p) => {
    const at = g.screenOf(p);
    return at && document.elementFromPoint(at.x, at.y) instanceof HTMLCanvasElement;
  }) };
});

test("the whole front is on one screen, a division there is picked and sent, the opponent attacks, and what is destroyed is told", async ({ page }) => {
  test.setTimeout(240_000);
  await page.goto("/");
  await expect(page.locator(".faction")).toHaveCount(2);
  await shot(page, "1-nations");
  await join(page, "alice", "france");
  await expect(page.locator(".lobby li.opponent")).toHaveCount(1);
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await fitted(page);
  await redrawn(page);
  await shot(page, "2-start");

  // Nothing at the bottom lies over the map, on screens of any size, until the player moves it.
  for (const [width, height] of [[1920, 1080], [1024, 768], [1440, 900]]) {
    await page.setViewportSize({ width, height });
    await fitted(page);
    await redrawn(page);
    const room = await page.evaluate(() => {
      const { cam, geometry } = window.sandtable;
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      return document.querySelector(".hint")!.getBoundingClientRect().top - map.top - (geometry!.bounds.y1 - cam.y) * cam.scale;
    });
    expect(room, `${width} x ${height}`).toBeGreaterThan(0);
  }

  // The middle of the front in the middle of the map, and one step nearer.
  const middle = await page.evaluate((all) => {
    const { provinces } = window.sandtable.store.static!;
    return [...all].sort((a, b) => provinces[a].y - provinces[b].y)[all.length >> 1];
  }, (await front(page)).all);
  await focus(page, middle);
  await redrawn(page);
  await shot(page, "3-front");
  const { all, open } = await front(page);
  expect(all.length).toBeGreaterThan(8);
  expect(open).toEqual(all);

  // A counter of the front, as it is drawn: big enough to be hit, and a click takes it.
  const counter = await page.evaluate(() => {
    const g = window.sandtable;
    const { boxes } = g["renderer"] as unknown as { boxes: { x: number; y: number; w: number; h: number; hit: { division?: number; stack?: number[] } }[] };
    const map = document.querySelector("canvas.map")!.getBoundingClientRect();
    return boxes.flatMap(({ x, y, w, h, hit }) => {
      const ids = hit.stack ?? (hit.division === undefined ? [] : [hit.division]);
      const d = g.store.division(ids[0]);
      return d?.own && !g.store.isShip(d) ? [{ x: map.x + x + w / 2, y: map.y + y + h / 2, w, h, ids, at: d.province }] : [];
    })[0];
  });
  expect(Math.min(counter.w, counter.h)).toBeGreaterThanOrEqual(12);
  await page.mouse.click(counter.x, counter.y);
  await expect.poll(() => page.evaluate(() => [...window.sandtable.selected])).toEqual(expect.arrayContaining([counter.ids[0]]));
  await fitted(page);
  await redrawn(page);
  const to = await page.evaluate((from) => {
    const g = window.sandtable;
    const { neighbours } = g.store.static!;
    return neighbours[from].filter((p) => g.store.provinces[p].controller === g.store.factionId)
      .map((p) => ({ p, ...g.screenOf(p)! })).find(({ x, y }) => document.elementFromPoint(x, y) instanceof HTMLCanvasElement)!;
  }, counter.at);
  await page.mouse.click(to.x, to.y, { button: "right" });
  await expect.poll(() => page.evaluate((id) => window.sandtable.store.division(id)!.path.at(-1), counter.ids[0])).toBe(to.p);
  await shot(page, "4-sent");

  // Nothing is ordered from here on, and the opponent comes over the border.
  const held = await page.evaluate(() => window.sandtable.store.provinces.filter((p) => p.controller === window.sandtable.store.factionId).length);
  await page.locator(".speed", { hasText: "5" }).click();
  const { ok } = await run(page, 600, `s.provinces.filter((p) => p.controller === s.factionId).length <= ${held - 3}`);
  await redrawn(page);
  await shot(page, "5-attacked");
  expect(ok, "the opponent has taken nothing").toBe(true);

  // All the corps strike back. What each view takes away is written down apart from the notices.
  const foe = await page.evaluate(() => {
    const { store } = window.sandtable;
    const gone = { fell: [] as number[], surrounded: 0, hidden: 0 };
    const { neighbours } = store.static!;
    let before = new Map<number, number>();
    const look = () => { before = new Map(store.divisions.filter((d) => !d.own && !store.isShip(d) && !store.static!.isSea(d.province)).map((d) => [d.id, d.province])); };
    look();
    store.subscribe((change) => {
      if (change !== "delta") return;
      for (const { id, destroyed } of store.lastRemoved) {
        const at = before.get(id);
        if (at === undefined) continue;
        if (!destroyed) gone.hidden++;
        else {
          gone.fell.push(at);
          // None of the land around it is that of its own side: it had nowhere to go.
          if (neighbours[at].every((p) => { const by = store.provinces[p].controller; return by === 0 || by === store.factionId; })) gone.surrounded++;
        }
      }
      look();
    });
    Object.assign(window, { gone });
    return store.static!.provinces.find((p) => p.name === "트리폴리")!.id;
  });
  for (const corps of ["1", "2", "3", "4"]) {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await page.keyboard.press(corps);
    await page.keyboard.press("r");
    await focus(page, foe, false);
    await clickCell(page, foe);
    await page.keyboard.press("v");
  }
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  expect((await run(page, 3000, "window.gone.surrounded > 0")).ok, "nobody was surrounded and destroyed").toBe(true);
  await expect(page.locator(".toast", { hasText: /^적 사단 \d+개 섬멸 · / })).toHaveCount(1);
  await shot(page, "6-destroyed");
  expect((await run(page, 1500, "window.gone.hidden > 0")).ok, "none went out of sight").toBe(true);
  const gone = await page.evaluate(() => (window as unknown as { gone: { fell: number[] } }).gone);
  // Each of them is told once, in few lines, and none that only went out of sight.
  await page.locator(".log-button").click();
  const lines = page.locator(".notice-log li", { hasText: "섬멸 · " });
  const told = async () => (await lines.allTextContents()).reduce((sum, text) => sum + Number(/적 사단 (\d+)개 섬멸/.exec(text)![1]), 0);
  await expect.poll(told).toBe(gone.fell.length);
  await shot(page, "7-list");
  await lines.last().locator("button").click();
  await expect.poll(() => page.evaluate((fell) => {
    const g = window.sandtable;
    const map = document.querySelector("canvas.map")!.getBoundingClientRect();
    return Math.min(...fell.map((p) => { const { x, y } = g.screenOf(p)!; return Math.hypot(x - map.x - map.width / 2, y - map.y - map.height / 2); }));
  }, gone.fell)).toBeLessThan(5);
});
