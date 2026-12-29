// The preview of an order is what the staff takes on (issue #46, the second step of piece F), on the
// map of Europe at the fastest speed: what the pointer shows is what the click gives, also while the
// land changes hands under a pointer that rests; without a staff on the page orders can be given
// all the same; and a window that becomes smaller still lets the whole map be seen.

import { expect, type Page, test } from "@playwright/test";
import type { Mission } from "../src/store";
import { applied, join, pause, redrawn, run } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8117), viewport: { width: 1280, height: 800 } });

/** What the pointer shows. */
const shown = (page: Page) => page.evaluate(() => (window.sandtable["hl"].stroke?.mission ?? null) as Mission | null);

/** A province of a nation by what it holds, with the map around it clear of panels and markers. */
async function cellOf(page: Page, key: string, pick: "factory" | "border") {
  const id = await page.evaluate(([key, pick]) => {
    const g = window.sandtable;
    const { static: st, provinces, factionId } = g.store;
    const nation = st!.factions.find((f) => f.key === key)!.id;
    const own = provinces.flatMap((p, i) => (p.controller === nation ? [i] : []));
    const ours = (p: number) => provinces[p].controller === factionId;
    return pick === "factory" ? own.reduce((a, b) => (provinces[b].factory > provinces[a].factory ? b : a))
      : own.find((p) => st!.neighbours[p].some(ours))!;
  }, [key, pick] as const);
  // Close up, where a cell is larger than what may lie on it.
  await page.evaluate((id) => {
    const g = window.sandtable;
    const { bounds, typical, sites } = g.geometry!;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    g.cam.fit(bounds, width, height, 16, typical);
    g.cam.zoomAt({ x: 0, y: 0 }, 90 / (typical * g.cam.scale));
    const s = g.cam.toScreen(sites[id]);
    g.cam.pan(width / 2 - s.x, height / 2 - s.y);
    g.requestDraw();
  }, id);
  await redrawn(page);
  const at = (await page.evaluate((id) => window.sandtable.screenOf(id), id))!;
  return { id, ...at };
}

/**
 * A notice that leads elsewhere lies over the middle of the map, where these checks click, as the news of a match may: with a
 * tool in hand the click is the map's all the same. The news themselves go at once: a few of them would push it out.
 */
async function cover(page: Page) {
  await page.evaluate(() => {
    type Show = (text: string, kind?: string, ms?: number, go?: () => void, missed?: () => void) => HTMLElement;
    const g = window.sandtable as unknown as { toasts: { show: Show; dismiss(t: Element): void }; showProvince(id: number): void };
    if (document.querySelector(".toast.covers")) return;
    const show = g.toasts.show.bind(g.toasts);
    const notice = show("폴란드·발트 군함 1척이 그단스크 북서 가까운 바다에 보입니다", "info", 600_000, () => g.showProvince(0));
    notice.classList.add("covers");
    Object.assign(notice.style, { width: "400px", height: "500px" });
    g.toasts.show = (...news) => {
      const t = show(...news);
      g.toasts.dismiss(t);
      return t;
    };
    // Whether it lay there and could be followed when the button went down.
    addEventListener("mousedown", ({ clientX: x, clientY: y }) => {
      const box = document.querySelector(".toast.covers.link")?.getBoundingClientRect();
      const covered = !!box && x > box.left && x < box.right && y > box.top && y < box.bottom;
      Object.assign(window, { covered_: covered });
    }, true);
  });
  await expect(page.locator(".toast.covers")).toHaveClass(/link/);
}

/**
 * Points at a province of a nation with a tool and clicks: what the pointer showed has to be the
 * mission in that place of the plan, and the missions around it stay.
 */
async function give(page: Page, army: number, [key, tool, pick]: readonly [string, "r" | "f", "factory" | "border"], place = 0) {
  const before = (await applied(page, army)).queue;
  const at = await cellOf(page, key, pick);
  await cover(page);
  if (await page.evaluate(() => window.sandtable.tool) !== { r: "destroy", f: "front" }[tool]) await page.keyboard.press(tool);
  await page.mouse.move(at.x + 3, at.y);
  await page.mouse.move(at.x, at.y);
  const preview = await shown(page);
  expect(preview, `${tool} ${key}`).not.toBeNull();
  await page.mouse.click(at.x, at.y);
  expect(await page.evaluate(() => (window as unknown as { covered_: boolean }).covered_), "a notice lay over the click").toBe(true);
  const after = (await applied(page, army)).queue;
  expect(after[place], `${tool} ${key}`).toEqual(preview);
  expect(after.toSpliced(place, 1)).toEqual(before.toSpliced(place, 1));
  return after;
}

/** Takes a corps in hand with nothing to do. */
async function idle(page: Page, digit: string) {
  await page.keyboard.press("Escape");
  await page.keyboard.press(digit);
  await page.keyboard.press("x");
  const army = await page.evaluate(() => window.sandtable.army);
  expect((await applied(page, army)).queue).toEqual([]);
  return army;
}

test("the preview is what the staff takes on", async ({ page }) => {
  test.setTimeout(240_000);
  await join(page, "alice", "germany");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await page.locator(".speed", { hasText: "5" }).click();

  await test.step("a click gives what the pointer showed", async () => {
    for (const what of [
      ["poland", "r", "factory"], ["poland", "f", "border"], ["germany", "f", "factory"], ["germany", "r", "factory"], ["france", "r", "factory"], ["soviet", "r", "factory"],
    ] as const) {
      expect(await give(page, await idle(page, "1"), what)).toHaveLength(1);
    }
  });

  await test.step("so does one that goes after another, and one that takes its place", async () => {
    const army = await idle(page, "1");
    await give(page, army, ["germany", "f", "factory"]);
    await give(page, army, ["poland", "r", "factory"], 1);
    expect(await give(page, army, ["france", "f", "border"], 2)).toHaveLength(3);
    await page.locator(".queue .edit").nth(1).click();
    expect(await give(page, army, ["danube", "r", "factory"], 1)).toHaveLength(3);
    await page.locator(".queue .edit").nth(0).click();
    expect(await give(page, army, ["poland", "f", "border"], 0)).toHaveLength(3);
    await idle(page, "1");
  });

  await test.step("under a pointer that rests it follows the land as it changes hands", async () => {
    const target = await cellOf(page, "poland", "factory");
    const corps = await page.evaluate(() => window.sandtable.store.corps().map((c) => c.id));
    for (const [nth, id] of corps.entries()) {
      await page.keyboard.press(String(nth + 1));
      await page.keyboard.press("r");
      await page.mouse.click(target.x, target.y);
      expect((await applied(page, id)).queue).toHaveLength(1);
      await page.locator(".attack").click();
    }
    // The tool is still in hand: the preview of one more order.
    expect(await page.evaluate(() => window.sandtable.tool)).toBe("destroy");
    await page.mouse.move(target.x + 2, target.y);
    await page.mouse.move(target.x, target.y);
    await page.evaluate((cell) => {
      const g = window.sandtable;
      const s = g.store;
      const nation = s.provinces[cell].controller;
      const seen = { views: 0, changes: 0, wrong: [] as string[] };
      Object.assign(window, { seen_: seen });
      let held = s.provinces.map((p) => p.controller === nation);
      s.subscribe((change) => {
        if (change !== "delta") return;
        const now = s.provinces.map((p) => p.controller === nation);
        seen.changes += now.filter((own, i) => own !== held[i]).length;
        held = now;
        if (!now[cell]) return;
        seen.views++;
        // Worked out here once more, the plain way: all that hangs together with the cell.
        const land = new Set([cell]);
        for (const p of land) for (const q of s.static!.neighbours[p]) if (now[q] && s.static!.passable(q)) land.add(q);
        const mission = g["hl"].stroke?.mission;
        if (JSON.stringify([...land].sort((a, b) => a - b)) !== JSON.stringify(mission?.targets)) seen.wrong.push(`tick ${s.tick}: ${mission?.targets.length} of ${land.size}`);
      });
    }, target.id);
    expect((await shown(page))!.targets).toContain(target.id);
    await page.keyboard.press("Space"); // the pointer stays where it is
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "false");
    // On to the end of the nation: its land goes over to ours at once.
    expect((await run(page, 1500, "s.status.defeats.length > 0")).ok).toBe(true);
    const seen = await page.evaluate(() => (window as unknown as { seen_: { views: number; changes: number; wrong: string[] } }).seen_);
    expect(seen.changes).toBeGreaterThanOrEqual(12);
    expect(seen.views).toBeGreaterThan(10);
    expect(seen.wrong).toEqual([]);
    for (const what of [["germany", "f", "factory"], ["germany", "r", "factory"], ["danube", "f", "border"], ["soviet", "r", "border"]] as const) {
      expect(await give(page, await idle(page, "1"), what)).toHaveLength(1);
    }
    await page.keyboard.press("Escape");
  });

  await test.step("without a staff on the page orders can be given, and show with the plan", async () => {
    await page.evaluate(() => {
      const d = window.sandtable.store.designator as unknown as { staff: unknown; kept: unknown; load: unknown };
      Object.assign(d, { kept: [d.staff, d.load], staff: null, load: () => Promise.reject(new Error("no file")) });
    });
    const at = await cellOf(page, "france", "factory");
    await page.keyboard.press("2");
    const army = await page.evaluate(() => window.sandtable.army);
    await page.keyboard.press("x");
    expect((await applied(page, army)).queue).toEqual([]);
    await page.keyboard.press("r");
    await page.mouse.move(at.x + 3, at.y);
    await page.mouse.move(at.x, at.y);
    expect(await shown(page)).toBeNull();
    await expect(page.locator(".hint")).toHaveText("미리보기를 띄우지 못했습니다. 명령은 내릴 수 있고, 맡은 곳은 계획에 보입니다.");
    await page.mouse.click(at.x, at.y);
    const [mission] = (await applied(page, army)).queue;
    expect(mission.targets).toContain(at.id);
    // The brush goes on from stroke to stroke.
    await page.keyboard.press("Escape");
    await page.keyboard.press("2");
    await page.keyboard.press("x");
    expect((await applied(page, army)).queue).toEqual([]);
    await page.keyboard.press("g");
    for (const dx of [0, 100]) {
      await page.mouse.move(at.x + dx, at.y);
      await page.mouse.down();
      await page.mouse.move(at.x + dx + 4, at.y);
      expect((await shown(page))!.targets.length, "what is painted shows while the button is down").toBeGreaterThan(0);
      await page.mouse.up();
      expect(await page.evaluate(() => window.sandtable.tool)).toBe("occupy");
    }
    const { queue } = await applied(page, army);
    expect(queue).toHaveLength(1);
    expect(queue[0].targets.length).toBeGreaterThan(1);
    await page.keyboard.press("x");
    expect((await applied(page, army)).queue).toEqual([]);
    await page.keyboard.press("r");
    await page.mouse.move(at.x, at.y);
    await expect(page.locator(".hint")).toHaveText("미리보기를 띄우지 못했습니다. 명령은 내릴 수 있고, 맡은 곳은 계획에 보입니다.");
    // Once it is there again the preview shows.
    await page.evaluate(() => {
      const d = window.sandtable.store.designator as unknown as { kept: [unknown, unknown]; load: unknown; asked: number };
      Object.assign(d, { load: async () => d.kept[0], asked: -Infinity });
    });
    await page.mouse.move(at.x + 100, at.y); // to another cell, which asks for it again
    await page.mouse.move(at.x, at.y);
    await expect.poll(() => shown(page)).toEqual(mission);
    await page.keyboard.press("Escape");
  });

  await test.step("once the staff of the army is gone the pointer says so", async () => {
    const at = await cellOf(page, "france", "factory");
    await page.keyboard.press("2");
    await page.keyboard.press("r");
    await page.mouse.move(at.x + 3, at.y);
    await page.mouse.move(at.x, at.y);
    await expect(page.locator(".hint")).toContainText("본토 섬멸");
    await page.evaluate(() => {
      const session = window.sandtable.session as unknown as { staffBroken: boolean };
      session.staffBroken = true;
      window.sandtable["showPreview"]();
    });
    await expect(page.locator(".hint")).toHaveText("작전 계산이 멈춰 군단과 사단에 명령할 수 없습니다. 새로고침하면 다시 지휘합니다.");
    await expect(page.locator(".hint")).toHaveClass(/invalid/);
    await page.evaluate(() => Object.assign(window.sandtable.session, { staffBroken: false }));
    await page.keyboard.press("Escape");
  });

  await test.step("in a window that has become smaller the whole map can still be seen", async () => {
    await page.setViewportSize({ width: 2560, height: 1300 });
    await redrawn(page);
    await page.mouse.move(1200, 600);
    await page.mouse.down({ button: "middle" });
    await page.mouse.move(1260, 620, { steps: 3 });
    await page.mouse.up({ button: "middle" });
    await page.setViewportSize({ width: 1000, height: 600 });
    await redrawn(page);
    await page.mouse.move(500, 280);
    for (let i = 0; i < 25; i++) await page.mouse.wheel(0, 400);
    await page.waitForFunction(() => window.sandtable.cam.scale === window.sandtable.cam.minScale && window.sandtable.drawn);
    const size = await page.evaluate(() => {
      const g = window.sandtable;
      const { x0, y0, x1, y1 } = g.geometry!.bounds;
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      return { across: ((x1 - x0) * g.cam.scale) / map.width, down: ((y1 - y0) * g.cam.scale) / map.height };
    });
    expect(Math.max(size.across, size.down)).toBeLessThan(0.55);
  });
});
