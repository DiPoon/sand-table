// What a corps is at and what the game tells of it, on the map of Europe (issue #42): a corps
// sent somewhere keeps its operations, the card says what it waits for, the notices stay under
// the pointer and can be read again. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { advance, alone, applied, clickCell, focus, join, pause, planned, pointAt, redrawn, run } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: process.env.SANDTABLE_URL ?? url(8140), viewport: { width: 1440, height: 860 } });

async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/issue42-${name}.png` });
}

const toast = (page: Page, text: string) => page.locator(".toast:not(.gone)", { hasText: text });
const card = (page: Page, id: number) => page.locator(`.army[data-army="${id}"]`);

/** Shows a notice that leads somewhere, and waits until it can be followed. */
async function notice(page: Page, text: string, ms = 60_000) {
  await page.evaluate(([text, ms]) => {
    const g = window.sandtable as unknown as { announce(text: string, kind: string, ms: number, go: () => void): void; went: string[] };
    g.went ??= [];
    g.announce(text, "info", ms, () => g.went.push(text));
  }, [text, ms] as const);
}
const went = (page: Page) => page.evaluate(() => (window.sandtable as unknown as { went: string[] }).went);

test("a corps sent somewhere keeps its front, and says what it waits for", async ({ page }) => {
  test.setTimeout(300_000);
  await join(page, "alice", "germany");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await pause(page);
  await page.locator(".speed", { hasText: "5" }).click();
  const { corps, poland, berlin } = await page.evaluate(() => {
    const s = window.sandtable.store;
    const st = s.static!;
    const enemy = st.factions.find((f) => f.key === "poland")!.id;
    const ours = (p: number) => s.provinces[p].controller === s.factionId;
    return {
      corps: s.corps().map((a) => a.id),
      poland: st.provinces.find((p) => s.provinces[p.id].controller === enemy && st.neighbours[p.id].some(ours))!.id,
      berlin: st.provinces.find((p) => p.name === "베를린")!.id,
    };
  });
  const [one, two, three] = corps;

  await test.step("the same order twice in a row is one, and a front that others hold too says so", async () => {
    await page.keyboard.press("2");
    await page.keyboard.press("f");
    await focus(page, poland);
    await clickCell(page, poland);
    await applied(page, two);
    await clickCell(page, poland);
    await expect(toast(page, "하나로 둡니다")).toBeVisible();
    await pointAt(page, poland);
    await expect(page.locator(".hint")).toContainText("이미 목록의 끝에 있습니다");
    expect((await applied(page, two)).queue).toHaveLength(1);
    await expect(card(page, two).locator(".army-wait")).toHaveText("실행 전");

    // What is put behind it would wait without a word: this front has a border and no coast, and does not end either.
    expect((await applied(page, two)).queue[0]).toMatchObject({ ports: [], coast: [] });
    const waits = toast(page, "이 명령은 시작하지 않습니다");
    await expect(waits).toHaveCount(0);
    await page.keyboard.press("r");
    await clickCell(page, poland);
    await expect(waits).toContainText("섬멸(R), 전선(F)의 차례로");
    expect((await applied(page, two)).queue).toHaveLength(2);
    // Back to the front alone.
    await page.keyboard.press("x");
    await page.keyboard.press("f");
    await clickCell(page, poland);
    expect((await applied(page, two)).queue).toHaveLength(1);
    await page.keyboard.press("3");
    await page.keyboard.press("f");
    await clickCell(page, poland);
    await expect(toast(page, "제2군단도 이 국경을 맡고 있습니다")).toBeVisible();
    expect((await applied(page, three)).queue).toHaveLength(1);
    await shot(page, "shared-front");
    await page.keyboard.press("x");
  });

  await test.step("land an order is to take keeps the colour of its nation", async () => {
    // The share of the pixels around a province that the order leaves as they are.
    const around = (name: string) => page.evaluate((name) => {
      const g = window.sandtable;
      const at = g.screenOf(g.store.static!.provinces.find((p) => p.name === name)!.id)!;
      const map = document.querySelector<HTMLCanvasElement>("canvas.map")!;
      const { left, top } = map.getBoundingClientRect();
      return [...map.getContext("2d")!.getImageData(at.x - left - 60, at.y - top - 60, 120, 120).data];
    }, name);
    await page.keyboard.press("4");
    await focus(page, await page.evaluate(() => window.sandtable.store.static!.provinces.find((p) => p.name === "바르샤바")!.id));
    await redrawn(page);
    const before = await around("바르샤바");
    await page.keyboard.press("r");
    const warsaw = await page.evaluate(() => window.sandtable.store.static!.provinces.find((p) => p.name === "바르샤바")!.id);
    await clickCell(page, warsaw);
    await page.keyboard.press("Escape");
    await page.mouse.move(10, 400);
    await applied(page, corps[3]);
    await redrawn(page);
    const after = await around("바르샤바");
    let same = 0;
    for (let i = 0; i < before.length; i += 4) if ([0, 1, 2].every((k) => Math.abs(before[i + k] - after[i + k]) < 12)) same++;
    const share = same / (before.length / 4);
    expect(share).toBeGreaterThan(0.5);
    expect(share).toBeLessThan(0.95);
    await shot(page, "striped");
    await page.keyboard.press("x");
    await focus(page, poland);
  });

  await test.step("with a tool in hand a right-click only puts it down, with Shift too", async () => {
    await page.keyboard.press("2");
    await page.keyboard.press("v");
    await applied(page, two);
    const tool = () => page.evaluate(() => window.sandtable.tool);
    for (const [key, shift] of [["f", false], ["g", false], ["g", true]] as const) {
      await page.keyboard.press(key);
      expect(await tool()).not.toBeNull();
      if (shift) await page.keyboard.down("Shift");
      await clickCell(page, berlin, "right");
      if (shift) await page.keyboard.up("Shift");
      expect(await tool()).toBeNull();
    }
    expect(await planned(page, two)).toMatchObject({ running: true, queue: [{}] });
    expect((await planned(page, two)).destination).toBeUndefined();
  });

  const at = (id: number) => page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id).map((d) => d.province), id);

  const there = `s.army(${two}).destination === undefined`;
  await test.step("a right-click stops the front and gathers the corps; once all are there the front goes on", async () => {
    const posted = `s.divisions.filter((d) => d.own && d.army === ${two}).every((d) => !d.path.length)`;
    expect((await run(page, 400, posted)).ok).toBe(true);
    await expect(card(page, two).locator(".army-exec")).toHaveText("전선");
    const front = new Set((await planned(page, two)).queue[0].borders.map((b) => b.friendly));
    expect((await at(two)).every((p) => front.has(p))).toBe(true);
    const tall = (await page.locator(".armybar").boundingBox())!.height;
    await clickCell(page, berlin, "right");
    await expect.poll(async () => (await planned(page, two)).destination).toBe(berlin);
    expect(await applied(page, two)).toMatchObject({ running: false, resumes: true, queue: [{}] });
    await expect(card(page, two).locator(".army-exec")).toHaveText("모으는 중");
    await expect(page.locator(".task-status").first()).toHaveText("모이면 이어 감");
    expect((await page.locator(".armybar").boundingBox())!.height).toBe(tall);
    await shot(page, "gathering");
    // Where they were as it said so: the match runs on until the pause is heard, and the quickest leaves first.
    const gathered = await run(page, 400, there, `s.divisions.filter((d) => d.own && d.army === ${two}).map((d) => d.province)`);
    expect(gathered.ok).toBe(true);
    await expect(toast(page, "모두 모였습니다. 하던 작전으로 돌아갑니다.")).toBeVisible();
    expect(new Set(gathered.caught as number[])).toEqual(new Set([berlin]));
    expect(await planned(page, two)).toMatchObject({ running: true, queue: [{}] });
    await shot(page, "resumed");
    await advance(page, 2);
    expect((await run(page, 400, posted)).ok).toBe(true);
    expect((await at(two)).every((p) => front.has(p))).toBe(true);
    await expect(card(page, two).locator(".army-exec")).toHaveText("전선");
  });

  await test.step("stopped on the way it stays where it gathered, and the list of notices leads to the corps", async () => {
    await page.keyboard.press("2");
    await clickCell(page, berlin, "right");
    await applied(page, two);
    await advance(page, 3);
    await page.keyboard.press("c");
    expect(await applied(page, two)).toMatchObject({ destination: berlin, running: false, resumes: false, queue: [{}] });
    await expect(page.locator(".task-status").first()).toHaveText("모은 뒤 작전 실행을 기다림");
    expect((await run(page, 400, there)).ok).toBe(true);
    await expect(toast(page, "작전 실행(V)을 누르면 남은 작전으로 돌아갑니다.")).toBeVisible();
    await expect(card(page, two).locator(".army-wait")).toHaveText("모임");
    await shot(page, "gathered");
    await advance(page, 20);
    expect(new Set(await at(two))).toEqual(new Set([berlin]));
    await page.keyboard.press("v");
    expect(await applied(page, two)).toMatchObject({ running: true, queue: [{}] });
    await page.keyboard.press("1");
    await page.locator(".log-button").click();
    const entry = page.locator(".notice-log li", { hasText: "모두 모였습니다" });
    await expect(entry).toHaveCount(2);
    await expect(entry.last().locator("time")).toHaveText(/일차/);
    await shot(page, "log");
    await entry.last().locator(".link").click();
    expect(await page.evaluate(() => window.sandtable.army)).toBe(two);
    await page.locator(".log-button").click();
    await expect(page.locator(".notice-log")).toBeHidden();
  });

  await test.step("divisions under direct orders are counted in the panel, and picked from there", async () => {
    const own = await page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id).slice(0, 2).map((d) => d.id), one);
    // The bar keeps its height, and the map and the notices on it their places.
    const height = async () => (await page.locator(".armybar").boundingBox())!.height;
    await page.keyboard.press("1");
    const before = await height();
    for (const id of own) {
      await page.evaluate((id) => window.sandtable.selectOnly(id), id);
      await clickCell(page, berlin, "right");
    }
    await page.keyboard.press("1");
    const led = page.locator(".directly-led");
    await expect(led).toHaveText("직접 명령 중 2");
    expect(await height()).toBe(before);
    await shot(page, "direct");
    await led.click();
    expect(await page.evaluate(() => [...window.sandtable.selected].sort((a, b) => a - b))).toEqual(own);
    await page.keyboard.press("x");
    await page.keyboard.press("1");
    await expect(led).toHaveCount(0);
  });

  await test.step("what is raised for a corps stands in its list, with what holds it up", async () => {
    await page.evaluate((army) => {
      const g = window.sandtable;
      const hub = g.store.provinces.findIndex((p) => p.own && p.hub > 0 && !p.inBattle);
      g.session.command({ case: "raise", value: { province: hub, unitType: 0, armyId: army, count: 2 } });
    }, one);
    await advance(page, 4);
    await page.keyboard.press("1");
    const raising = page.locator(".roster-raising li");
    await expect(raising).toHaveCount(2);
    await expect(raising.first()).toHaveText(/^만드는 중 · (보병|기갑|돌파) · .+\d+% · .*(시간|부족|기다림)/);
    await shot(page, "raising");
  });

  await test.step("an attack that stands still for want of rested divisions says how many recover", async () => {
    // It marches through the enemy until none of it is fit to go on.
    await page.keyboard.press("2");
    await page.keyboard.press("x");
    await page.keyboard.press("r");
    await clickCell(page, poland);
    await page.keyboard.press("Escape");
    await page.keyboard.press("2");
    await page.keyboard.press("v");
    await applied(page, two);
    expect((await run(page, 600, `s.army(${two}).wait === 7`)).ok).toBe(true);
    await expect(card(page, two).locator(".army-wait")).toHaveText(/^회복 중 [1-8]$/);
    await expect(page.locator(".order-summary .army-wait")).toHaveText(/^대기 · 사단 [1-8]개 회복 중( · 사단 [1-8]개는 보급이 끊겨 회복하지 못함 · 길을 다시 이어야 함)?$/);
    await expect(page.locator(".order-summary")).toHaveAttribute("title", (await page.locator(".order-summary .army-wait").textContent())!);
    await shot(page, "recovering");
  });
});

test("a click with a tool in hand, or where a notice has gone by itself, is the map's while the match runs", async ({ page }) => {
  test.setTimeout(120_000);
  await join(page, "carol", "france");
  const start = page.locator(".lobby button.primary");
  if (await start.isVisible()) await start.click();
  await expect(page.locator(".lobby")).toBeHidden();
  await alone(page);
  await page.evaluate(() => window.sandtable.session.send({ case: "setPause", value: { paused: false } }));
  // The news of the match would come between: only those shown here are up.
  await page.evaluate(() => {
    const g = window.sandtable as unknown as { toasts: { show(text: string, ...rest: unknown[]): HTMLElement; dismiss(t: Element): void } };
    const show = g.toasts.show.bind(g.toasts);
    g.toasts.show = (text, ...rest) => {
      const t = show(text, ...rest);
      if (!text.startsWith("덮은 알림")) g.toasts.dismiss(t);
      return t;
    };
  });
  const own = await page.evaluate(() => {
    const { provinces, factionId } = window.sandtable.store;
    const cells = provinces.flatMap((p, i) => (p.controller === factionId ? [i] : []));
    return cells.reduce((a, b) => (provinces[b].factory > provinces[a].factory ? b : a));
  });
  /** A corps without orders in hand, its tool, and where on the map to click. */
  const take = async (tool: string) => {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await page.keyboard.press("1");
    await page.keyboard.press("x");
    const army = await page.evaluate(() => window.sandtable.army);
    expect((await applied(page, army)).queue).toEqual([]);
    if (tool) await page.keyboard.press(tool);
    await focus(page, own, false);
    return { army, at: (await page.evaluate((id) => window.sandtable.screenOf(id), own))! };
  };
  /** Shows a notice so high that it lies over the point. */
  const cover = async (text: string, { y }: { y: number }, ms = 60_000) => {
    await notice(page, text, ms);
    await toast(page, text).evaluate((t, y) => {
      t.style.height = `${t.getBoundingClientRect().bottom - y + 20}px`;
    }, y);
  };
  /** How much of the map a notice hides, from 0 to 1. */
  const hides = (text: string) => toast(page, text).evaluate((t) => {
    const [, , , alpha = "1"] = getComputedStyle(t).backgroundColor.match(/[\d.]+/g)!;
    return Number(alpha) * Number(getComputedStyle(t).opacity);
  });
  const cursor = () => page.evaluate(() => document.querySelector<HTMLElement>("canvas.map")!.style.cursor);
  const clear = async (text: string) => {
    await page.evaluate((text) => {
      const g = window.sandtable as unknown as { toasts: { dismiss(t: Element): void } };
      for (const t of document.querySelectorAll(".toast")) if (t.textContent === text) g.toasts.dismiss(t);
    }, text);
    await page.mouse.move(5, 300);
    await expect(page.locator(".toast")).toHaveCount(0);
  };

  await test.step("a tool gives its order through a notice, and without it the notice has the click", async () => {
    for (const tool of ["f", "g"]) {
      const { army, at } = await take(tool);
      const text = `덮은 알림 ${tool}`;
      await cover(text, at);
      await expect(toast(page, text)).toHaveClass(/link/);
      await page.mouse.move(at.x + 3, at.y);
      await page.mouse.move(at.x, at.y);
      expect(await cursor()).toBe("crosshair");
      await expect(toast(page, text)).not.toHaveClass(/over/);
      expect(await hides(text), "the cell aimed at shows through").toBeLessThan(0.5);
      await shot(page, `notice-aiming-${tool}`);
      await page.mouse.click(at.x, at.y);
      expect((await applied(page, army)).queue, tool).toHaveLength(1);
      expect(await page.evaluate(() => window.sandtable.tool)).not.toBeNull();
      expect((await went(page)) ?? []).not.toContain(text);
      // The tool is put down under a pointer that rests: the notice can be clicked again, and says so.
      await page.keyboard.press("Escape");
      expect(await page.evaluate(() => window.sandtable.tool)).toBeNull();
      expect(await cursor()).toBe("pointer");
      expect(await hides(text)).toBeGreaterThan(0.9);
      await expect(toast(page, text)).toHaveClass(/over/);
      await page.waitForTimeout(600); // a click that is not the second of a double click
      await page.mouse.click(at.x, at.y);
      expect((await went(page)).at(-1)).toBe(text);
      await clear(text);
    }
  });

  await test.step("a tool that goes with its orders leaves the notice as it is without one", async () => {
    const { army, at } = await take("f");
    const text = "덮은 알림 취소";
    await cover(text, at);
    await expect(toast(page, text)).toHaveClass(/link/);
    await page.mouse.move(at.x + 3, at.y);
    await page.mouse.move(at.x, at.y);
    await page.mouse.click(at.x, at.y);
    expect((await applied(page, army)).queue).toHaveLength(1);
    await expect(toast(page, text)).not.toHaveClass(/over/);
    await page.keyboard.press("x"); // under a pointer that rests
    expect(await page.evaluate(() => window.sandtable.tool)).toBeNull();
    expect(await cursor()).toBe("pointer");
    expect(await hides(text)).toBeGreaterThan(0.9);
    await expect(toast(page, text)).toHaveClass(/over/);
    expect((await applied(page, army)).queue).toEqual([]);
    await clear(text);
  });

  await test.step("the second of a double click is not the notice's when the first has put the tool down", async () => {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    const hub = await page.evaluate(() => {
      const g = window.sandtable;
      g.setBuildTool("raise");
      return g.store.building.raisingHubs()[0];
    });
    await focus(page, hub, false);
    const at = (await page.evaluate((id) => window.sandtable.screenOf(id), hub))!;
    const text = "덮은 알림 두 번";
    await cover(text, at);
    await expect(toast(page, text)).toHaveClass(/link/);
    await page.mouse.move(at.x, at.y);
    await page.mouse.dblclick(at.x, at.y);
    expect(await page.evaluate(() => window.sandtable.buildTool)).toBeNull();
    expect(await page.evaluate(() => window.sandtable["hl"].province)).toBe(hub);
    expect(await went(page)).not.toContain(text);
    // A click later on is the notice's.
    await page.waitForTimeout(600);
    await page.mouse.click(at.x, at.y);
    expect((await went(page)).at(-1)).toBe(text);
    await clear(text);
    await page.keyboard.press("Escape");
  });

  await test.step("a right click orders through a notice", async () => {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    const division = await page.evaluate((own) => {
      const g = window.sandtable;
      const d = g.store.divisions.find((d) => d.own && !g.store.isShip(d) && d.province !== own && !d.path.length)!;
      g.selected.clear();
      g.selected.add(d.id);
      return d.id;
    }, own);
    await focus(page, own, false);
    const at = (await page.evaluate((id) => window.sandtable.screenOf(id), own))!;
    await cover("덮은 알림 오른쪽", at);
    await expect(toast(page, "덮은 알림 오른쪽")).toHaveClass(/link/);
    await page.mouse.click(at.x, at.y, { button: "right" });
    await expect.poll(() => page.evaluate((id) => window.sandtable.store.division(id)!.path.at(-1), division)).toBe(own);
    expect(await went(page)).not.toContain("덮은 알림 오른쪽");
    await clear("덮은 알림 오른쪽");
  });

  await test.step("where one went by itself under a resting pointer the first click is the map's", async () => {
    const { at } = await take("");
    await page.keyboard.press("Escape");
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { click: (...args: unknown[]) => void; clicks: number };
      const click = g.click.bind(g);
      g.clicks = 0;
      g.click = (...args) => {
        g.clicks++;
        click(...args);
      };
    });
    await cover("덮은 알림 저절로", at, 1000);
    // With another above it its place stays empty for a while, and that one does not come down under the pointer.
    await notice(page, "덮은 알림 위");
    await page.mouse.move(at.x, at.y);
    await page.waitForFunction(() => !!document.querySelector(".toast.gone"));
    await page.mouse.click(at.x, at.y);
    await expect(page.locator(".toast.gone")).toHaveCount(1);
    expect(await went(page)).not.toContain("덮은 알림 위");
    expect(await page.evaluate(() => (window.sandtable as unknown as { clicks: number }).clicks)).toBe(1);
  });

  await test.step("they come up beside the list of the economy map, not over it", async () => {
    await page.keyboard.press("Escape");
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    const wide = page.viewportSize()!;
    for (const width of [660, 820, 1280]) {
      await page.setViewportSize({ width, height: 800 });
      await page.evaluate(() => {
        const g = window.sandtable as unknown as { toasts: { show(text: string, ...rest: unknown[]): HTMLElement } };
        g.toasts.show("덮은 알림 · 제3함대의 구축함 3척이 지쳐서 도버 앞바다에서 기다립니다 · 제자리 둘레나 돌아갈 길에서 적 군함을 봤습니다", "info", 4000);
      });
      const toast = page.locator(".toast").last();
      const [list, box] = [(await page.locator(".works").boundingBox())!, (await toast.boundingBox())!];
      expect(box.x).toBeGreaterThan(list.x + list.width);
      expect(box.x + box.width).toBeLessThanOrEqual(width - 12);
      await page.screenshot({ path: `test-results/screens/notices-economy-${width}.png` });
    }
    await page.setViewportSize(wide);
  });
});

test("notices stay where they are under the pointer while the match runs", async ({ page }) => {
  // Another nation in the match of the test before, or the host of a fresh one.
  await join(page, "bob", "iberia");
  const start = page.locator(".lobby button.primary");
  if (await start.isVisible()) await start.click();
  await expect(page.locator(".lobby")).toBeHidden();
  await alone(page);
  const placed = (b: { x: number; y: number; width: number; height: number }) => ({ x: Math.round(b.x), y: Math.round(b.y), width: b.width, height: b.height });
  const box = async (text: string) => placed((await toast(page, text).boundingBox())!);
  const over = async (text: string) => {
    const b = await box(text);
    const p = { x: b.x + b.width / 2, y: b.y + b.height / 2 };
    await page.mouse.move(p.x, p.y);
    return p;
  };

  await test.step("new ones and those that go move nothing, and the click lands", async () => {
    await page.evaluate(() => window.sandtable.session.send({ case: "setPause", value: { paused: false } }));
    await notice(page, "첫째 알림", 1500);
    await notice(page, "둘째 알림");
    await expect(toast(page, "둘째 알림")).toHaveClass(/link/);
    const p = await over("둘째 알림");
    const before = await box("둘째 알림");
    await notice(page, "셋째 알림은 조금 더 깁니다");
    expect((await box("셋째")).y).toBeLessThan(before.y);
    expect(await box("둘째 알림")).toEqual(before);
    // The first is below, and its time is over.
    await expect(toast(page, "첫째 알림")).toHaveCount(0);
    expect(await box("둘째 알림")).toEqual(before);
    await shot(page, "notices");
    await page.mouse.click(p.x, p.y);
    expect(await went(page)).toEqual(["둘째 알림"]);
    await page.mouse.move(p.x, p.y - 300);
    await expect(page.locator(".toast.gone")).toHaveCount(0);
  });

  await test.step("the second of a double click hits neither the next notice nor the map", async () => {
    // Every click that reaches the map.
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { click: (...args: unknown[]) => void; clicks: number };
      const click = g.click.bind(g);
      g.clicks = 0;
      g.click = (...args) => {
        g.clicks++;
        click(...args);
      };
    });
    const clicks = () => page.evaluate(() => (window.sandtable as unknown as { clicks: number }).clicks);
    // With another above it, and the one at the top.
    await notice(page, "아래 알림");
    await notice(page, "위 알림");
    await expect(toast(page, "위 알림")).toHaveClass(/link/);
    for (const name of ["아래 알림", "위 알림"]) {
      const p = await over(name);
      await page.mouse.click(p.x, p.y, { clickCount: 2 });
      expect((await went(page)).at(-1)).toBe(name);
      expect(await clicks(), name).toBe(0);
      await page.mouse.move(p.x, p.y - 300);
      await expect(page.locator(".toast.gone")).toHaveCount(0);
    }
    // Elsewhere, and once the hand has been away, the map has its clicks.
    await page.mouse.click(700, 200);
    expect(await clicks()).toBe(1);
  });

  await test.step("the one under the pointer is not pushed out by the fourth", async () => {
    // These two steps count them: the match, whose factories stop one after another, adds none.
    await pause(page);
    // Nor what happened just before and is still to be told.
    await page.waitForFunction(() => {
      const { news, armyNews } = window.sandtable as unknown as { news: unknown[]; armyNews: unknown[] };
      return !news.length && !armyNews.length;
    });
    for (let i = 1; i <= 3; i++) await notice(page, `쌓인 알림 ${i}`);
    // Those of the steps before are gone by now, or go first.
    await expect(page.locator(".toast:not(.gone)")).toHaveCount(3);
    await expect(toast(page, "쌓인 알림 3")).toHaveClass(/link/);
    await over("쌓인 알림 1");
    const before = await box("쌓인 알림 1");
    await notice(page, "넷째");
    await notice(page, "다섯째");
    expect(await box("쌓인 알림 1")).toEqual(before);
    await page.mouse.click(before.x + before.width / 2, before.y + before.height / 2);
    expect((await went(page)).at(-1)).toBe("쌓인 알림 1");
    await page.mouse.move(before.x, before.y - 400);
    await expect(page.locator(".toast.gone")).toHaveCount(0);
  });

  await test.step("one that others push out is counted at the list, and can be read there", async () => {
    for (let i = 1; i <= 7; i++) await notice(page, `${i}번 소식`);
    await expect(page.locator(".toast:not(.gone)")).toHaveCount(3);
    const pushed = Number(await page.locator(".log-button .badge").textContent());
    expect(pushed).toBeGreaterThanOrEqual(4);
    await page.locator(".log-button").click();
    await expect(page.locator(".log-button .badge")).toBeHidden();
    const lines = page.locator(".notice-log li .link");
    await expect(lines.last()).toHaveText("7번 소식");
    // What comes while the pointer is on a line moves it nowhere.
    const line = lines.filter({ hasText: "3번 소식" });
    await line.hover();
    const before = placed((await line.boundingBox())!);
    await notice(page, "새 소식");
    expect(placed((await line.boundingBox())!)).toEqual(before);
    await line.click();
    expect((await went(page)).at(-1)).toBe("3번 소식");
    await page.locator(".log-button").click();
    await page.evaluate(() => window.sandtable.session.send({ case: "setPause", value: { paused: false } }));
  });

  await test.step("what there is no room for is one line below them, that moves none and opens the list", async () => {
    await page.evaluate(() => window.sandtable.session.send({ case: "setPause", value: { paused: true } }));
    await page.waitForFunction(() => window.sandtable.store.status!.paused);
    const more = page.locator(".toasts .folded");
    await expect(more).toBeHidden(); // the list was open meanwhile
    for (let i = 1; i <= 3; i++) await notice(page, `쪽지 ${i}`);
    const [before, last] = [Number((/\d+/.exec((await more.textContent())!) ?? [0])[0]), await box("쪽지 3")];
    await notice(page, "쪽지 4");
    await notice(page, "쪽지 5");
    await expect(more).toHaveText(`외 ${before + 2}개`);
    await expect(page.locator(".toast:not(.gone)")).toHaveCount(3);
    // One place for all of them, whatever stands above it.
    expect((await more.boundingBox())!.y).toBeGreaterThan(last.y);
    const at = (await more.boundingBox())!;
    await page.waitForTimeout(600); // one that just came up takes no click
    await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
    await expect(more).toHaveClass(/over/);
    // Counted since the step before.
    await page.evaluate(() => void ((window.sandtable as unknown as { clicks: number }).clicks = 0));
    const clicks = () => page.evaluate(() => (window.sandtable as unknown as { clicks: number }).clicks);
    // The second of a double click is not meant for the map, which has that place by then.
    await page.mouse.dblclick(at.x + at.width / 2, at.y + at.height / 2);
    await expect(page.locator(".notice-log")).toBeVisible();
    expect(await clicks()).toBe(0);
    await expect(more).toBeHidden();
    await expect(page.locator(".notice-log li", { hasText: "쪽지 1" })).toHaveCount(1);
    await page.locator(".log-button").click();
    // With a tool in hand the click is the map's.
    await page.mouse.move(at.x, at.y - 400);
    await notice(page, "쪽지 6");
    await expect(more).toBeVisible();
    await page.waitForTimeout(600);
    await page.keyboard.press("1");
    await page.keyboard.press("f");
    const low = (await more.boundingBox())!;
    await page.mouse.move(low.x + low.width / 2, low.y + low.height / 2);
    await expect(more).not.toHaveClass(/over/);
    await page.mouse.click(low.x + low.width / 2, low.y + low.height / 2);
    expect(await clicks()).toBe(1);
    await expect(page.locator(".notice-log")).toBeHidden();
    await page.keyboard.press("x");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await page.mouse.move(low.x, low.y - 400);
    // It goes with the last of them.
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { toasts: { dismiss(t: Element): void } };
      for (const t of document.querySelectorAll(".toast:not(.gone)")) g.toasts.dismiss(t);
    });
    await expect(more).toBeHidden();
    await page.evaluate(() => window.sandtable.session.send({ case: "setPause", value: { paused: false } }));
  });

  await test.step("a hand drags the map and a list stays open while they come", async () => {
    const start = await page.evaluate(() => ({ x: window.sandtable.cam.x, y: window.sandtable.cam.y }));
    await notice(page, "끄는 동안의 알림");
    const p = await over("끄는 동안의 알림");
    await page.mouse.down({ button: "middle" });
    await page.mouse.move(p.x + 30, p.y + 10, { steps: 3 });
    await notice(page, "또 하나");
    await page.mouse.move(p.x + 60, p.y + 20, { steps: 3 });
    await page.mouse.up({ button: "middle" });
    const end = await page.evaluate(() => ({ x: window.sandtable.cam.x, y: window.sandtable.cam.y }));
    expect(Math.abs(end.x - start.x) + Math.abs(end.y - start.y)).toBeGreaterThan(0);
    expect(await went(page)).not.toContain("끄는 동안의 알림");
  });
});
