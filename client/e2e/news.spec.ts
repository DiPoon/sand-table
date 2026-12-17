// What a player new to the economy has to find: where divisions are raised,
// the button for it in the long panel of a capital, and a word when something
// is ready or the stocks have run dry. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { advance, join, pause, resume } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8103", viewport: { width: 1440, height: 860 } });

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/news-${name}.png` });
}

/** Screen position of a province, from a rule run in the page. */
async function pick(page: Page, which: "capital" | "hub" | "bare") {
  // The bar of the corps may just have changed its size, and the map with it.
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.waitForFunction(() => window.sandtable.drawn);
  return page.evaluate((which) => {
    const g = window.sandtable;
    const s = g.store;
    const capital = s.static!.factions[s.factionId - 1].capital;
    // Away from the list at the side, and behind the front.
    const free = (p: number) => {
      const at = g.screenOf(p)!;
      return document.elementFromPoint(at.x, at.y) instanceof HTMLCanvasElement && !s.divisionsIn(p).length && s.provinces[p].own!.delivery > 0;
    };
    const own = s.provinces.flatMap((p, id) => (p.own && id !== capital && free(id) ? [id] : []));
    const id = which === "capital" ? capital : own.find((p) => (which === "hub") === s.provinces[p].hub > 0 && (which === "hub" || s.provinces[p].factory === 0))!;
    return { id, ...g.screenOf(id)! };
  }, which);
}

test("raise a division, find the button, and hear of what is ready", async ({ context }) => {
  const a = await context.newPage();
  await a.goto("/");
  const key = await a.locator(".faction").first().getAttribute("data-key");
  await join(a, "alice", key!);
  await a.locator(".lobby button.primary").click();
  await expect(a.locator(".lobby")).toBeHidden();
  await pause(a);
  await a.locator(".speed", { hasText: "5" }).click();
  const tool = (name: string) => a.locator(".build-tool", { hasText: name });
  const toast = (text: string) => a.locator(".toast.link", { hasText: text });

  await test.step("the tool shows the hubs, and the corps that was selected comes first", async () => {
    await a.keyboard.press("2");
    await a.locator('.mapmodes button[data-mode="economy"]').click();
    await tool("사단 창설").click();
    const hub = await pick(a, "hub");
    const bare = await pick(a, "bare");
    await a.mouse.move(hub.x, hub.y);
    await expect(a.locator(".hint")).toContainText("사단을 만듭니다 · 클릭");
    await shot(a, "1-raise-tool");
    await a.mouse.click(bare.x, bare.y);
    await expect(a.locator(".toast.error")).toContainText("허브가 있는 칸에서");
    await expect(tool("사단 창설")).toHaveAttribute("aria-pressed", "true");
    await a.mouse.click(hub.x, hub.y);
    const corps = await a.evaluate(() => window.sandtable.store.corps()[1].id);
    await expect(a.getByLabel("들어갈 군단")).toHaveValue(String(corps));
    await shot(a, "1-raise-form");
    await a.getByRole("button", { name: "창설", exact: true }).click();
    await advance(a);
    const works = await a.evaluate(() => window.sandtable.store.works);
    expect(works).toHaveLength(1);
    expect(works[0]).toMatchObject({ kind: WorkKind.RAISE, province: hub.id, army: corps });
    // A province without a hub says where to go.
    await a.keyboard.press("Escape");
    await a.mouse.click(bare.x, bare.y);
    await expect(a.locator(".panel")).toContainText("사단은 허브가 있는 칸에서 만듭니다");
  });

  await test.step("the panel of a capital keeps the button in the window", async () => {
    for (const [width, height] of [[1440, 860], [1600, 900], [1280, 720]]) {
      await a.setViewportSize({ width, height });
      await a.keyboard.press("Escape");
      const capital = await pick(a, "capital");
      await a.evaluate((id) => (window.sandtable as unknown as { showProvince(p: number): void }).showProvince(id), capital.id);
      const button = a.getByRole("button", { name: "창설", exact: true });
      const inside = await button.evaluate((b) => {
        const box = b.getBoundingClientRect();
        return document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2) === b;
      });
      expect(inside, `${width}×${height}`).toBe(true);
    }
    await a.setViewportSize({ width: 1440, height: 860 });
    await shot(a, "2-capital");
  });

  await test.step("what is ready is told once, together, and leads there", async () => {
    await a.keyboard.press("Escape");
    const site = await pick(a, "bare");
    await tool("생산 시설").click();
    await a.mouse.click(site.x, site.y);
    await a.keyboard.press("Escape");
    await resume(a);
    await expect(toast("생산 시설 레벨 1 완공")).toBeVisible({ timeout: 20_000 });
    await shot(a, "3-built");
    await toast("생산 시설 레벨 1 완공").click();
    await expect(a.locator(".panel h2")).toHaveText(await a.evaluate((p) => window.sandtable.store.static!.provinces[p].name, site.id));
    await expect(toast("창설 완료")).toBeVisible({ timeout: 20_000 });
    await pause(a);
    const raised = await a.evaluate(() => window.sandtable.store.divisions.filter((d) => d.own).length);
    expect(raised).toBe(31);
  });

  await test.step("a division given up is asked for, with what is lost", async () => {
    const hub = await pick(a, "hub");
    await a.evaluate((id) => (window.sandtable as unknown as { showProvince(p: number): void }).showProvince(id), hub.id);
    await a.getByRole("button", { name: "창설", exact: true }).click();
    await advance(a, 10);
    const cancel = a.getByRole("button", { name: "그만 만듭니다" });
    await cancel.click();
    await expect(a.locator(".confirm")).toContainText(/생산품 [\d,]+이\(가\) 사라집니다/);
    await shot(a, "4-cancel");
    await a.getByRole("button", { name: "그만두기" }).click();
    expect(await a.evaluate(() => window.sandtable.store.works.length)).toBe(1);
    await cancel.click();
    await a.locator(".confirm .danger").click();
    await advance(a);
    expect(await a.evaluate(() => window.sandtable.store.works.length)).toBe(0);
  });

  await test.step("the list says where the last products go, and dry stocks are told once", async () => {
    await expect(a.locator(".claim", { hasText: "사단 창설" }).locator(".claim-received")).toHaveText("");
    const hub = await pick(a, "hub");
    await a.evaluate((id) => (window.sandtable as unknown as { showProvince(p: number): void }).showProvince(id), hub.id);
    for (let i = 0; i < 2; i++) {
      await a.getByLabel("수", { exact: true }).selectOption("5");
      await a.getByRole("button", { name: "창설", exact: true }).click();
    }
    await resume(a);
    await expect(toast("허브의 재고가 바닥났습니다")).toBeVisible({ timeout: 30_000 });
    await expect(a.locator(".stockpile .value")).toHaveClass(/dry/);
    await pause(a);
    await expect(a.locator(".claim", { hasText: "사단 창설" }).locator(".claim-received")).toHaveText(/^\+[1-9]\d*\/시간$/);
    await shot(a, "5-dry");
    await advance(a, 60);
    await expect(toast("허브의 재고가 바닥났습니다")).toHaveCount(1);
  });
});
