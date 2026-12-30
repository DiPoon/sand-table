// What the player holds down while the match runs: strokes, drags and clicks
// that last over several ticks. Every tick brings a new view, which must not
// take them out of the player's hand. The other specs pause before they draw.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { advance, join, resume } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8101), viewport: { width: 1280, height: 760 } });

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

/** Ticks in which the panels are surely written anew: at speed 5 they are every 200 ms, four ticks. */
const WRITTEN = 7;

/** Presses and lets go only after the panels were written anew. */
async function press(page: Page, selector: string) {
  // In one go: a tick may replace the element.
  const at = await page.evaluate((selector) => {
    const box = document.querySelector(selector)!.getBoundingClientRect();
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  }, selector);
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await ticks(page, WRITTEN);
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

  await test.step("the ticks write the panels a few times a second, and what the player does writes them at once", async () => {
    const got = await a.evaluate(async () => {
      const g = window.sandtable as unknown as { armyBar: { update(...of: unknown[]): void }; panelsDue: unknown };
      const { store } = window.sandtable;
      const update = g.armyBar.update.bind(g.armyBar);
      const from = store.tick;
      let written = 0;
      let last = -1;
      g.armyBar.update = (...of) => {
        written++;
        last = store.tick;
        update(...of);
      };
      const until = async (done: () => unknown) => {
        while (!done()) await new Promise((next) => setTimeout(next, 5));
      };
      await until(() => store.tick >= from + 40);
      const [ticks, times] = [store.tick - from, written];
      if (times >= ticks / 2) return { ticks, times, behind: -1 }; // nothing is put off, and the wait below would not end
      // A tick has come that the panels do not show yet.
      await until(() => g.panelsDue && last < store.tick);
      document.body.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyQ", key: "q", bubbles: true }));
      const behind = store.tick - last;
      delete (g.armyBar as { update?: unknown }).update;
      return { ticks, times, behind };
    });
    expect(got.times).toBeGreaterThan(2);
    expect(got.times).toBeLessThan(got.ticks / 2);
    expect(got.behind).toBe(0);
  });

  await test.step("the card of a new corps is there in the tick that brings it", async () => {
    const cards = await a.evaluate(async () => {
      const { store } = window.sandtable;
      const g = window.sandtable as unknown as { panelsDue: unknown };
      const cards = () => document.querySelectorAll(".army[data-army]").length;
      const armies = store.armies;
      while (!g.panelsDue) await new Promise((next) => setTimeout(next, 5));
      // As if the next view had one more, and the one after it no longer.
      const [before, seen] = [cards(), [] as number[]];
      const stop = store.subscribe(() => seen.push(cards()));
      const tick = async () => {
        const from = store.tick;
        while (store.tick === from) await new Promise((next) => setTimeout(next, 1));
      };
      Object.defineProperty(store, "armies", { configurable: true, get: () => [...armies, { ...armies[0], id: 2, name: "2" }], set: () => {} });
      await tick();
      const more = seen.at(-1)!;
      delete (store as { armies?: unknown }).armies;
      store.armies = armies;
      await tick();
      stop();
      return [more - before, seen.at(-1)! - before];
    });
    expect(cards).toEqual([1, 0]);
  });

  await test.step("building tools draw over every province on the way", async () => {
    await a.locator('.mapmodes button[data-mode="economy"]').click();
    const list = a.locator("button.fold", { hasText: "자동 생산 목록" });
    await list.click(); // folded: it covers the cells where the strokes begin
    await expect(list).toHaveAttribute("aria-expanded", "false");
    for (const [tool, keys, kind, count] of [
      ["철도", row("c", 2, 7), WorkKind.RAIL, 5],
      ["허브", row("a", 4, 7), WorkKind.HUB, 4],
      ["생산 시설", row("c", 5, 7), WorkKind.FACTORY, 3],
    ] as const) {
      await a.locator(".build-tool", { hasText: tool }).click();
      await draw(a, keys);
      await expect.poll(async () => (await works(kind)).length, { message: tool, intervals: [50] }).toBe(count);
    }
    await list.click();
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
    // None, some and more than fit, in turn: each stays for five ticks, so that the panel shows every one. In one list, and in the three of a battle.
    await a.evaluate(() => {
      const { store } = window.sandtable;
      const real = store.divisionsIn.bind(store);
      const own = store.divisions.filter((d) => d.own);
      store.divisionsIn = (id) => {
        const turn = Math.floor(store.tick / 5);
        const n = [0, 3, 40, 1][turn % 4];
        return [...real(id).slice(0, 0), ...Array.from({ length: n }, (_, i) => ({ ...own[i % own.length], retreating: turn % 8 > 3 && i % 2 > 0 }))];
      };
    });
    const seen = await a.evaluate(async () => {
      const { store } = window.sandtable;
      const places = new Set<string>();
      const lengths = new Set<number>();
      const until = store.tick + 45;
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
    await ticks(a, WRITTEN);
    await a.mouse.move(card.x + 320, card.y + 22, { steps: 4 });
    await ticks(a, WRITTEN);
    await a.mouse.up();
    await expect.poll(() => a.evaluate(() => window.sandtable.store.army(1)!.parent)).toBe(0);
  });

  await test.step("an open list keeps its entries", async () => {
    await a.locator('.army[data-army="1"]').click();
    const commander = a.locator("select.commander");
    const kept = await commander.evaluateHandle((s: HTMLSelectElement) => [...s.options]);
    await commander.focus();
    await ticks(a, WRITTEN);
    expect(await commander.evaluate((s: HTMLSelectElement, kept) => kept.every((o, i) => s.options[i] === o), kept)).toBe(true);
    await expect(commander).toBeFocused();
    await a.keyboard.press("Escape");
  });

  await test.step("a key that is held down does what one press does; the speed and the brush go on", async () => {
    // As a keyboard does it: the key goes down again and again until it is let go.
    const hold = async (key: string, times = 20) => {
      for (let i = 0; i < times; i++) {
        await a.keyboard.down(key);
        await a.waitForTimeout(20);
      }
      await a.keyboard.up(key);
    };
    // What is asked of the server, and the tools that were in hand.
    await a.evaluate(() => {
      const g = window.sandtable as unknown as {
        control(cmd: { case: string; value: unknown }): unknown; setTool(tool: string | null): void; asked: string[]; tools: (string | null)[];
      };
      const [control, setTool] = [g.control.bind(g), g.setTool.bind(g)];
      [g.asked, g.tools] = [[], []];
      g.control = (cmd) => (g.asked.push(`${cmd.case} ${Object.values(cmd.value as object)}`), control(cmd));
      g.setTool = (tool) => (g.tools.push(tool), setTool(tool));
    });
    const told = (what: "asked" | "tools") => a.evaluate((what) => (window.sandtable as unknown as Record<string, unknown[]>)[what].splice(0), what);

    await a.keyboard.press("Escape");
    await a.locator('.army[data-army="1"]').click();
    await told("tools"); // Escape and the card put away what was in hand
    for (const [key, tool] of [["f", "front"], ["r", "destroy"], ["g", "occupy"]]) {
      await hold(key);
      expect(await told("tools"), key).toEqual([tool]);
    }
    const size = () => a.evaluate(() => (window.sandtable as unknown as { size: number }).size);
    await hold("BracketLeft", 9);
    expect(await size()).toBe(1);
    await hold("BracketRight", 9);
    expect(await size()).toBe(3);
    await a.keyboard.press("Escape");

    await hold("Space");
    await expect(a.locator(".pause")).toHaveAttribute("data-paused", "true");
    expect(await told("asked")).toEqual(["setPause true"]);
    await hold("Minus", 9);
    expect(await told("asked")).toEqual(["setSpeed 4", "setSpeed 3", "setSpeed 2", "setSpeed 1"]);

    // While it stands still, so that no corps comes between the presses but by them.
    const corps = () => a.evaluate(() => window.sandtable.store.corps().length);
    const before = await corps();
    await a.evaluate(() => {
      const g = window.sandtable as unknown as { selectArmy(id: number): void; selected: Set<number> };
      g.selectArmy(0);
      g.selected.add(window.sandtable.store.divisions.find((d) => d.own)!.id);
    });
    await a.keyboard.down("Control");
    await hold("9");
    await a.keyboard.up("Control");
    await advance(a, 2);
    expect(await corps()).toBe(before + 1);
  });
});
