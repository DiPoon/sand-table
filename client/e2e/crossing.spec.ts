// What the player sees of a crossing before it is ordered and when it is called off, on the map of Europe as
// Great Britain: every way that a corps would take, where each part of it lands, and what is in sight on the way.

import { expect, type Page, test } from "@playwright/test";
import { fitted, join, pause, redrawn, resume } from "./army-match";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: "http://127.0.0.1:8152", viewport: { width: 1280, height: 800 } });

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
    await expect(hint(page)).toHaveText(/^브라이턴에서 배를 타고 보르도에 내림 · .* · \d개는 르아브르에 내림 · 보이지 않는 바다 \d+칸을 지남$/);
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
});
