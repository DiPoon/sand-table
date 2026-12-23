// What the player holds down while the match runs: strokes, drags and clicks
// that last over several ticks. Every tick brings a new view, which must not
// take them out of the player's hand. The other specs pause before they draw.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { join, pause, resume } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8101", viewport: { width: 1280, height: 760 } });

/** Waits for views to arrive while the button is down. */
async function ticks(page: Page, n: number) {
  const at = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
}

const spot = (page: Page, key: string) =>
  page.evaluate((key) => {
    const g = window.sandtable;
    return g.screenOf(g.store.static!.provinces.findIndex((p) => p.key === key))!;
  }, key);

/** Draws through the provinces at the pace of a hand, with ticks on the way. */
async function draw(page: Page, keys: string[]) {
  const [first, ...rest] = await Promise.all(keys.map((k) => spot(page, k)));
  await page.mouse.move(first.x, first.y);
  await page.mouse.down();
  for (const p of rest) {
    await ticks(page, 2);
    await page.mouse.move(p.x, p.y, { steps: 3 });
  }
  await ticks(page, 2);
  await page.mouse.up();
}

/** Presses and lets go only after several ticks. */
async function press(page: Page, selector: string) {
  // In one go: a tick may replace the element.
  const at = await page.evaluate((selector) => {
    const box = document.querySelector(selector)!.getBoundingClientRect();
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  }, selector);
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await ticks(page, 3);
  await page.mouse.up();
}

const row = (letter: string, from: number, to: number) =>
  Array.from({ length: to - from + 1 }, (_, i) => `${letter}0${from + i}`);

test("what is held down survives the ticks", async ({ context }) => {
  const a = await context.newPage();
  await join(a, "alice", "azure");
  await a.locator(".lobby button.primary").click();
  await expect(a.locator(".lobby")).toBeHidden();
  await a.locator(".speed", { hasText: "5" }).click();
  if (await a.locator(".pause").getAttribute("data-paused") === "true") await resume(a);
  const works = (kind: WorkKind) =>
    a.evaluate((kind) => window.sandtable.store.works.filter((w) => w.kind === kind).map((w) => [w.province, w.other]), kind);

  await test.step("building tools draw over every province on the way", async () => {
    await a.locator('.mapmodes button[data-mode="economy"]').click();
    for (const [tool, keys, kind, count] of [
      ["철도", row("c", 2, 7), WorkKind.RAIL, 5],
      ["허브", row("a", 4, 7), WorkKind.HUB, 4],
      ["생산 시설", row("c", 5, 7), WorkKind.FACTORY, 3], // the list at the side covers the others by now
    ] as const) {
      await a.locator(".build-tool", { hasText: tool }).click();
      await draw(a, keys);
      await expect.poll(async () => (await works(kind)).length, { message: tool, intervals: [50] }).toBe(count);
    }
    await a.keyboard.press("Escape");
  });

  await test.step("the map follows a drag with the middle button", async () => {
    const before = await spot(a, "b04");
    await a.mouse.move(640, 600);
    await a.mouse.down({ button: "middle" });
    for (const x of [660, 680, 700]) {
      await ticks(a, 2);
      await a.mouse.move(x, 600);
    }
    await a.mouse.up({ button: "middle" });
    expect((await spot(a, "b04")).x - before.x).toBeCloseTo(60, 0);
  });

  await test.step("a division picked from the list of a province", async () => {
    await a.locator('.mapmodes button[data-mode="political"]').click();
    const at = await a.evaluate(() => {
      const g = window.sandtable;
      const id = g.store.static!.provinces.findIndex((p) => p.key === "b07");
      const s = g.screenOf(id)!;
      return { x: s.x, y: s.y + g.geometry!.spacing[id] * g.cam.scale * 0.42 };
    });
    await a.mouse.click(at.x, at.y);
    await expect(a.locator(".panel .divlist li.own")).toHaveCount(2);
    await press(a, ".panel .divlist li.own");
    await expect.poll(() => a.evaluate(() => window.sandtable.selected.size)).toBe(1);
  });

  await test.step("what can be done in a province stays where it is while divisions come and go", async () => {
    await a.keyboard.press("Escape");
    const at = await a.evaluate(() => {
      const g = window.sandtable;
      const id = g.store.provinces.findIndex((p) => p.own && p.hub > 0);
      const s = g.screenOf(id)!;
      return { x: s.x, y: s.y + g.geometry!.spacing[id] * g.cam.scale * 0.42 };
    });
    await a.mouse.click(at.x, at.y);
    await expect(a.locator(".site-controls .raise-button")).toBeVisible();
    // None, some and more than fit, in turn with the ticks; in one list, and in the three of a battle.
    await a.evaluate(() => {
      const { store } = window.sandtable;
      const real = store.divisionsIn.bind(store);
      const own = store.divisions.filter((d) => d.own);
      store.divisionsIn = (id) => {
        const n = [0, 3, 40, 1][store.tick % 4];
        return [...real(id).slice(0, 0), ...Array.from({ length: n }, (_, i) => ({ ...own[i % own.length], retreating: store.tick % 8 > 3 && i % 2 > 0 }))];
      };
    });
    const seen = await a.evaluate(async () => {
      const { store } = window.sandtable;
      const places = new Set<string>();
      const lengths = new Set<number>();
      const until = store.tick + 16;
      while (store.tick < until) {
        const buttons = [...document.querySelectorAll(".site-controls .raise-button, .site-controls .build-hub, .site-controls .rally")];
        places.add(buttons.map((b) => Math.round(b.getBoundingClientRect().top)).join());
        lengths.add(document.querySelectorAll(".panel-here li").length);
        await new Promise((r) => setTimeout(r, 15));
      }
      return { places: [...places], lengths: [...lengths].sort((x, y) => x - y) };
    });
    expect(seen.lengths).toEqual(expect.arrayContaining([0, 1, 3, 40]));
    expect(seen.places).toHaveLength(1);
    await a.evaluate(() => delete (window.sandtable.store as { divisionsIn?: unknown }).divisionsIn);
    await a.keyboard.press("Escape");
  });

  await test.step("cards, orders and the brush of a corps", async () => {
    await press(a, '.army[data-army="1"]');
    await expect.poll(() => a.evaluate(() => window.sandtable.army)).toBe(1);
    await a.keyboard.press("g");
    await draw(a, ["b08", "b09", "b10"]);
    const targets = () => a.evaluate(() => window.sandtable.ordersOf(1)!.queue[0]?.targets.length ?? 0);
    await expect.poll(targets).toBe(3);
    await a.keyboard.press("Escape");
    await press(a, ".queue .edit");
    await expect(a.locator(".queue .edit")).toHaveAttribute("aria-pressed", "true");
    await a.keyboard.press("Escape");

    await a.locator(".create-field").click();
    await expect(a.locator(".field-army")).toHaveCount(1);
    await press(a, ".field-army");
    await expect(a.locator(".field-army")).toHaveAttribute("aria-pressed", "true");
    // Out of the frame again.
    const card = (await a.locator('.army[data-army="1"]').boundingBox())!;
    await a.mouse.move(card.x + 20, card.y + 20);
    await a.mouse.down();
    await ticks(a, 2);
    await a.mouse.move(card.x + 320, card.y + 22, { steps: 4 });
    await ticks(a, 2);
    await a.mouse.up();
    await expect.poll(() => a.evaluate(() => window.sandtable.store.army(1)!.parent)).toBe(0);
  });

  await test.step("an open list keeps its entries", async () => {
    await a.locator('.army[data-army="1"]').click();
    const commander = a.locator("select.commander");
    const kept = await commander.evaluateHandle((s: HTMLSelectElement) => [...s.options]);
    await commander.focus();
    await ticks(a, 3);
    expect(await commander.evaluate((s: HTMLSelectElement, kept) => kept.every((o, i) => s.options[i] === o), kept)).toBe(true);
    await expect(commander).toBeFocused();
    await a.keyboard.press("Escape");
  });
  await pause(a);
});
