// Divisions picked with a rectangle, and the map moved by the keyboard and from the edge of the
// screen (issue #75), on the map of Europe. What a rectangle takes is worked out here from the
// counters as they were last drawn, apart from the page's own reckoning. The checks do not lean on
// each other, but they share a page: the match goes on. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { fitted, pause, redrawn, resume } from "./army-match";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");

const VIEW = { width: 1280, height: 800 };

interface Point { x: number; y: number }
interface Box extends Point { w: number; h: number }
/** What is drawn for divisions: its middle on the page, and the own ones it stands for. */
interface Mark extends Box { own: number[]; others: number; kind: "division" | "folded" | "stack" }

declare global {
  interface Window {
    /** The marks of the last drawing. */
    marks(): Mark[];
    /** The marks as they were drawn when a button last went up, and the tick. */
    release: { marks: Mark[]; tick: number };
  }
}

let page: Page;

test.beforeAll(async ({ browser }) => {
  page = await browser.newPage({ baseURL: "http://127.0.0.1:8118", viewport: VIEW, hasTouch: true });
  await page.addInitScript(() => {
    window.marks = () => {
      const g = window.sandtable;
      const { boxes } = g["renderer"] as unknown as { boxes: { x: number; y: number; w: number; h: number; hit: { division?: number; stack?: number[]; overflow?: number } }[] };
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      const alone = new Set(boxes.map((b) => b.hit.division));
      return boxes.map(({ x, y, w, h, hit }) => {
        const all = hit.stack ?? (hit.division !== undefined ? [hit.division]
          : g.store.divisionsIn(hit.overflow!).filter((d) => !alone.has(d.id)).map((d) => d.id));
        const own = all.filter((id) => g.store.division(id)?.own);
        const kind = hit.stack ? "stack" : hit.division !== undefined ? "division" : "folded";
        return { x: map.x + x + w / 2, y: map.y + y + h / 2, w, h, own, others: all.length - own.length, kind };
      });
    };
    // Before the page hears of it.
    addEventListener("pointerup", () => (window.release = { marks: window.marks(), tick: window.sandtable?.store.tick }), true);
  });
  await page.goto("/");
  await page.getByLabel("이름").fill("alice");
  await page.locator('.faction[data-key="germany"]').click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => window.sandtable?.store.joined);
  const start = page.locator(".lobby button.primary");
  if (await start.isVisible()) await start.click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
});

test.afterAll(() => page.close());

test.beforeEach(async () => {
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await page.mouse.move(640, 400);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await page.locator('.mapmodes button[data-mode="political"]').click();
  await look();
});

/** Puts a province in the middle, with cells of so many pixels; none for the whole map. */
async function look(at = -1, cell = 0) {
  await page.evaluate(([at, cell]) => {
    const g = window.sandtable;
    const { bounds, typical, sites } = g.geometry!;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    g.cam.fit(bounds, width, height, 16, typical);
    if (at >= 0) {
      g.cam.zoomAt({ x: 0, y: 0 }, cell / (typical * g.cam.scale));
      const s = g.cam.toScreen(sites[at]);
      g.cam.pan(width / 2 - s.x, height / 2 - s.y);
    }
    g.requestDraw();
  }, [at, cell] as const);
  await redrawn(page);
}

const marks = () => page.evaluate(() => window.marks());
const selected = () => page.evaluate(() => [...window.sandtable.selected].sort((a, b) => a - b));
const camera = () => page.evaluate(() => ({ x: window.sandtable.cam.x, y: window.sandtable.cam.y, scale: window.sandtable.cam.scale }));
/** How far the land has moved on the screen since then, in pixels. */
async function moved(from: { x: number; y: number }) {
  const to = await camera();
  return { x: (from.x - to.x) * to.scale, y: (from.y - to.y) * to.scale };
}
const rectangle = () => page.locator(".marquee");
const inside = (m: Point, a: Point, b: Point) =>
  m.x >= Math.min(a.x, b.x) && m.x <= Math.max(a.x, b.x) && m.y >= Math.min(a.y, b.y) && m.y <= Math.max(a.y, b.y);
const ownIn = (all: Mark[], a: Point, b: Point) => all.filter((m) => inside(m, a, b)).flatMap((m) => m.own).sort((x, y) => x - y);

/** Points of the bare map, clear of panels and counters. */
const bare = () => page.evaluate(() => {
  const canvas = document.querySelector("canvas.map")!;
  const { x, y, width, height } = canvas.getBoundingClientRect();
  const out: Point[] = [];
  for (let py = y + 14; py < y + height - 14; py += 26) {
    for (let px = x + 14; px < x + width - 14; px += 26) {
      if (document.elementFromPoint(px, py) === canvas && !window.sandtable.probe(px, py).hit) out.push({ x: px, y: py });
    }
  }
  return out;
});

/** The own divisions that stood between these points when the button went up: from far, markers can shift a little with every drawing. */
const released = async (a: Point, b: Point) => ownIn((await page.evaluate(() => window.release)).marks, a, b);

/** Two corners on bare ground with a rectangle between them that suits, and no mark on its border. The smallest that does. */
async function corners(suits: (within: Mark[], all: Mark[]) => boolean): Promise<[Point, Point]> {
  const [all, free] = [await marks(), await bare()];
  let best: [Point, Point] | null = null;
  let least = Infinity;
  for (const a of free) for (const b of free) {
    const size = (b.x - a.x) * (b.y - a.y);
    if (b.x - a.x < 20 || b.y - a.y < 20 || size >= least) continue;
    if (all.some((m) => inside(m, { x: a.x - 5, y: a.y - 5 }, { x: b.x + 5, y: b.y + 5 }) && !inside(m, { x: a.x + 5, y: a.y + 5 }, { x: b.x - 5, y: b.y - 5 }))) continue;
    if (suits(all.filter((m) => inside(m, a, b)), all)) [best, least] = [[a, b], size];
  }
  if (!best) throw new Error("no such rectangle on the map");
  return best;
}

async function drag(a: Point, b: Point, button: "left" | "middle" = "left") {
  await page.mouse.move(a.x, a.y);
  await page.mouse.down({ button });
  await page.mouse.move((a.x + b.x) / 2, (a.y + b.y) / 2, { steps: 3 });
  await page.mouse.move(b.x, b.y, { steps: 3 });
  await page.mouse.up({ button });
}

const shot = async (name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/select-${name}.png` });
};

/** The own province with the most divisions in it, and how many there are. */
const crowded = () => page.evaluate(() => {
  const count = new Map<number, number>();
  for (const d of window.sandtable.store.divisions) if (d.own) count.set(d.province, (count.get(d.province) ?? 0) + 1);
  return [...count].sort((a, b) => b[1] - a[1] || a[0] - b[0])[0];
});

test("a drag over bare land draws a rectangle and picks the own divisions in it", async () => {
  // From far: markers that stand for several, with those of others among them.
  const [a, b] = await corners((within, all) => within.filter((m) => m.own.length > 1).length >= 2 && within.some((m) => m.others)
    && all.some((m) => m.own.length && !within.includes(m)));
  const at = await camera();
  const want = ownIn(await marks(), a, b);
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await expect(rectangle()).toBeHidden();
  await page.mouse.move(b.x, b.y, { steps: 5 });
  await expect(rectangle()).toBeVisible();
  const box = (await rectangle().boundingBox())!;
  for (const [is, should] of [[box.x, a.x], [box.y, a.y], [box.x + box.width, b.x], [box.y + box.height, b.y]]) expect(Math.abs(is - should)).toBeLessThan(2);
  expect(await selected(), "nothing is picked before it is let go").toEqual([]);
  await shot("far");
  await page.mouse.up();
  await expect(rectangle()).toBeHidden();
  expect(await selected()).toEqual(want);
  expect(want.length).toBeGreaterThan(2);
  expect(await camera(), "the map stays").toEqual(at);

  // They go where the right button says, and into a corps by its number.
  const home = (await crowded())[0];
  const dest = await page.evaluate(({ home, ids }) => {
    const { store } = window.sandtable;
    const at = new Set(ids.map((id) => store.division(id)!.province));
    return store.static!.neighbours[home].find((p) => store.provinces[p].own && store.static!.passable(p) && !at.has(p))!;
  }, { home, ids: want });
  await look(dest, 60);
  const to = (await page.evaluate((p) => window.sandtable.screenOf(p), dest))!;
  await page.mouse.click(to.x, to.y, { button: "right" });
  await expect.poll(() => page.evaluate((ids) => ids.map((id) => window.sandtable.store.division(id)!.path.at(-1)), want)).toEqual(want.map(() => dest));
  await page.keyboard.press("Control+1");
  await expect.poll(() => page.evaluate((ids) => ids.map((id) => window.sandtable.store.corpsNumber(window.sandtable.plans.corpsOf(window.sandtable.store.division(id)!))), want)).toEqual(want.map(() => 1));
});

test("a rectangle takes those folded into the +N of a crowded province, and Shift adds", async () => {
  const [home, n] = await crowded();
  expect(n).toBeGreaterThan(1);
  await look(home, 60);
  const all = await marks();
  const fold = all.find((m) => m.kind === "folded" && m.own.length)!;
  expect(fold, "a province with more divisions than counters").toBeTruthy();
  const [a, b] = await corners((within) => within.some((m) => m.x === fold.x && m.y === fold.y));
  await drag(a, b);
  const first = await selected();
  expect(first).toEqual(ownIn(all, a, b));
  expect(first).toEqual(expect.arrayContaining(fold.own));

  // Another place, on top of these. What was picked already stays, also where the rectangles overlap.
  await redrawn(page);
  const now = await marks();
  const [c, d] = await corners((within) => within.some((m) => m.own.some((id) => !first.includes(id))) && within.some((m) => m.own.some((id) => first.includes(id))));
  await page.keyboard.down("Shift");
  await drag(c, d);
  await page.keyboard.up("Shift");
  const both = [...new Set([...first, ...ownIn(now, c, d)])].sort((x, y) => x - y);
  expect(both.length).toBeGreaterThan(first.length);
  expect(await selected()).toEqual(both);
  await shot("added");
  // Without it the new ones take their place, and bare land lets go of all.
  await redrawn(page);
  const last = ownIn(await marks(), c, d);
  await drag(c, d);
  expect(await selected()).toEqual(last);
  await redrawn(page);
  const [e, f] = await corners((within) => !within.length);
  await page.keyboard.down("Shift");
  await drag(e, f);
  await page.keyboard.up("Shift");
  expect(await selected()).toEqual(last);
  await drag(e, f);
  expect(await selected()).toEqual([]);
});

test("a drag that starts on a division draws a rectangle too; a press alone picks as before", async () => {
  const [home] = await crowded();
  await look(home, 60);
  const open = (await page.evaluate(() => window.marks().filter((m) => m.kind === "division" && m.own.length
    && [-1, 1].every((s) => document.elementFromPoint(m.x + s * m.w, m.y + s * m.h) === document.querySelector("canvas.map")))));
  const [from] = open;
  const free = await bare();
  const to = free.filter((p) => Math.abs(p.x - from.x) > 40 && Math.abs(p.y - from.y) > 40)
    .sort((p, q) => Math.hypot(p.x - from.x, p.y - from.y) - Math.hypot(q.x - from.x, q.y - from.y))[0];
  // From the far corner of the counter, so that its middle is within.
  const a = { x: from.x + (to.x > from.x ? 2 - from.w / 2 : from.w / 2 - 2), y: from.y + (to.y > from.y ? 2 - from.h / 2 : from.h / 2 - 2) };
  const want = ownIn(await marks(), a, to);
  expect(want).toContain(from.own[0]);
  const at = await camera();
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 5 });
  await expect(rectangle()).toBeVisible();
  await page.mouse.up();
  expect(await selected()).toEqual(want);
  expect(await camera()).toEqual(at);

  await page.keyboard.press("Escape");
  await redrawn(page);
  // A hand that shakes a little is clicking.
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + 2, from.y + 1);
  await expect(rectangle()).toBeHidden();
  await page.mouse.up();
  expect(await selected()).toEqual(from.own);
  // One that slips a little further, but not off the counter, means it as well.
  await page.keyboard.press("Escape");
  await redrawn(page);
  await drag({ x: from.x + 1, y: from.y + 1 }, { x: from.x + 6, y: from.y + 4 });
  expect(await selected()).toEqual(from.own);
  await page.keyboard.press("Escape");
  const [ground] = await bare();
  await page.mouse.click(ground.x, ground.y);
  expect(await selected()).toEqual([]);
  expect(await page.evaluate(() => window.sandtable["hl"].province)).toBe(await page.evaluate(({ x, y }) => window.sandtable.probe(x, y).province, ground));
});

test("with a corps in hand a rectangle picks divisions; with its tools a drag does what it did", async () => {
  await page.keyboard.press("1");
  expect(await page.evaluate(() => window.sandtable.army)).toBeGreaterThan(0);
  await fitted(page); // the bar has grown
  await look();
  const [a, b] = await corners((within) => within.some((m) => m.own.length));
  const want = ownIn(await marks(), a, b);
  await drag(a, b);
  expect(await selected()).toEqual(want);
  expect(await page.evaluate(() => window.sandtable.army)).toBe(0);

  await page.keyboard.press("Escape");
  await page.keyboard.press("1");
  await page.keyboard.press("g");
  let at = await camera();
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(b.x, b.y, { steps: 5 });
  await expect(rectangle()).toBeHidden();
  expect(await page.evaluate(() => window.sandtable["stroke"])).not.toBeNull();
  await page.keyboard.press("Escape");
  await page.mouse.up();
  expect(await camera()).toEqual(at);
  // The other tools take a click, and a drag moves the map under them.
  await page.keyboard.press("1");
  await page.keyboard.press("f");
  await redrawn(page);
  at = await camera();
  await drag(a, { x: a.x + 50, y: a.y + 30 });
  const by = await moved(at);
  expect(by.x).toBeCloseTo(50, 0);
  expect(by.y).toBeCloseTo(30, 0);
  expect(await page.evaluate(() => window.sandtable.tool)).toBe("front");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");

  // On the economy map: the same rectangle, until a building tool is in hand.
  await page.locator('.mapmodes button[data-mode="economy"]').click();
  await look();
  const [c, d] = await corners((within) => within.some((m) => m.own.length));
  const there = ownIn(await marks(), c, d);
  await drag(c, d);
  expect(await selected()).toEqual(there);
  await page.keyboard.press("Escape");
  await page.locator(".build-tool", { hasText: "허브" }).click();
  await page.mouse.move(c.x, c.y);
  await page.mouse.down();
  await page.mouse.move(d.x, d.y, { steps: 5 });
  await expect(rectangle()).toBeHidden();
  expect(await page.evaluate(() => window.sandtable["site"])).not.toBeNull();
  await page.keyboard.press("Escape");
  await page.mouse.up();
});

test("Escape and the right button drop the rectangle, and what was picked stays", async () => {
  const [a, b] = await corners((within) => within.some((m) => m.own.length));
  await drag(a, b);
  const before = await selected();
  expect(before.length).toBeGreaterThan(0);
  await redrawn(page);
  const [c, d] = await corners((within) => !within.length);
  // An order would be sent through here, and a menu asked for is an order.
  await page.evaluate(() => {
    const w = window as unknown as { sent: number; menus: number };
    [w.sent, w.menus] = [0, 0];
    window.sandtable.session.move = () => ++w.sent;
    document.querySelector("canvas.map")!.addEventListener("contextmenu", () => w.menus++);
  });
  const right = async () => {
    await page.mouse.down({ button: "right" });
    // The browser of the checks asks for no menu while the left button is down; those of players do.
    await page.locator("canvas.map").dispatchEvent("contextmenu", { button: 2, clientX: d.x, clientY: d.y });
  };
  for (const drop of [() => page.keyboard.press("Escape"), right, () => page.evaluate(() => window.dispatchEvent(new Event("blur")))]) {
    await page.mouse.move(c.x, c.y);
    await page.mouse.down();
    await page.mouse.move(d.x, d.y, { steps: 3 });
    await expect(rectangle()).toBeVisible();
    await drop();
    await expect(rectangle()).toBeHidden();
    await page.mouse.move(d.x + 8, d.y, { steps: 2 });
    await expect(rectangle()).toBeHidden();
    await page.mouse.up();
    await page.mouse.up({ button: "right" });
    expect(await selected()).toEqual(before);
  }
  const seen = await page.evaluate(() => {
    delete (window.sandtable.session as { move?: unknown }).move; // the one above
    const { sent, menus } = window as unknown as { sent: number; menus: number };
    return { sent, menus };
  });
  expect(seen.menus).toBeGreaterThan(0);
  expect(seen.sent).toBe(0);
});

test("a rectangle goes on over panels, the bar and the edge of the window, and ends at the edge of the map", async () => {
  await page.keyboard.press("1"); // the bar below, and the list at the side
  await redrawn(page);
  const map = (await page.locator("canvas.map").boundingBox())!;
  const panel = (await page.locator(".panel").boundingBox())!;
  const free = await bare();
  const start = free.filter((p) => p.x < panel.x - 60).sort((p, q) => p.y - q.y || p.x - q.x)[0];
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(panel.x + 40, panel.y + 60, { steps: 4 });
  await expect(rectangle()).toBeVisible();
  await page.mouse.move(map.x + map.width - 30, map.y + map.height + 40, { steps: 4 });
  await expect(rectangle()).toBeVisible();
  await page.mouse.move(VIEW.width + 60, VIEW.height + 60, { steps: 4 });
  const box = (await rectangle().boundingBox())!;
  expect(box.x + box.width).toBeLessThanOrEqual(map.x + map.width + 0.5);
  expect(box.y + box.height).toBeLessThanOrEqual(map.y + map.height + 0.5);
  const want = ownIn(await marks(), start, { x: map.x + map.width, y: map.y + map.height });
  expect(await page.evaluate(() => getSelection()!.toString()), "no text is marked on the way").toBe("");
  await shot("over-panels");
  await page.mouse.up();
  expect(want.length).toBeGreaterThan(0);
  expect(await selected()).toEqual(want);
});

test("the arrow keys and WASD move the map for as long as they are down", async () => {
  await look((await crowded())[0], 60);
  for (const [keys, x, y] of [
    [["w"], 0, 1], [["a"], 1, 0], [["s"], 0, -1], [["d"], -1, 0],
    [["ArrowUp"], 0, 1], [["ArrowLeft"], 1, 0], [["ArrowDown"], 0, -1], [["ArrowRight"], -1, 0],
    [["w", "d"], -1, 1], [["ArrowDown", "a"], 1, -1], [["Shift", "D"], -1, 0],
  ] as const) {
    const at = await camera();
    for (const k of keys) await page.keyboard.down(k);
    await page.waitForTimeout(150);
    const half = await moved(at);
    await page.waitForTimeout(150);
    for (const k of keys) await page.keyboard.up(k);
    const by = await moved(at);
    const name = keys.join("+");
    expect([Math.sign(Math.round(by.x)), Math.sign(Math.round(by.y))], name).toEqual([x, y]);
    expect(Math.hypot(by.x, by.y), `${name} goes on`).toBeGreaterThan(Math.hypot(half.x, half.y) + 20);
    if (x && y) expect(Math.abs(by.x), "aslant").toBeGreaterThan(20);
    if (x && y) expect(Math.abs(by.y), "aslant").toBeGreaterThan(20);
    const still = await camera();
    await page.waitForTimeout(80);
    expect(await camera(), `${name} is up`).toEqual(still);
    await look((await crowded())[0], 60);
  }
  // Both ways at once stand still, and a window that is left lets go of the keys.
  let at = await camera();
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await page.keyboard.down("a");
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  at = await camera();
  await page.waitForTimeout(100);
  expect(await camera()).toEqual(at);
  await page.keyboard.up("a");

  // In a field for text they write.
  await page.evaluate(() => {
    const field = document.createElement("input");
    field.id = "field";
    document.querySelector(".mapwrap")!.append(field);
    field.style.position = "absolute";
    field.focus();
  });
  at = await camera();
  await page.keyboard.type("wasd");
  await page.keyboard.down("ArrowLeft");
  await page.waitForTimeout(100);
  await page.keyboard.up("ArrowLeft");
  expect(await camera()).toEqual(at);
  expect(await page.locator("#field").inputValue()).toBe("wasd");
  await page.locator("#field").evaluate((e) => e.remove());

  // The middle button and the wheel are as they were.
  await drag({ x: 500, y: 300 }, { x: 560, y: 340 }, "middle");
  expect((await moved(at)).x).toBeCloseTo(60, 0);
  expect((await moved(at)).y).toBeCloseTo(40, 0);
  await page.mouse.wheel(0, -200);
  await expect.poll(async () => (await camera()).scale).toBeGreaterThan(at.scale);
});

test("the keys leave the middle of the screen on the map", async () => {
  await page.keyboard.down("a");
  await page.waitForTimeout(2500);
  const [middle, left] = await page.evaluate(() => {
    const { cam, geometry } = window.sandtable;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    return [cam.toWorld({ x: width / 2, y: height / 2 }).x, geometry!.bounds.x0];
  });
  await page.keyboard.up("a");
  expect(middle).toBeCloseTo(left, 0);
});

test("X takes orders back, and S no longer does", async () => {
  const [home] = await crowded();
  const { id, dest } = await page.evaluate((home) => {
    const { store } = window.sandtable;
    const dest = store.static!.neighbours[home].find((p) => store.provinces[p].own && store.static!.passable(p))!;
    return { id: store.divisions.find((d) => d.own && d.province === home)!.id, dest };
  }, home);
  await look(dest, 60);
  await page.evaluate((id) => window.sandtable.selectOnly(id), id);
  await redrawn(page);
  const to = (await page.evaluate((p) => window.sandtable.screenOf(p), dest))!;
  await page.mouse.click(to.x, to.y, { button: "right" });
  const goes = () => page.evaluate((id) => window.sandtable.store.division(id)!.path.at(-1), id);
  await expect.poll(goes).toBe(dest);
  await expect(page.locator(".hint")).toContainText("X 명령 취소");
  await expect(page.locator(".cancel-orders kbd")).toHaveText("X");
  const at = await camera();
  await page.keyboard.press("s", { delay: 100 });
  expect((await moved(at)).y).toBeLessThan(0);
  await expect(page.locator(".hint")).not.toContainText("S 명령");
  expect(await page.evaluate(() => window.sandtable["recalls"].size)).toBe(0);
  expect(await goes()).toBe(dest);
  await page.keyboard.press("x");
  await expect.poll(goes).toBe(undefined);
  await page.keyboard.press("Escape");
  await page.keyboard.press("1");
  await expect(page.locator(".hint")).toContainText("X 명령 취소");
  await expect(page.locator(".armybar kbd", { hasText: /^X$/ })).toHaveCount(1);
  await expect(page.locator(".armybar kbd", { hasText: /^S$/ })).toHaveCount(0);
});

test("the edge of the screen moves the map when the page fills it, and only then", async () => {
  await look((await crowded())[0], 60);
  const rest = async (x: number, y: number) => {
    await page.mouse.move(640, 400);
    const at = await camera();
    await page.mouse.move(x, y);
    await page.waitForTimeout(250);
    const by = await moved(at);
    await page.mouse.move(640, 400);
    const still = await camera();
    await page.waitForTimeout(80);
    expect(await camera(), "it stops away from the edge").toEqual(still);
    await look((await crowded())[0], 60);
    return [Math.sign(Math.round(by.x)), Math.sign(Math.round(by.y))];
  };
  const edges = [[0, 400, 1, 0], [VIEW.width - 1, 400, -1, 0], [640, 0, 0, 1], [640, VIEW.height - 1, 0, -1], [0, 0, 1, 1]] as const;
  for (const [x, y] of edges) expect(await rest(x, y), `in a window ${x},${y}`).toEqual([0, 0]);
  await page.evaluate(() => document.documentElement.requestFullscreen());
  await page.waitForFunction(() => document.fullscreenElement && innerWidth > 0);
  for (const [x, y, dx, dy] of edges) expect(await rest(x, y), `on the whole screen ${x},${y}`).toEqual([dx, dy]);
  // A hand that drags the map to the edge moves it itself.
  const at = await camera();
  await page.mouse.move(640, 400);
  await page.mouse.down({ button: "middle" });
  await page.mouse.move(VIEW.width - 1, 400, { steps: 4 });
  await page.waitForTimeout(200);
  expect((await moved(at)).x).toBeCloseTo(VIEW.width - 641, 0);
  await page.mouse.move(640, 400, { steps: 4 });
  await page.mouse.up({ button: "middle" });
  await look((await crowded())[0], 60);
  // A rectangle grows over the land that comes into view, from where it was begun.
  const [a] = await bare();
  const from = await page.evaluate(({ x, y }) => {
    const map = document.querySelector("canvas.map")!.getBoundingClientRect();
    return window.sandtable.cam.toWorld({ x: x - map.x, y: y - map.y });
  }, a);
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(VIEW.width - 1, 500, { steps: 4 });
  await page.waitForTimeout(300);
  await page.mouse.move(900, 500);
  await redrawn(page);
  const start = await page.evaluate((from) => {
    const map = document.querySelector("canvas.map")!.getBoundingClientRect();
    const s = window.sandtable.cam.toScreen(from);
    return { x: s.x + map.x, y: s.y + map.y };
  }, from);
  expect(start.x).toBeLessThan(a.x - 50);
  const want = ownIn(await marks(), start, { x: 900, y: 500 });
  await page.mouse.up();
  expect(want.length).toBeGreaterThan(0);
  expect(await selected()).toEqual(want);
  await page.evaluate(() => document.exitFullscreen());
});

test("a rectangle holds on to the land where it began, and takes what is out of sight by then", async () => {
  await look((await crowded())[0], 60);
  const map = (await page.locator("canvas.map").boundingBox())!;
  const ground = (p: Point) => page.evaluate(({ x, y }) => window.sandtable.cam.toWorld({ x, y }), { x: p.x - map.x, y: p.y - map.y });
  const onScreen = async (p: Point) => {
    const s = await page.evaluate((p) => window.sandtable.cam.toScreen(p), p);
    return { x: s.x + map.x, y: s.y + map.y };
  };
  const first = (await marks()).filter((m) => m.own.length && m.x > map.x + 20 && m.x < map.x + 400 && m.y > map.y + 60 && m.y < 600);
  expect(first.length).toBeGreaterThan(0);
  const a = (await bare()).filter((p) => p.x < Math.min(...first.map((m) => m.x)) + 150).sort((p, q) => p.y - q.y || p.x - q.x)[0];
  const b = { x: 760, y: 620 };
  const from = await ground(a);
  const early = ownIn(await marks(), a, b);
  expect(early.length).toBeGreaterThan(3);
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(b.x, b.y, { steps: 4 });
  await page.keyboard.down("d");
  await page.waitForFunction((x) => window.sandtable.cam.toScreen({ x, y: 0 }).x < -500, from.x);
  await page.keyboard.up("d");
  await redrawn(page);
  const want = ownIn(await marks(), await onScreen(from), b);
  expect(want).toEqual(expect.arrayContaining(early));
  expect((await rectangle().boundingBox())!.x, "what is drawn ends with the map").toBeGreaterThanOrEqual(map.x - 0.5);
  await page.mouse.up();
  expect(await selected()).toEqual(want);

  // The wheel under a pointer that rests takes the rectangle along.
  await page.keyboard.press("Escape");
  await look((await crowded())[0], 60);
  const [c, d] = await corners((within) => within.some((m) => m.own.length));
  const began = await ground(c);
  await page.mouse.move(c.x, c.y);
  await page.mouse.down();
  await page.mouse.move(d.x, d.y, { steps: 4 });
  const scale = (await camera()).scale;
  await page.mouse.wheel(0, -150);
  await expect.poll(async () => (await camera()).scale).toBeGreaterThan(scale);
  await redrawn(page);
  const box = (await rectangle().boundingBox())!;
  expect(Math.abs(box.x - (await onScreen(began)).x)).toBeLessThan(2);
  expect(Math.abs(box.y - (await onScreen(began)).y)).toBeLessThan(2);
  expect(Math.abs(box.x - c.x)).toBeGreaterThan(5);
  // Let go just after the map moved, before it is drawn: what is there now, not what was.
  const there = await page.evaluate(() => {
    const g = window.sandtable;
    g.cam.pan(-4000, 0);
    const canvas = document.querySelector("canvas.map")!;
    const { x, y } = canvas.getBoundingClientRect();
    canvas.dispatchEvent(new PointerEvent("pointerup", { pointerId: 1, pointerType: "mouse", clientX: x + 700, clientY: y + 400, bubbles: true }));
    return [...g.selected].sort((a, b) => a - b);
  });
  await page.mouse.up();
  await redrawn(page);
  expect(there).toEqual(ownIn(await marks(), await onScreen(began), { x: map.x + 700, y: map.y + 400 }));
});

test("a press means the land it was on, also while the keys move the map", async () => {
  await look((await crowded())[0], 60);
  const map = (await page.locator("canvas.map").boundingBox())!;
  const p = (await bare()).filter((q) => q.x > 300 && q.x < 700 && q.y > 250 && q.y < 500)[0];
  await page.evaluate(() => {
    const w = window as unknown as { on: Point; cell: number };
    document.querySelector("canvas.map")!.addEventListener("pointerdown", (e) => {
      const { clientX, clientY } = e as PointerEvent;
      const r = document.querySelector("canvas.map")!.getBoundingClientRect();
      w.on = window.sandtable.cam.toWorld({ x: clientX - r.x, y: clientY - r.y });
      w.cell = window.sandtable.probe(clientX, clientY).province;
    });
  });
  const seen = () => page.evaluate(() => {
    const { on, cell } = window as unknown as { on: Point; cell: number };
    return { on, cell };
  });
  await page.mouse.move(p.x, p.y);
  await page.keyboard.down("d");
  await page.mouse.down();
  await page.waitForTimeout(150);
  await page.mouse.up();
  await page.keyboard.up("d");
  const { cell } = await seen();
  expect(await page.evaluate(() => window.sandtable["hl"].province)).toBe(cell);
  expect(await page.evaluate(({ x, y }) => window.sandtable.probe(x, y).province, p), "it is elsewhere by now").not.toBe(cell);

  await look((await crowded())[0], 60);
  await page.keyboard.down("d");
  await page.mouse.down();
  await page.waitForTimeout(150);
  await page.keyboard.up("d");
  await page.mouse.move(p.x + 60, p.y + 60, { steps: 3 });
  await redrawn(page);
  const { on } = await seen();
  const at = await page.evaluate((on) => window.sandtable.cam.toScreen(on), on);
  const box = (await rectangle().boundingBox())!;
  expect(Math.abs(box.x - Math.max(map.x, at.x + map.x))).toBeLessThan(2);
  expect(at.x + map.x).toBeLessThan(p.x - 50);
  await page.mouse.up();
});

test("a tool taken in hand drops the rectangle, and shows the land that goes by under a pointer that rests", async () => {
  await page.keyboard.press("1");
  await fitted(page);
  await look((await crowded())[0], 60);
  const [a, b] = await corners((within) => within.some((m) => m.own.length));
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(b.x, b.y, { steps: 3 });
  await expect(rectangle()).toBeVisible();
  await page.keyboard.press("f");
  await expect(rectangle()).toBeHidden();
  await page.mouse.up();
  expect(await selected()).toEqual([]);
  expect(await page.evaluate(() => window.sandtable.tool)).toBe("front");
  expect(await page.evaluate(() => window.sandtable.army)).toBeGreaterThan(0);

  await page.mouse.move(b.x + 1, b.y);
  const under = () => page.evaluate(({ x, y }) => [window.sandtable["hl"].hover, window.sandtable.probe(x, y).province], { x: b.x + 1, y: b.y });
  const [before] = await under();
  await page.keyboard.press("d", { delay: 250 });
  const [hover, cell] = await under();
  expect(cell).not.toBe(before);
  expect(hover).toBe(cell);
});

test("in a running match the rectangle stays, and takes what stands in it when it is let go", async () => {
  // A division sets out for the next province, and walks out of a rectangle close around it.
  const walk = await page.evaluate(() => {
    const { store } = window.sandtable;
    const st = store.static!;
    for (const d of store.divisions) {
      if (!d.own || store.divisionsIn(d.province).length !== 1) continue;
      const dest = st.neighbours[d.province].find((p) => store.provinces[p].own && st.passable(p));
      if (dest !== undefined) return { id: d.id, from: d.province, dest };
    }
    throw new Error("no division that stands alone");
  });
  await look(walk.from, 110);
  await page.evaluate((id) => window.sandtable.selectOnly(id), walk.id);
  await redrawn(page);
  const to = (await page.evaluate((p) => window.sandtable.screenOf(p), walk.dest))!;
  await page.mouse.click(to.x, to.y, { button: "right" });
  await expect.poll(() => page.evaluate((id) => window.sandtable.store.division(id)!.path.length, walk.id)).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  await redrawn(page);
  const at = (await page.evaluate((id) => window.sandtable.counterOf(id), walk.id))!;
  const size = (await marks()).find((m) => m.own[0] === walk.id)!;
  // The far corner is on the side it leaves for, just past its middle.
  const way = { x: Math.sign(to.x - at.x) || 1, y: Math.sign(to.y - at.y) || 1 };
  const a = { x: at.x - way.x * (size.w / 2 + 14), y: at.y - way.y * (size.h / 2 + 14) };
  const b = { x: at.x + way.x * 6, y: at.y + way.y * 6 };
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(b.x, b.y, { steps: 4 });
  await expect(rectangle()).toBeVisible();
  expect(ownIn(await marks(), a, b)).toContain(walk.id);
  // Held down over many ticks, with a look at every drawing.
  const tick = await page.evaluate(() => {
    const e = document.querySelector<HTMLElement>(".marquee")!;
    const w = window as unknown as { gone: number };
    w.gone = 0;
    const size = JSON.stringify(e.getBoundingClientRect());
    const from = window.sandtable.store.tick;
    const look = () => {
      if (window.release.tick > from) return;
      if (!e.isConnected || !e.getClientRects().length || JSON.stringify(e.getBoundingClientRect()) !== size) w.gone++;
      requestAnimationFrame(look);
    };
    look();
    // By message: a button would take the pointer.
    window.sandtable.session.send({ case: "setPause", value: { paused: false } });
    return window.sandtable.store.tick;
  });
  await page.waitForFunction(({ id, a, b, tick }) => {
    if (window.sandtable.store.tick < tick + 8) return false;
    const m = window.marks().find((m) => m.own.includes(id))!;
    return m.x < Math.min(a.x, b.x) || m.x > Math.max(a.x, b.x) || m.y < Math.min(a.y, b.y) || m.y > Math.max(a.y, b.y);
  }, { id: walk.id, a, b, tick });
  await page.mouse.up();
  const ids = await released(a, b);
  const end = await page.evaluate(() => window.release.tick);
  expect(end).toBeGreaterThan(tick + 3);
  expect(await page.evaluate(() => (window as unknown as { gone: number }).gone)).toBe(0);
  expect(ids).not.toContain(walk.id);
  expect(await selected()).toEqual(ids);

  // The whole map, at the full speed, over and over: always those that stood there when it was let go.
  await look();
  const [c, d] = await corners((within) => within.filter((m) => m.own.length).length >= 2);
  for (let i = 0; i < 5; i++) {
    await drag(c, d);
    const ids = await released(c, d);
    expect(ids.length).toBeGreaterThan(1);
    expect(await selected()).toEqual(ids);
  }
});

test("in a running match the keys move the map without a break", async () => {
  await look((await crowded())[0], 60);
  await resume(page);
  const from = await page.evaluate(() => window.sandtable.store.tick);
  const at = await camera();
  await page.keyboard.down("d");
  await page.waitForFunction((t) => window.sandtable.store.tick > t + 8, from);
  const half = await moved(at);
  await page.waitForTimeout(150);
  expect((await moved(at)).x).toBeLessThan(half.x - 20);
  await page.keyboard.up("d");
});

test("one finger moves the map, and a tap picks", async () => {
  await look((await crowded())[0], 60);
  const cdp = await page.context().newCDPSession(page);
  const touch = (type: "touchStart" | "touchMove" | "touchEnd", points: Point[]) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: points });
  const [a] = await corners((within) => within.some((m) => m.own.length));
  const at = await camera();
  await touch("touchStart", [a]);
  for (const s of [20, 40, 60, 80]) await touch("touchMove", [{ x: a.x + s, y: a.y + s / 2 }]);
  await expect(rectangle()).toBeHidden();
  await touch("touchEnd", []);
  expect((await moved(at)).x).toBeCloseTo(80, 0);
  expect((await moved(at)).y).toBeCloseTo(40, 0);
  expect(await selected()).toEqual([]);
  await redrawn(page);
  const own = (await page.evaluate(() => window.marks().find((m) => m.kind === "division" && m.own.length
    && document.elementFromPoint(m.x, m.y) === document.querySelector("canvas.map"))))!;
  await page.touchscreen.tap(own.x, own.y);
  expect(await selected()).toEqual(own.own);
  await cdp.detach();
});
