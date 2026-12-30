// What the player sees of a crossing before it is ordered and when it is called off, on the map of Europe as
// Great Britain: every way that a corps would take, where each part of it lands, and what is in sight on the way.

import { expect, type Page, test } from "@playwright/test";
import { fitted, focus, join, pause, redrawn, resume } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8152), viewport: { width: 1280, height: 800 } });

const hint = (page: Page) => page.locator(".hint");
const ticks = async (page: Page, n: number) => {
  const now = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, now + n);
};
const point = async (page: Page, province: number) => {
  // Choosing a corps opens its orders, and the map is fitted anew in a later frame: until then the place is another one.
  await fitted(page);
  await redrawn(page);
  const p = (await page.evaluate((id) => window.sandtable.screenOf(id), province))!;
  await page.mouse.move(p.x, p.y, { steps: 3 });
};

test("a corps that goes over the sea shows all its ways, and says what is in sight on them", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await pause(page);
  await page.waitForFunction(() => window.sandtable.store.designator.route(window.sandtable.store.provinces, 1, 0, 0, 1) !== undefined);
  const { bordeaux, brighton } = await page.evaluate(() => {
    const id = (name: string) => window.sandtable.store.static!.provinces.find((p) => p.name === name)!.id;
    return { bordeaux: id("보르도"), brighton: id("브라이턴") };
  });

  await test.step("where most of them land, where the others do, and how much of it is out of sight", async () => {
    await page.keyboard.press("1");
    await point(page, bordeaux);
    await expect(hint(page)).toHaveText(/^브라이턴에서 배를 타고 보르도에 내림 · .* · \d개는 르아브르에 내림 · 보이지 않는 바다 \d+칸을 지남 · 함대 카드를 Ctrl\+클릭해 함께 고르면 군함이 지킴$/);
    const { ways, unseen, starts } = await page.evaluate(() => {
      const { store } = window.sandtable;
      const ways = window.sandtable["hl"].crossing!;
      const seas = new Set(ways.flatMap((w) => w.path).filter((p) => store.static!.isSea(p)));
      const [corps] = store.corps();
      return {
        ways: ways.map(({ from, lands }) => ({ from, lands })),
        unseen: [...seas].filter((p) => !store.provinces[p].visible).length,
        starts: new Set(store.divisions.filter((d) => d.army === corps.id).map((d) => d.province)).size,
      };
    });
    expect(ways).toHaveLength(starts);
    expect(ways[0]).toEqual({ from: brighton, lands: bordeaux });
    expect(new Set(ways.map((w) => w.lands)).size).toBe(2);
    await expect(hint(page)).toContainText(`보이지 않는 바다 ${unseen}칸`);
    await page.screenshot({ path: "test-results/screens/crossing.png" });
  });

  await test.step("land without a port says so before they go, and land with one does not", async () => {
    await expect(hint(page)).not.toContainText("항구가 없음");
    const dublin = await page.evaluate(() => window.sandtable.store.static!.provinces.find((p) => p.name === "더블린")!.id);
    // With all of Europe on the map a province on this coast is a few pixels wide, and a pixel beside it is sea. From here, between
    // the two of them, both are on the map when it is nearer.
    await focus(page, brighton);
    await point(page, dublin);
    await expect(hint(page)).toContainText("내릴 땅에는 보급이 올 항구가 없음 · 그 해안에 보급 허브를 지으면 배로 옴");
    await page.screenshot({ path: "test-results/screens/crossing-no-port.png" });
    await point(page, bordeaux);
    await expect(hint(page)).toContainText("보르도에 내림");
  });

  await test.step("where supplies were sunk of late on the way is marked and told of", async () => {
    await expect(hint(page)).not.toContainText("보급을 잃은");
    const lost = await page.evaluate(() => {
      const { store } = window.sandtable;
      const seas = window.sandtable["hl"].crossing![0].path.filter((p) => store.static!.isSea(p)).slice(2, 5);
      store.lostAt = (sea) => (seas.includes(sea) ? 25 : 0);
      return seas;
    });
    await page.mouse.move(5, 400);
    await point(page, bordeaux);
    await expect(hint(page)).toContainText("지난 하루에 보급을 잃은 바다 3칸을 지남 · 보이지 않는 바다");
    expect(await page.evaluate(() => window.sandtable["hl"].lost)).toEqual(lost);
    await redrawn(page);
    await page.screenshot({ path: "test-results/screens/crossing-lost.png" });
    // Gone with the preview.
    await page.mouse.move(5, 400);
    await expect.poll(() => page.evaluate(() => window.sandtable["hl"].lost)).toEqual([]);
    await point(page, bordeaux);
  });

  await test.step("a warship of an enemy in sight on the way is told of, also while the match runs", async () => {
    await page.evaluate(() => {
      const { store } = window.sandtable;
      const sea = window.sandtable["hl"].crossing![0].path.find((p) => store.static!.isSea(p))!;
      const faction = store.static!.factions.find((f) => f.key === "france")!.id;
      store.divisions.push({ ...store.divisions.find((d) => d.own && store.isShip(d))!, id: 900_001, own: false, faction, province: sea });
    });
    await resume(page);
    await point(page, bordeaux); // the button took the pointer away
    await expect(hint(page)).toContainText("지나는 바다에 적 군함 1척이 보임");
    // Pressed while the view changes under it, the order goes where the preview was.
    await page.mouse.down({ button: "right" });
    await ticks(page, 3);
    await expect(hint(page)).toContainText("보르도에 내림");
    await page.mouse.up({ button: "right" });
    await expect.poll(() => page.evaluate(() => window.sandtable.store.corps()[0].destination)).toBe(bordeaux);
  });

  await test.step("X on the way says where they land, and how to turn them back", async () => {
    await page.waitForFunction(() => {
      const { store } = window.sandtable;
      return store.divisions.some((d) => d.own && !store.isShip(d) && store.afloat(d));
    });
    await page.keyboard.press("x");
    await expect(page.locator(".toast", { hasText: "내린 다음에 멈춥니다" })).toHaveText(/개는 (보르도|르아브르)( 외 1곳)?에 내린 다음에 멈춥니다 · 돌아오려면 내 해안을 우클릭하세요/);
    await page.keyboard.press("Escape");
    await pause(page);
  });

  await test.step("a port that no division holds says so, and one with a division does not", async () => {
    const ports = await page.evaluate(() => {
      const { store } = window.sandtable;
      const mine = store.provinces.map((_, id) => id).filter((id) => store.provinces[id].own && store.isPort(id));
      const held = (id: number) => store.divisionsIn(id).some((d) => d.own);
      const bare = mine.find((id) => !held(id))!;
      return { bare, other: mine.find((id) => id !== bare)! };
    });
    const panel = page.locator(".panel");
    const open = (id: number) => page.evaluate((id) => { window.sandtable["showProvince"](id); }, id);
    await open(ports.bare);
    await expect(panel).toContainText("항구 · 지키는 사단 없음");
    await page.evaluate((id) => {
      const { store } = window.sandtable;
      store.divisions.find((d) => d.own && !store.isShip(d))!.province = id;
    }, ports.other);
    await open(ports.other);
    await expect(panel).toContainText("항구");
    await expect(panel).not.toContainText("지키는 사단 없음");
  });

  await test.step("several warships are ordered at once, and choosing how many is not broken off by the ticks", async () => {
    const port = await page.evaluate(() => {
      const { store } = window.sandtable;
      const id = store.static!.provinces.find((p) => p.name === "런던")!.id;
      window.sandtable["showProvince"](id);
      return id;
    });
    const ship = page.locator(".panel .raise-ship");
    const one = await ship.textContent();
    await resume(page);
    const count = page.getByLabel("군함 수");
    await count.focus();
    await ticks(page, 7); // the panel was written anew meanwhile
    await expect(count).toBeFocused();
    await count.selectOption("3");
    await expect(ship).toHaveText(/^군함 3척 만들기 \(48,000\)$/);
    await ticks(page, 7);
    await expect(ship).toHaveText(/^군함 3척/);
    await ship.click();
    await expect(ship).toHaveText(one!); // the next is one again
    const works = () => page.evaluate((port) => {
      const { works, static: st } = window.sandtable.store;
      return works.filter((w) => w.province === port && st!.unitTypes[w.unitType]?.naval).length;
    }, port);
    await expect.poll(works).toBe(3);
    await pause(page);
  });

  await test.step("ports are marked close by, and warships in hand show the seas where they are mended", async () => {
    const marked = () => page.evaluate(() => {
      const { store } = window.sandtable;
      const ports = (window.sandtable["renderer"] as unknown as { ports: number[] }).ports;
      return { own: ports.filter((p) => store.isPort(p)).length, others: ports.filter((p) => !store.isPort(p)).length };
    });
    await page.keyboard.press("Escape");
    await fitted(page);
    await redrawn(page);
    await page.evaluate(() => {
      const { cam, geo } = window.sandtable as unknown as { cam: typeof window.sandtable.cam; geo: { spacing: number[] } };
      const cell = [...geo.spacing].sort((a, b) => a - b)[geo.spacing.length >> 1] * cam.scale;
      cam.zoomAt({ x: 640, y: 300 }, 8 / cell);
      window.sandtable["requestDraw"]();
    });
    await expect.poll(marked).toEqual({ own: 0, others: 0 });
    const havens = () => page.evaluate(() => window.sandtable["hl"].havens);
    expect(await havens()).toEqual([]);
    await page.locator(".army.fleet", { hasText: "군함 3척" }).first().click();
    await page.locator(".roster-list li[data-division]").first().click();
    await expect.poll(havens).not.toEqual([]);
    expect(await havens()).toEqual(await page.evaluate(() => window.sandtable.store.havens()));
    await page.screenshot({ path: "test-results/screens/ports-far.png" });
    // Two clicks on its row go to the ship.
    const row = page.locator(".roster-list li[data-division]").nth(2);
    const id = Number(await row.getAttribute("data-division"));
    const off = () => page.evaluate((id) => {
      const g = window.sandtable;
      const { x, y } = g.screenOf(g.store.division(id)!.province)!;
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      return Math.hypot(x - map.left - map.width / 2, y - map.top - map.height / 2);
    }, id);
    await fitted(page);
    await redrawn(page);
    await page.evaluate(() => window.sandtable.cam.pan(400, 0));
    expect(await off()).toBeGreaterThan(300);
    await row.dblclick();
    await expect.poll(off).toBeLessThan(60);
    // Close by the ports of others are marked too, whatever is in hand.
    await page.keyboard.press("Escape");
    await fitted(page);
    await redrawn(page);
    await page.evaluate(() => {
      const g = window.sandtable;
      const { store } = g;
      const port = store.provinces.findIndex((p, id) => p.hub > 0 && !p.own && store.static!.isHarbor(id));
      g["centre"](port, 90);
    });
    await expect.poll(async () => (await marked()).others).toBeGreaterThan(0);
    await page.screenshot({ path: "test-results/screens/ports-near.png" });
  });
});
