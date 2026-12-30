// Land over the sea without a hub (docs/rules.md section 11.4), on the map of Europe as Great Britain: a division takes
// Dublin, the panel says what gives it supplies, and ships bring what the first port of Ireland takes.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, redrawn, run, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8153), viewport: { width: 1280, height: 800 } });

/** Brings a province to the middle of the map, and says where it is free of counters. */
async function look(page: Page, id: number) {
  await page.evaluate((id) => {
    const g = window.sandtable;
    const { typical, sites } = g.geometry!;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    g.cam.zoomAt({ x: 0, y: 0 }, 60 / (typical * g.cam.scale));
    const s = g.cam.toScreen(sites[id]);
    g.cam.pan(width / 2 - s.x, height / 2 - s.y);
    g.requestDraw();
  }, id);
  await redrawn(page);
  return page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const r = g.geometry!.spacing[id] * g.cam.scale;
    for (const [dx, dy] of [[0, 0.4], [0, -0.4], [0.4, 0], [-0.4, 0], [0.3, 0.3], [-0.3, -0.3]]) {
      const p = { x: s.x + dx * r, y: s.y + dy * r };
      const hit = g.probe(p.x, p.y);
      if (hit.province === id && !hit.hit && document.elementFromPoint(p.x, p.y) instanceof HTMLCanvasElement) return p;
    }
    throw new Error(`no free place in province ${id}`);
  }, id);
}

const shot = async (page: Page, name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/navy-${name}.png` });
};

test("an island without a hub is given its first port by ship", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);
  await page.waitForFunction(() => window.sandtable.store.designator.route(window.sandtable.store.provinces, 1, 0, 0, 1) !== undefined);

    // Ireland is nobody's, and has no hub. The division nearest to it by sea goes.
  const island = await page.evaluate(() => {
    const { static: st, provinces, divisions, designator } = window.sandtable.store;
    const dublin = st!.provinces.find((p) => p.name === "더블린")!.id;
    const own = divisions.filter((d) => d.own && !st!.unitTypes[d.type].naval && !st!.isSea(d.province) && !d.path.length);
    let best = { division: 0, dublin, ticks: Infinity };
    for (const d of own) {
      const path = designator.route(provinces, 1, d.type, d.province, dublin);
      const ticks = path ? st!.ticks(d.type, d.province, path) : Infinity;
      if (ticks < best.ticks) best = { division: d.id, dublin, ticks };
    }
    return best;
  });
  expect(island.ticks).toBeLessThan(600);
  const over = await look(page, island.dublin);
  await page.evaluate((id) => window.sandtable.selectOnly(id), island.division);
  await page.mouse.click(over.x, over.y, { button: "right" });
  const lands = await run(page, 900, `s.provinces[${island.dublin}].own && s.division(${island.division}).province === ${island.dublin}`);
  expect(lands.ok).toBe(true);
  await run(page, 8); // the staff looks every six ticks
  await page.keyboard.press("Escape");
  const free = await look(page, island.dublin);
  await page.mouse.click(free.x, free.y);
  await expect(page.locator(".panel .status-line", { hasText: "이 해안에 보급 허브를 지으면 배로 옴" })).toBeVisible();
  await shot(page, "no-port");
  await page.locator(".panel .build-hub").click();
  const job = page.locator(".panel .joblist .job-status");
  // The ships need few ticks, and at the last speed more than those can go by before the pause.
  await page.locator(".speed", { hasText: "2" }).click();
  const comes = await run(page, 30, `s.provinces[${island.dublin}].own.hubWork > 0`);
  expect(comes.ok).toBe(true);
  await expect(job).toHaveText(/배로 오는 중/);
  await expect(page.locator(".panel .status-line", { hasText: "보급이 올 항구를 짓는 중" })).toBeVisible();
  await shot(page, "first-port");
  await page.locator(".speed", { hasText: "5" }).click();
  const port = await run(page, 150, `s.isPort(${island.dublin})`);
  expect(port.ok).toBe(true);
  // From then on ships bring what is used there like anywhere else: here to raise a division.
  await page.getByRole("button", { name: "창설", exact: true }).click();
  const fed = await run(page, 60, `s.provinces[${island.dublin}].own.stock > 0`);
  expect(fed.ok).toBe(true);
  await expect(page.locator(".panel .status-line", { hasText: "항구가 없어" })).toHaveCount(0);
  await expect(page.locator(".panel dd", { hasText: "항구" })).toBeVisible();
  await shot(page, "first-port-done");
});
