// The list of the enemies at sea that are in sight, on the map of Europe as Great Britain. Nobody else plays, so the enemies
// are put into the view of the page, and all that is done with them is done while the match runs.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, redrawn, resume } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8155), viewport: { width: 1280, height: 800 } });

const ticks = async (page: Page, n: number) => {
  const now = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, now + n);
};
/** How far a province is from the middle of the map, in pixels. */
const offCentre = (page: Page, id: number) => page.evaluate((id) => {
  const { x, y } = window.sandtable.screenOf(id)!;
  const map = document.querySelector("canvas.map")!.getBoundingClientRect();
  return Math.hypot(x - map.left - map.width / 2, y - map.top - map.height / 2);
}, id);
const row = (page: Page, text: string) => page.locator(".enemies li", { hasText: text });

test("the enemies at sea are listed while the match runs, and a click goes there", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  const button = page.locator(".enemies-button");
  await expect(button).toBeVisible();
  await expect(button.locator(".badge")).toBeHidden();
  await button.click();
  await expect(page.locator(".enemies")).toContainText("보이는 적의 배가 없습니다");

  const [dover, clyde] = await page.evaluate(() => {
    const st = window.sandtable.store.static!;
    // Seas off the south and off the north of the island, far from each other.
    return ["도버", "글래스고"].map((name) => {
      const land = st.provinces.find((p) => p.name === name)!.id;
      const seas = st.provinces.filter((p) => st.isSea(p.id) && st.lanes[p.id].some((q) => window.sandtable.store.provinces[q].own));
      const { sites } = window.sandtable.geometry!;
      const far = (p: number) => Math.hypot(sites[p].x - sites[land].x, sites[p].y - sites[land].y);
      return seas.sort((a, b) => far(a.id) - far(b.id))[0].id;
    });
  });
  /** Puts warships or divisions there, or takes away all of a nation. */
  const show = (key: string, sea: number, n: number, ships: boolean) => page.evaluate(([key, sea, n, ships]) => {
    const { store } = window.sandtable;
    const faction = store.static!.factions.find((f) => f.key === key)!.id;
    const like = store.divisions.find((d) => d.own && store.isShip(d) === ships)!;
    const first = 900_000 + 1000 * faction + (ships ? 0 : 500);
    store.divisions = store.divisions.filter((d) => d.own || d.faction !== faction || store.isShip(d) !== ships);
    for (let i = 0; i < n; i++) store.divisions.push({ ...like, id: first + i, own: false, faction, province: sea, path: [], waypoints: [], army: 0, post: -1 });
    store.divisions.sort((a, b) => a.id - b.id); // they are found by their number
  }, [key, sea, n, ships] as const);
  /** The supplies of the player's go over this sea from now on. */
  const supply = (sea: number) => page.evaluate((sea) => {
    const { store } = window.sandtable;
    const send = { id: 990_000, path: [sea], left: 100, moved: 0, lost: 0 };
    let sends = [send];
    Object.defineProperty(store, "sends", { configurable: true, get: () => sends, set: (now) => (sends = [...now.filter((s: { id: number }) => s.id !== send.id), send]) });
  }, sea);

  await test.step("how many and where, those near each other in one line", async () => {
    await show("france", dover, 2, true);
    await show("france", dover, 3, false);
    await show("germany", clyde, 1, true);
    await expect(button.locator(".badge")).toHaveText("6");
    await expect(page.locator(".enemies li")).toHaveCount(2);
    await expect(row(page, "프랑스")).toContainText("군함 2척 · 배에 탄 사단 3개");
    await expect(row(page, "프랑스")).toContainText("내 땅 도버 앞바다");
  });

  await test.step("where supplies go through it says so, and comes first", async () => {
    const mark = (nation: string) => row(page, nation).locator(".supply");
    await expect(mark("독일")).toBeHidden();
    await page.mouse.move(640, 700);
    await supply(clyde);
    await expect(mark("독일")).toBeVisible();
    await expect(mark("프랑스")).toBeHidden();
    await expect(page.locator(".enemies li").first()).toContainText("독일");
    await supply(dover);
    await expect(page.locator(".enemies li").first()).toContainText("프랑스");
  });

  await test.step("no line moves under the pointer, and a press goes through to a click", async () => {
    const line = row(page, "독일");
    const box = (await line.boundingBox())!;
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
    await page.mouse.move(x, y);
    await supply(clyde); // it is to come first now
    await expect(line.locator(".supply")).toBeVisible();
    await page.mouse.down();
    await show("germany", clyde, 4, true);
    await show("france", dover, 0, true);
    await show("france", dover, 0, false);
    await expect(line).toContainText("군함 4척");
    await ticks(page, 30); // more than a day
    await expect(page.locator(".enemies li").first()).toContainText("프랑스");
    await page.mouse.up();
    await expect.poll(() => offCentre(page, clyde)).toBeLessThan(5);
    expect(await page.evaluate(() => (window.sandtable as unknown as { hl: { province: number } }).hl.province)).toBe(clyde);
    await page.mouse.move(640, 700);
    await expect(page.locator(".enemies li")).toHaveCount(1);
  });

  await test.step("what is picked stays picked", async () => {
    await page.locator(".army.fleet:visible").first().click();
    const picked = await page.evaluate(() => [...window.sandtable.selected]);
    expect(picked.length).toBeGreaterThan(0);
    await show("france", dover, 2, true);
    await row(page, "프랑스").locator("button").first().click();
    await expect.poll(() => offCentre(page, dover)).toBeLessThan(5);
    expect(await page.evaluate(() => [...window.sandtable.selected])).toEqual(picked);
    await page.screenshot({ path: "test-results/screens/enemy-ships.png" });
  });

  await test.step("out of sight they are no longer counted, and the line says where they were for a day", async () => {
    await page.mouse.move(640, 700);
    await pause(page);
    await show("france", dover, 0, true);
    await page.locator(".pause").click();
    await expect(button.locator(".badge")).toHaveText("4");
    await expect(row(page, "프랑스")).toContainText("보이지 않음 · 마지막으로 본 곳");
    await page.screenshot({ path: "test-results/screens/enemy-ships-lost.png" });
    await expect(row(page, "프랑스")).toHaveCount(0);
  });

  await test.step("the notices open in its place", async () => {
    await page.locator(".log-button").click();
    await expect(page.locator(".notice-log")).toBeVisible();
    await expect(page.locator(".enemies")).toBeHidden();
    await button.click();
    await expect(page.locator(".notice-log")).toBeHidden();
  });

  await test.step("a right click on them has the fleet go after them, and wait for them a while when they are lost", async () => {
    const card = page.locator(".army.fleet:visible").first();
    await show("france", dover, 2, true);
    await row(page, "프랑스").locator("button").first().click();
    await expect.poll(() => offCentre(page, dover)).toBeLessThan(5);
    await pause(page);
    const at = await page.evaluate((id) => window.sandtable.screenOf(id)!, dover);
    await page.mouse.move(at.x, at.y);
    await expect(page.locator(".hint")).toContainText(/프랑스 군함 2척 쫓기 · /);
    await page.mouse.click(at.x, at.y, { button: "right" });
    await expect(card).toContainText("쫓는 중 · ");
    const chases = () => page.evaluate(() => window.sandtable.store.chases.map((c) => [c.ships.length, c.prey.length, c.at, !!c.wait]));
    const picked = await page.evaluate(() => window.sandtable.selected.size);
    expect(await chases()).toEqual([[picked, 2, dover, false]]);
    await expect(page.locator(".panel")).toContainText("쫓는 중 · ");
    await page.screenshot({ path: "test-results/screens/enemies-chase.png" });
    await show("france", dover, 0, true);
    await resume(page);
    // A day is over in a moment at this speed: stop as soon as they wait.
    await page.waitForFunction(() => {
      const waits = window.sandtable.store.chases.some((c) => c.wait);
      if (waits) document.querySelector<HTMLElement>(".pause")!.click();
      return waits;
    }, null, { timeout: 60_000 });
    await expect(page.locator(".toast", { hasText: "에서 적을 놓쳤습니다 · 하루 안에 다시 보이면 이어서 쫓습니다" })).toBeVisible();
    expect(await chases()).toEqual([[picked, 2, dover, true]]);
    await expect(card).toContainText(/놓침 · .*시간 안에 다시 보이면 쫓음|놓침 · 1일 안에 다시 보이면 쫓음/);
    await page.screenshot({ path: "test-results/screens/enemies-chase-waits.png" });
    await page.keyboard.press("x");
    await expect.poll(chases).toEqual([]);
    await expect(card).not.toContainText("쫓");
  });

  await test.step("the button in the line has the picked fleet go after them, wherever the map is", async () => {
    const chases = () => page.evaluate(() => window.sandtable.store.chases.map((c) => [c.ships.length, c.prey.length, c.at]));
    await resume(page);
    await show("germany", clyde, 3, true); // the fleet lies off Dover by now
    const button = row(page, "독일").locator(".chase");
    await expect(button).toBeVisible();
    await pause(page);
    const card = page.locator(".army.fleet:visible").first();
    await page.evaluate(() => window.sandtable.clearSelection());
    await button.click();
    await expect(page.locator(".toast", { hasText: "쫓을 함대를 먼저 고르세요" })).toBeVisible();
    expect(await chases()).toEqual([]);
    // Nor with divisions among them, as with a right click on the map.
    await page.locator(".army:not(.fleet):visible").first().click();
    await card.click({ modifiers: ["Control"] });
    const kinds = () => page.evaluate(() => new Set([...window.sandtable.selected].map((id) => window.sandtable.store.isShip(window.sandtable.store.division(id)!))).size);
    expect(await kinds()).toBe(2);
    await button.click();
    await expect(page.locator(".toast", { hasText: "사단을 함께 골라 두어 쫓지 않습니다" })).toBeVisible();
    expect(await chases()).toEqual([]);
    await card.click();
    expect(await kinds()).toBe(1);
    await button.click();
    const picked = await page.evaluate(() => window.sandtable.selected.size);
    await expect.poll(chases).toEqual([[picked, 3, clyde]]);
    await expect(card).toContainText("쫓는 중 · ");
    await page.screenshot({ path: "test-results/screens/enemy-ships-chase.png" });
    await page.keyboard.press("x");
    await expect.poll(chases).toEqual([]);
  });

  await test.step("seen from far, a marker of the fleet over them does not keep the click from them", async () => {
    const zoom = (by: number) => page.evaluate((by) => {
      const g = window.sandtable;
      const { width, height, left, top } = document.querySelector("canvas.map")!.getBoundingClientRect();
      const at = g.screenOf(g.store.division([...g.selected][0])!.province)!;
      g.cam.pan(width / 2 - at.x + left, height / 2 - at.y + top);
      g.cam.zoomAt({ x: width / 2, y: height / 2 }, by);
      window.sandtable.requestDraw();
    }, by);
    /** A point on the marker with the picked fleet, which slides off other markers, that lies over a sea where none of those in it are. */
    const covered = () => page.evaluate(() => {
      const g = window.sandtable;
      const st = g.store.static!;
      const ship = [...g.selected][0];
      const at = g.screenOf(g.store.division(ship)!.province)!;
      for (let dy = -60; dy <= 60; dy += 2) {
        for (let dx = -60; dx <= 60; dx += 2) {
          const [x, y] = [at.x + dx, at.y + dy];
          const { province, hit } = g.probe(x, y);
          if (!hit || !("stack" in hit) || !hit.stack.includes(ship)) continue;
          if (st.isSea(province) && !hit.stack.some((id) => g.store.division(id)!.province === province)) return { x, y, province };
        }
      }
      return null;
    });
    let spot = await covered();
    for (let i = 0; i < 8 && !spot; i++) {
      await zoom(0.8);
      await redrawn(page);
      spot = await covered();
    }
    const { x, y, province } = spot!;
    await show("france", province, 1, true);
    await page.mouse.move(x, y);
    await expect(page.locator(".hint")).toContainText("프랑스 군함 1척 쫓기");
    await page.mouse.click(x, y, { button: "right" });
    await expect.poll(() => page.evaluate(() => window.sandtable.store.chases.map((c) => c.at))).toEqual([province]);
  });
});
