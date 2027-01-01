// What a player new to the economy has to find: where divisions are raised,
// the button for it in the long panel of a large city, and a word when something
// is ready or the stocks have run dry. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { advance, arrive, join, largestFactory, pause, resume, run } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8103), viewport: { width: 1440, height: 860 } });

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/news-${name}.png` });
}

/** The middles of the solid blocks of this size and colour on the map: a railway may have the colour, but not the width. */
async function blocks(page: Page, [r, g, b]: readonly number[], w: number, h: number) {
  await page.waitForFunction(() => window.sandtable.drawn);
  return page.evaluate(([r, g, b, w, h]) => {
    const map = document.querySelector<HTMLCanvasElement>("canvas.map")!;
    const { data } = map.getContext("2d")!.getImageData(0, 0, map.width, map.height);
    // For each pixel, the side-by-side run that ends there, and how many rows above have runs as long.
    const rows = new Array<number>(map.width).fill(0);
    const found: { x: number; y: number }[] = [];
    for (let y = 0, i = 0; y < map.height; y++) {
      for (let x = 0, run = 0; x < map.width; x++, i += 4) {
        run = data[i] === r && data[i + 1] === g && data[i + 2] === b ? run + 1 : 0;
        rows[x] = run >= w ? rows[x] + 1 : 0;
        if (rows[x] === h) found.push({ x: x - w / 2, y: y - h / 2 });
      }
    }
    return found;
  }, [r, g, b, w, h]);
}
const FACTORY = [0x3d, 0x3a, 0x52] as const;
const DRY = [0xe2, 0x57, 0x1e] as const;
const dryBars = (page: Page) => blocks(page, DRY, 12, 3);
/** Whether a province has a hub that is dry, by the stock that the server tells. */
const IS_DRY = "(p) => p.hub > 0 && !!p.own && p.own.stock * 10 < s.storage(p)";

/**
 * The provinces that the map shows as dry hubs, and those of them that are none. Only while the match is paused, at the
 * first zoom (closer up the sign of a full factory has the colour too) and with one pixel of the canvas to one of the page.
 */
async function shownDry(page: Page) {
  const bars = await dryBars(page);
  return page.evaluate(([bars, isDry]) => {
    const { store: s } = window.sandtable;
    const dry = new Function("s", `return ${isDry};`)(s) as (p: (typeof s.provinces)[number]) => boolean;
    const { left, top } = document.querySelector("canvas.map")!.getBoundingClientRect();
    const sites = s.provinces.map((_, id) => window.sandtable.screenOf(id)!);
    // What is painted belongs to the province that is nearest.
    const nearest = bars.map(({ x, y }) => {
      const far = sites.map((at) => Math.hypot(at.x - left - x, at.y - top - y));
      return far.indexOf(Math.min(...far));
    });
    const shown = [...new Set(nearest)];
    const key = (id: number) => s.static!.provinces[id].key;
    return { shown: shown.map(key), wrong: shown.filter((id) => !dry(s.provinces[id])).map(key) };
  }, [bars, IS_DRY] as const);
}

/** Screen position of a province, from a rule run in the page. */
async function pick(page: Page, which: "city" | "hub" | "bare") {
  // The bar of the corps may just have changed its size, and the map with it.
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.waitForFunction(() => window.sandtable.drawn);
  const city = await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId));
  return page.evaluate(([which, city]) => {
    const g = window.sandtable;
    const s = g.store;
    // Away from the list at the side, and behind the front.
    const free = (p: number) => {
      const at = g.screenOf(p)!;
      return document.elementFromPoint(at.x, at.y) instanceof HTMLCanvasElement && !s.divisionsIn(p).length;
    };
    const own = s.provinces.flatMap((p, id) => (p.own && id !== city && free(id) ? [id] : []));
    const id = which === "city" ? city : own.find((p) => (which === "hub") === s.provinces[p].hub > 0 && (which === "hub" || s.provinces[p].factory === 0))!;
    return { id, ...g.screenOf(id)! };
  }, [which, city] as const);
}

test("raise a division, find the button, and hear of what is ready", async ({ context }) => {
  const a = await context.newPage();
  await arrive(a);
  const key = await a.locator(".faction").first().getAttribute("data-key");
  await join(a, "alice", key!);
  await a.locator(".lobby button.primary").click();
  await expect(a.locator(".lobby")).toBeHidden();
  await pause(a);
  await a.locator(".speed", { hasText: "5" }).click();
  const tool = (name: string) => a.locator(".build-tool", { hasText: name });
  const toast = (text: string) => a.locator(".toast.link", { hasText: text });
  // While the match stands still: a notice that comes up meanwhile would move this one away.
  const follow = async (text: string) => {
    const box = (await toast(text).boundingBox())!;
    await a.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  };
  // How long a notice stays is not looked at here, and a busy machine may take longer to get to it.
  await a.evaluate(() => {
    const { toasts } = window.sandtable as unknown as { toasts: { show(text: string, kind?: string, ms?: number, go?: () => void): unknown } };
    const show = toasts.show.bind(toasts);
    toasts.show = (text, kind, ms, go) => show(text, kind, go ? 120_000 : ms, go);
  });

  await test.step("the tools say when it is late or dear", async () => {
    await a.locator('.mapmodes button[data-mode="economy"]').click();
    await expect(tool("생산 시설").locator(".worth")).toHaveText("생산 +2");
    await expect(tool("생산 시설").locator(".worth")).not.toHaveClass(/late/);
    // Orange only when there is no time left to build it: a level takes 35 hours.
    const left = (ticks: number) => a.evaluate((ticks) => {
      const g = window.sandtable as unknown as { store: { tick: number; status: { timeLimit: number } }; updateWorks(): void };
      g.store.status.timeLimit = g.store.tick + ticks;
      g.updateWorks();
    }, ticks);
    await left(34);
    await expect(tool("생산 시설").locator(".worth")).toHaveClass(/late/);
    await left(35);
    await expect(tool("생산 시설").locator(".worth")).not.toHaveClass(/late/);
    await left(1200 - (await a.evaluate(() => window.sandtable.store.tick)));
    await tool("생산 시설").click();
    const { half, cells } = await a.evaluate(() => ({
      half: window.sandtable.store.stockpile().stock / 2,
      cells: window.sandtable.store.provinces.flatMap((p, id) => (p.own && !p.factory ? [id] : [])),
    }));
    // The preview for strokes over more and more provinces, without drawing each by hand.
    const hint = (n: number) => a.evaluate((site) => {
      const g = window.sandtable as unknown as { site: object | null; showPreview(): void };
      g.site = { cells: site, last: { x: 0, y: 0 }, shift: false, from: null };
      g.showPreview();
      g.site = null;
      return document.querySelector(".hint")!.className;
    }, cells.slice(0, n));
    const dear = Math.floor(half / 2800) + 1;
    expect(await hint(dear - 1)).not.toContain("costly");
    expect(await hint(dear)).toContain("costly");
    await a.keyboard.press("Escape");
  });

  await test.step("the tool shows the hubs, and the corps that was selected comes first", async () => {
    // Without one it is the first corps, until the player says otherwise.
    const open = await pick(a, "hub");
    await a.mouse.click(open.x, open.y);
    const into = a.getByLabel("들어갈 군단");
    await expect(into).toHaveValue(String(await a.evaluate(() => window.sandtable.store.corps()[0].id)));
    await into.selectOption("0");
    await advance(a);
    await expect(into).toHaveValue("0");
    await a.keyboard.press("Escape");
    // A corps that is selected comes first on a click on the hub too, and is forgotten after that.
    const ids = await a.evaluate(() => window.sandtable.store.corps().map((c) => String(c.id)));
    for (const [key, value] of [["3", ids[2]], ["Escape", ids[0]]]) {
      await a.keyboard.press(key);
      const again = await pick(a, "hub");
      await a.mouse.click(again.x, again.y);
      await expect(into).toHaveValue(value);
    }
    await a.keyboard.press("Escape");
    await a.keyboard.press("2");
    await a.locator('.mapmodes button[data-mode="economy"]').click();
    expect((await blocks(a, FACTORY, 2, 2)).length, "small marks at the first zoom").toBeGreaterThan(10);
    // Some hubs at the front run dry within ten ticks, and the others do not.
    expect((await run(a, 60, `s.provinces.some(${IS_DRY})`)).ok, "a hub is dry").toBe(true);
    const { shown, wrong } = await shownDry(a);
    expect(wrong, "hubs with products that look dry").toEqual([]);
    expect(shown.length, "dry hubs that look dry").toBeGreaterThan(0);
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
    // The tool is done, and so is the corps it was taken up with.
    await a.keyboard.press("Escape");
    await a.mouse.click(hub.x, hub.y);
    await expect(a.getByLabel("들어갈 군단")).toHaveValue(ids[0]);
    await a.getByLabel("들어갈 군단").selectOption(String(corps));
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

  await test.step("the panel of a large city keeps the button in the window", async () => {
    for (const [width, height] of [[1440, 860], [1600, 900], [1280, 720]]) {
      await a.setViewportSize({ width, height });
      await a.keyboard.press("Escape");
      const city = await pick(a, "city");
      await a.evaluate((id) => (window.sandtable as unknown as { showProvince(p: number): void }).showProvince(id), city.id);
      const button = a.getByRole("button", { name: "창설", exact: true });
      const inside = await button.evaluate((b) => {
        const box = b.getBoundingClientRect();
        return document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2) === b;
      });
      expect(inside, `${width}×${height}`).toBe(true);
    }
    await a.setViewportSize({ width: 1440, height: 860 });
    await shot(a, "2-city");
  });

  await test.step("what is ready is told once, together, and leads there", async () => {
    await a.keyboard.press("Escape");
    const site = await pick(a, "bare");
    await tool("생산 시설").click();
    await a.mouse.click(site.x, site.y);
    await a.keyboard.press("Escape");
    await resume(a);
    await expect(toast("생산 시설 레벨 1 완공")).toBeVisible({ timeout: 60_000 });
    await pause(a);
    await shot(a, "3-built");
    await follow("생산 시설 레벨 1 완공");
    await expect(a.locator(".panel h2")).toHaveText(await a.evaluate((p) => window.sandtable.store.static!.provinces[p].name, site.id));
    await resume(a);
    await expect(toast("창설 완료")).toBeVisible({ timeout: 60_000 });
    await pause(a);
    const raised = await a.evaluate(() => window.sandtable.store.divisions.filter((d) => d.own && !window.sandtable.store.isShip(d)).length);
    expect(raised).toBe(31);
  });

  await test.step("a notice does not stand between the hand and the map", async () => {
    await a.keyboard.press("Escape");
    const middle = async () => {
      const box = (await toast("알림알림").boundingBox())!;
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    };
    const notice = async () => {
      await a.evaluate(() => {
        const g = window.sandtable as unknown as { toasts: { show(text: string, kind: string, ms: number, go: () => void): void }; went: number };
        g.went ??= 0;
        g.toasts.show("알림".repeat(12), "info", 60_000, () => void g.went++);
      });
      return middle();
    };
    const went = () => a.evaluate(() => (window.sandtable as unknown as { went: number }).went);
    const mark = () => a.evaluate(() => window.sandtable.screenOf(0)!);

    await a.keyboard.press("1");
    const p = await notice();
    const before = await mark();
    // Again and again in the same place, and in one jump out of the notice.
    for (const [i, steps] of [6, 6, 1].entries()) {
      await a.mouse.move(p.x, p.y);
      await a.mouse.down({ button: "middle" });
      await a.mouse.move(p.x, p.y + 60, { steps });
      await a.mouse.up({ button: "middle" });
      await a.mouse.move(p.x + 200, p.y - 200);
      expect((await mark()).y - before.y).toBeCloseTo(60 * (i + 1), 0);
      expect((await mark()).x).toBeCloseTo(before.x, 0);
    }
    // With the left button it is a rectangle, and no click on the notice.
    await a.mouse.move(p.x, p.y);
    await a.mouse.down();
    await a.mouse.move(p.x + 40, p.y - 30, { steps: 3 });
    await expect(a.locator(".marquee")).toBeVisible();
    await a.mouse.up();
    expect((await mark()).y - before.y).toBeCloseTo(180, 0);
    await a.keyboard.press("1");
    await a.mouse.move(p.x, p.y);
    await a.mouse.wheel(0, -100);
    await expect.poll(async () => (await mark()).y - before.y).not.toBeCloseTo(180, 0);

    const orders = () => a.evaluate(() => window.sandtable.ordersOf(window.sandtable.army)!.destination);
    const aim = await orders();
    await a.mouse.click(p.x, p.y, { button: "right" });
    await expect.poll(orders).not.toBe(aim);

    await a.locator('.mapmodes button[data-mode="economy"]').click();
    await tool("생산 시설").click();
    const works = await a.evaluate(() => window.sandtable.store.building.current().length);
    const q = await middle(); // the bar of the corps has gone, and the map is larger
    await a.mouse.move(q.x, q.y);
    await a.mouse.down();
    await a.mouse.move(q.x + 30, q.y, { steps: 3 });
    expect(await a.evaluate(() => (window.sandtable as unknown as { site: unknown }).site)).not.toBeNull();
    await a.keyboard.press("Escape");
    await a.mouse.up();
    expect(await went()).toBe(0);
    const planned = () => a.evaluate(() => window.sandtable.store.building.current().length);
    expect(await planned()).toBe(works);
    // With the tool in hand a click builds what lies below, and the notice stays. Without it the click is the notice's.
    await a.evaluate(({ x, y }) => {
      const g = window.sandtable;
      const site = g.store.provinces.findIndex((p) => p.own && !p.factory);
      const at = g.screenOf(site)!;
      g.cam.pan(x - at.x, y - at.y);
      g.requestDraw();
    }, q);
    await follow("알림알림");
    expect(await went()).toBe(0);
    expect(await planned()).toBe(works + 1);
    await a.keyboard.press("Escape");
    await expect(toast("알림알림")).toHaveCount(1);
    await a.waitForTimeout(600); // a click that is not the second of a double click
    await follow("알림알림");
    expect(await went()).toBe(1);
    expect(await planned()).toBe(works + 1);
    await expect(toast("알림알림")).toHaveCount(0);
    await a.keyboard.press("Escape");
  });

  await test.step("a division given up is asked for, with what is lost", async () => {
    // A hub raises from what lies in it and what the ways there carry: it takes all of them to spend everything.
    const hubs = await a.evaluate(() => window.sandtable.store.provinces.flatMap((p, id) => (p.own && p.hub > 0 ? [id] : [])));
    for (const hub of hubs) {
      await a.evaluate((id) => (window.sandtable as unknown as { showProvince(p: number): void }).showProvince(id), hub);
      await a.getByLabel("수", { exact: true }).selectOption("5");
      await a.getByRole("button", { name: "창설", exact: true }).click();
    }
    await resume(a);
    await expect(toast("허브의 재고가 바닥났습니다")).toBeVisible({ timeout: 30_000 });
    await expect(a.locator(".stockpile .value")).toHaveClass(/dry/);
    await pause(a);
    await expect(a.locator('.claim[data-line="manual"] .claim-received')).toHaveText(/^\+[1-9]\d*\/시간$/);
    await shot(a, "5-dry");
    expect((await dryBars(a)).length, "the bars of empty hubs").toBeGreaterThan(0);
    await advance(a, 60);
    await expect(toast("허브의 재고가 바닥났습니다")).toHaveCount(1);
  });
});
