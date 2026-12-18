// Fronts and destroys take only the nation that was clicked, on the map of
// Europe (issue #46, piece B), while the match runs: Germany destroys Poland
// and holds the border with France, the mainland of France is where its
// factories are, a sweep of Turkey still finds nothing enclosed, and a front of
// Turkey against France ends when France has no land beside Turkey left.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { applied, clickCell, join, pause, pointAt, resume } from "./army-match";

test.use({ baseURL: process.env.SANDTABLE_URL ?? "http://127.0.0.1:8107", viewport: { width: 1280, height: 760 } });

type Cells = Record<string, number>;
/** Pages zoomed in once already: the camera stays that close. */
const zoomed = new WeakSet<Page>();

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/nations-${name}.png` });
}

/** Faction IDs by key. */
function nations(page: Page): Promise<Record<string, number>> {
  return page.evaluate(() => Object.fromEntries(window.sandtable.store.static!.factions.map((f) => [f.key, f.id])));
}

/** Moves the camera until the province is near the middle of the map, then zooms in once. */
async function focus(page: Page, id: number, zoom = true) {
  const box = (await page.locator("canvas.map").boundingBox())!;
  const mid = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  for (let i = 0; i < 12; i++) {
    const at = (await page.evaluate((id) => window.sandtable.screenOf(id), id))!;
    const [dx, dy] = [mid.x - at.x, mid.y - at.y];
    if (Math.abs(dx) < 40 && Math.abs(dy) < 40) break;
    const step = (d: number) => Math.max(-250, Math.min(250, d));
    await page.mouse.move(mid.x, mid.y);
    await page.mouse.down({ button: "middle" });
    await page.mouse.move(mid.x + step(dx), mid.y + step(dy), { steps: 4 });
    await page.mouse.up({ button: "middle" });
  }
  if (zoom && !zoomed.has(page)) {
    zoomed.add(page);
    const scale = await page.evaluate(() => window.sandtable.cam.scale);
    await page.mouse.move(mid.x, mid.y);
    await page.mouse.wheel(0, -600);
    await page.waitForFunction((s) => window.sandtable.cam.scale > s && window.sandtable.drawn, scale);
    await focus(page, id, false);
  }
  await page.waitForFunction(() => window.sandtable.drawn);
}

/** The preview the pointer draws now. */
function preview(page: Page) {
  type Drawn = { hl: { stroke?: { mission: { nations: number[]; targets: number[] } | null } } };
  return page.evaluate(() => (window.sandtable as unknown as Drawn).hl.stroke?.mission ?? null);
}

/** The owners of provinces now. */
function owners(page: Page, ids: number[]) {
  return page.evaluate((ids) => ids.map((p) => window.sandtable.store.provinces[p].controller), ids);
}

/** Corps IDs in the order of their number keys. */
function corps(page: Page): Promise<number[]> {
  return page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
}

test("fronts and destroys take only the nation that was clicked", async ({ page }) => {
  test.setTimeout(420_000); // the largest map, and Turkey has to take Syria
  const turkey = await page.context().newPage();
  await join(page, "alice", "germany");
  await join(turkey, "bob", "turkey");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
  const id = await nations(page);

  // Cells picked from public control at the start.
  const cells: Cells = await page.evaluate((id) => {
    const s = window.sandtable.store;
    const st = s.static!;
    const owner = (p: number) => s.provinces[p].controller;
    const foreign = (p: number) => new Set(st.neighbours[p].filter((q) => st.passable(q) && owner(q) !== owner(p)).map(owner));
    const first = (test: (p: number) => boolean) => st.provinces.findIndex((p) => test(p.id));
    const of = (nation: number, ...beside: number[]) => (p: number) => {
      const set = foreign(p);
      return owner(p) === nation && beside.every((n) => set.has(n)) && set.size === beside.length;
    };
    const factories = (p: number) => s.provinces[p].factory;
    const french = st.provinces.filter((p) => owner(p.id) === id.france).map((p) => p.id);
    return {
      poland: first((p) => owner(p) === id.poland && foreign(p).has(id.germany)),
      france: first(of(id.germany, id.france)),
      both: first((p) => owner(p) === id.germany && foreign(p).size >= 2),
      // The French province with the most factories, and the French land across the sea far south of it.
      paris: french.reduce((a, b) => (factories(b) > factories(a) ? b : a)),
      algiers: (() => {
        const paris = st.provinces[french.reduce((a, b) => (factories(b) > factories(a) ? b : a))];
        const south = st.provinces.filter((p) => owner(p.id) === id.france && Math.abs(p.x - paris.x) < 300);
        return south.reduce((a, b) => (b.y > a.y ? b : a)).id;
      })(),
      anatolia: first(of(id.turkey)),
      syria: first((p) => owner(p) === id.france && foreign(p).has(id.turkey)),
      edge: first((p) => owner(p) === id.turkey && foreign(p).has(id.france)),
    };
  }, id);
  for (const [name, at] of Object.entries(cells)) expect(at, name).toBeGreaterThanOrEqual(0);
  const [first, second, third] = await corps(page);

  await test.step("a destroy on a Polish province takes Poland only, and says so", async () => {
    await page.keyboard.press("1");
    await page.keyboard.press("r");
    await focus(page, cells.poland);
    await pointAt(page, cells.poland);
    await expect(page.locator(".hint")).toContainText("폴란드·발트 본토 섬멸");
    const seen = (await preview(page))!;
    expect(seen.nations).toEqual([id.poland]);
    expect(new Set(await owners(page, seen.targets))).toEqual(new Set([id.poland]));
    await shot(page, "1-preview-poland");
    await clickCell(page, cells.poland);
    const army = await applied(page, first);
    expect(army.queue[0]).toMatchObject({ nations: [id.poland] });
    // What the pointer showed is what was ordered.
    expect(army.queue[0].targets).toEqual(seen.targets);
    await expect(page.locator(".queue .task-name").first()).toContainText("폴란드·발트 본토 섬멸");
    await page.locator(".attack").click();
  });

  await test.step("a front on the border with France takes France only; where two touch, both", async () => {
    await page.keyboard.press("2");
    await page.keyboard.press("f");
    await focus(page, cells.france);
    await pointAt(page, cells.france);
    await expect(page.locator(".hint")).toContainText("프랑스 전선");
    await clickCell(page, cells.france);
    const army = await applied(page, second);
    expect(army.queue[0].nations).toEqual([id.france]);
    const hostile = await owners(page, army.queue[0].borders.map((b: { hostile: number }) => b.hostile));
    expect(new Set(hostile)).toEqual(new Set([id.france]));
    await page.locator(".attack").click();
    await shot(page, "2-front-france");
    await page.keyboard.press("3");
    await page.keyboard.press("f");
    await focus(page, cells.both);
    await clickCell(page, cells.both);
    const both = await applied(page, third);
    expect(both.queue[0].nations.length).toBeGreaterThanOrEqual(2);
    await shot(page, "2-front-two-nations");
  });

  await test.step("the corps sent at Poland go nowhere else", async () => {
    const at = await page.evaluate(() => window.sandtable.store.tick);
    await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + 40);
    const posts = await page.evaluate((first) => {
      const s = window.sandtable.store;
      return s.divisions.filter((d) => d.own && d.army === first && d.post >= 0).map((d) => s.provinces[d.post].controller);
    }, first);
    expect(posts.length).toBeGreaterThan(0);
    for (const owner of posts) expect([id.germany, id.poland]).toContain(owner);
    await focus(page, cells.poland);
    await shot(page, "1-destroy-poland-running");
  });

  await test.step("the mainland of France is where its factories are", async () => {
    await page.keyboard.press("4");
    await page.keyboard.press("r");
    for (const [cell, kind] of [[cells.paris, "프랑스 본토 섬멸"], [cells.algiers, "프랑스 포위 지역 섬멸"]] as const) {
      await focus(page, cell);
      await pointAt(page, cell);
      await expect(page.locator(".hint")).toContainText(kind);
      await shot(page, cell === cells.paris ? "4-paris" : "4-algiers");
    }
    await page.keyboard.press("Escape");
  });

  await test.step("a reload keeps the nation of each operation", async () => {
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    const [poland, france] = await Promise.all([applied(page, first), applied(page, second)]);
    expect(poland.queue[0].nations).toEqual([id.poland]);
    expect(france.queue[0].nations).toEqual([id.france]);
    await page.keyboard.press("1");
    await expect(page.locator(".queue .task-name").first()).toContainText("폴란드·발트 본토 섬멸");
    await shot(page, "8-after-reload");
  });

  // It found none by the old rule either: the land beside Turkey reaches capitals by way of North
  // Africa. The rule itself is kept by the unit tests (objectives.rs, area.test.ts).
  await test.step("a sweep of Turkey at the start finds no enclosed land by the new rule too", async () => {
    await turkey.keyboard.press("1");
    await turkey.keyboard.press("r");
    await focus(turkey, cells.anatolia);
    await pointAt(turkey, cells.anatolia);
    await expect(turkey.locator(".hint")).toContainText("포위 지역 소탕 · 대기 · 소탕할 포위 지역 없음");
    await shot(turkey, "5-sweep-turkey");
    await clickCell(turkey, cells.anatolia);
    const [mine] = await corps(turkey);
    const army = await applied(turkey, mine);
    expect(army.queue[0].targets).toEqual([]);
    await turkey.locator("button.cancel").click();
    await expect.poll(async () => (await applied(turkey, mine)).queue.length).toBe(0);
  });

  await test.step("a front of Turkey against France ends when France has no land beside Turkey", async () => {
    const [one, two, ...rest] = await corps(turkey);
    await turkey.keyboard.press("2");
    await turkey.keyboard.press("f");
    await focus(turkey, cells.edge);
    await clickCell(turkey, cells.edge);
    const front = await applied(turkey, two);
    expect(front.queue[0].nations).toEqual([id.france]);
    const ordered = front.orderIds[0];
    await turkey.locator(".attack").click();
    // Every other corps destroys the French land beside Turkey.
    for (const [n, corps] of [one, ...rest].entries()) {
      await turkey.keyboard.press(String(n === 0 ? 1 : n + 2));
      await turkey.keyboard.press("r");
      await clickCell(turkey, cells.syria);
      await applied(turkey, corps);
      await turkey.locator(".attack").click();
    }
    await turkey.waitForFunction((two) => {
      const s = window.sandtable.store;
      return s.army(two)!.ending !== 0;
    }, two, { timeout: 300_000 });
    const after = await turkey.evaluate((two) => window.sandtable.store.army(two)!, two);
    expect(after.endedOrder).toBe(ordered);
    expect(after.queue).toEqual([]);
    await expect(turkey.locator(".toast", { hasText: "제2군단의 전선이 끝났습니다" })).toBeVisible();
    // The corps that took Syria are told that their destroys ended too, once the last defender has left.
    const takers = [one, ...rest];
    await turkey.waitForFunction((ids) => ids.some((id) => window.sandtable.store.army(id)!.ending !== 0), takers, { timeout: 120_000 });
    await expect(turkey.locator(".toast", { hasText: "섬멸이 끝났습니다" }).first()).toBeVisible();
    await shot(turkey, "3-front-ended");
    // It did not move on to the border with Britain beyond.
    await pause(page);
    const left = await turkey.evaluate((two) => window.sandtable.store.army(two)!.queue.length, two);
    expect(left).toBe(0);
  });
});
