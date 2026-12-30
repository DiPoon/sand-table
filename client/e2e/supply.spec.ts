// What the player sees of the products on their way, and does about them, on the lifeline map while
// the match runs: what comes to a province and leaves it, the province that is to fill up first, the
// corps that is supplied first, the factories that stand still when there is no room, and tearing
// down. The other side sees none of it. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { ProductionKind } from "../src/gen/sandtable/v1/staff_pb";
import { join, pause, run } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8130), viewport: { width: 1280, height: 860 } });

const id = (page: Page, key: string) => page.evaluate((key) => window.sandtable.store.static!.provinces.findIndex((p) => p.key === key), key);
const open = async (page: Page, key: string) => {
  await page.keyboard.press("Escape");
  // Off the middle, where the counters are.
  const at = await page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    return { x: s.x - 0.4 * g.geometry!.spacing[id] * g.cam.scale, y: s.y - 0.4 * g.geometry!.spacing[id] * g.cam.scale };
  }, await id(page, key));
  await page.mouse.click(at.x, at.y);
};
const panel = (page: Page) => page.locator(".panel");
const row = (page: Page, label: string) => panel(page).locator("dt", { hasText: new RegExp(`^${label}$`) }).locator("+ dd");
const rally = (page: Page) => panel(page).locator(".rally");
const ticks = (page: Page, n: number) => page.evaluate((n) => {
  const s = window.sandtable.store;
  const at = s.tick + n;
  return new Promise<void>((done) => {
    const off = s.subscribe(() => {
      if (s.tick < at) return;
      off();
      done();
    });
  });
}, n);
async function shot(page: Page, name: string) {
  await page.mouse.move(5, 5);
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/supply-${name}.png` });
}

/** The colours the map strokes lines in, with how many lines. */
const strokes = (page: Page) => page.evaluate(() => {
  const g = window.sandtable as any;
  const proto = CanvasRenderingContext2D.prototype;
  const { stroke } = proto;
  const seen: Record<string, number> = {};
  proto.stroke = function (this: CanvasRenderingContext2D, ...args: any[]) {
    seen[String(this.strokeStyle)] = (seen[String(this.strokeStyle)] ?? 0) + 1;
    (stroke as any).apply(this, args);
  };
  try {
    g.renderer.draw(g.store, g.cam, g.hl, performance.now());
  } finally {
    proto.stroke = stroke;
  }
  return seen;
});
const COMING = "#1f9d55";
const GOING = "#2f6fd6";

test("products on their way, and what the player does about them", async ({ page }) => {
  test.setTimeout(240_000);
  const other = await page.context().newPage();
  await join(page, "alice", "azure");
  await join(other, "bob", "crimson");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await pause(page);
  for (const p of [page, other]) await p.locator('.mapmodes button[data-mode="economy"]').click();
  await page.locator(".works .fold").click(); // the rear lies under the list
  // Paused until it looks, and four ticks a second until then: the first products come to b07 in the ticks 7 to 26 only.
  await page.locator(".speed", { hasText: "3" }).click();

  await test.step("a province tells what comes, what leaves and what is used there", async () => {
    expect((await run(page, 60, `s.traffic(${await id(page, "b07")}).coming.some((t) => t.moved > 0)`)).ok).toBe(true);
    // Here and not later: at the highest speed a factory may fill its province before the staff has sent for the products.
    await expect(page.locator(".topbar .made .value")).toHaveText("+40 / 40");
    await open(page, "b07");
    await expect(panel(page).locator(".traffic.coming li").first()).toContainText(/^← .+\+\d+\/시간 · 남은 /);
    expect((await strokes(page))[COMING]).toBeGreaterThan(0);
    await shot(page, "1-coming");
    await open(page, "c01");
    await expect(panel(page).locator(".traffic.going li").first()).toContainText("→ ");
    expect((await strokes(page))[GOING]).toBeGreaterThan(0);
    // Not of the other side: neither in the store nor on the map.
    await open(other, "b07");
    await expect(panel(other).locator("h2")).toBeVisible();
    await expect(panel(other).locator(".traffic")).toHaveCount(0);
    await expect(row(other, "재고")).toHaveCount(0);
    expect(await other.evaluate(() => {
      const s = window.sandtable.store;
      return s.sends.every((x) => x.path.every((p) => s.provinces[p].controller === s.factionId)) && s.segments.every((x) => s.provinces[x.a].controller === s.factionId);
    })).toBe(true);
    const seen = await strokes(other);
    expect([seen[COMING], seen[GOING]]).toEqual([undefined, undefined]);
  });
  await page.locator(".speed", { hasText: "5" }).click();

  await test.step("what can be pressed keeps its place while the rows below come and go", async () => {
    await open(page, "b01"); // a factory: its products leave in one go after another
    const seen = page.evaluate(() => new Promise<{ places: number[]; heights: number[] }>((done) => {
      const s = window.sandtable.store;
      const at = (selector: string) => document.querySelector(selector)!.getBoundingClientRect();
      const [places, heights, last] = [new Set<number>(), new Set<number>(), s.tick + 60];
      const off = s.subscribe(() => setTimeout(() => {
        places.add(at(".site-controls .rally").top);
        heights.add(at(".panel-body").height);
        if (s.tick < last) return;
        off();
        done({ places: [...places], heights: [...heights] });
      }));
    }));
    await page.locator(".pause", { hasText: "재개" }).click();
    const { places, heights } = await seen;
    expect(heights.length, "there is something that changes").toBeGreaterThan(1);
    expect(places).toHaveLength(1);
  });

  await test.step("a province is told to fill up first, with a press that lasts some ticks", async () => {
    await open(page, "a05");
    await expect(rally(page)).toHaveAttribute("aria-pressed", "false");
    const at = (await rally(page).boundingBox())!;
    await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
    await page.mouse.down();
    await ticks(page, 4);
    await page.mouse.up();
    await expect(rally(page)).toHaveAttribute("aria-pressed", "true");
    expect((await run(page, 200, 'at("a05").own.stock >= 499')).ok, "it fills up").toBe(true);
    await shot(page, "2-rally");
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    await expect(page.locator(".rally-at")).toHaveCount(1);
    await page.locator(".rally-off").click();
    await expect(page.locator(".rallies")).toBeHidden();
    expect(await page.evaluate(() => window.sandtable.store.supply.rally)).toEqual([]);
    await page.locator(".works .fold").click();
  });

  await test.step("a corps is supplied first, and its card says so", async () => {
    await page.locator(".army[data-army]").first().click();
    await page.locator(".favor").click();
    await expect(page.locator(".favor")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".army-favored")).toHaveText("먼저");
    await page.locator(".favor").click();
    await expect(page.locator(".army-favored")).toHaveCount(0);
    await page.keyboard.press("Escape");
  });

  await test.step("a factory stands still when its province is full: told, marked, and over once the products are used", async () => {
    expect((await run(page, 900, "s.stopped().length > 0")).ok).toBe(true);
    await page.locator(".pause", { hasText: "재개" }).click();
    const toast = page.locator(".toast", { hasText: "가득 차 생산 시설" });
    await expect(toast).toContainText("사단 창설을 켜면", { timeout: 30_000 });
    // It lets a little go now and then, until there is no room anywhere: only then the panel says so, and not that the products
    // leave soon or that their way is full. The match goes on for some ticks until the pause is heard, and one may run again.
    const full = `s.stopped().length > 1 && !s.supply.pent.length && !s.supply.saving.length
      && s.provinces.every((p) => !p.own || !p.hub || p.own.stock >= 0.75 * s.storage(p))`;
    await expect(async () => {
      expect((await run(page, 300, full)).ok).toBe(true);
      expect(await page.evaluate((full) => new Function("s", `return ${full};`)(window.sandtable.store), full)).toBe(true);
    }).toPass({ timeout: 60_000 });
    await expect(page.locator(".topbar .made .value")).toHaveClass(/wasting/);
    await open(page, "b01");
    await expect(panel(page).locator(".full-here")).toContainText("칸이 가득 차 생산 시설이 멈춤 · 닿는 허브에 자리가 거의 없습니다. 자동 생산 목록의 사단 창설을 켜면");
    await shot(page, "3-stopped");
    await page.locator(".works .fold").click();
    await page.locator('.claim[data-line="raise"] .switch').click();
    // Slower, for the same reason: one could be full again by the pause. The other is the host since the reload.
    await other.locator(".speed", { hasText: "3" }).click();
    expect((await run(page, 200, "s.stopped().length === 0 && s.books.made === s.books.potential")).ok, "they run again").toBe(true);
    await expect(page.locator(".topbar .made .value")).not.toHaveClass(/wasting/);
    await other.locator(".speed", { hasText: "5" }).click();
    expect(await page.evaluate((raise) => [...window.sandtable.store.production.works.values()].includes(raise), ProductionKind.RAISE)).toBe(true);
    await page.locator(".works .fold").click();
  });

  await test.step("what is torn down is asked about, takes a day a level, and can be left off", async () => {
    await open(page, "b01");
    const before = await page.evaluate((p) => window.sandtable.store.provinces[p].factory, await id(page, "b01"));
    await panel(page).locator(".site-raze summary").click();
    const button = panel(page).locator('.raze[data-kind="factory"]');
    await expect(button).toHaveText(`생산 시설 (레벨 ${before})`);
    await button.click();
    const question = page.locator(".confirm");
    await expect(question).toContainText("레벨 하나에 1일");
    await question.getByRole("button", { name: "그대로 둡니다" }).click();
    expect(await page.evaluate((kind) => window.sandtable.store.building.current().some((w) => w.kind === kind), WorkKind.DEMOLISH_FACTORY)).toBe(false);
    await button.click();
    await question.getByRole("button", { name: "철거합니다" }).click();
    await expect(panel(page).locator(".joblist")).toContainText("생산 시설 철거");
    await expect(button).toHaveCount(0);
    await shot(page, "4-razing");
    expect((await run(page, 40, `at("b01").factory === ${before - 1}`)).ok).toBe(true);
    await page.locator(".works .fold").click();
    const job = page.locator('.claim[data-line="manual"] .job', { hasText: "철거" });
    await expect(job).toContainText(`레벨 ${before - 1}에서 내리는 중`);
    await job.locator(".cancel-work").click();
    await run(page, 30);
    await expect(job).toHaveCount(0);
    expect(await page.evaluate((p) => window.sandtable.store.provinces[p].factory, await id(page, "b01"))).toBe(before - 1);
  });
  await other.close();
});
