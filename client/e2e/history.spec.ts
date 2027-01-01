// The record of the real campaign of 1941 (issue #206): it opens from the first screen and by its address,
// goes from day to day, and tells of each day where it is from and how far it can be trusted. It takes no part
// in the match of the server that serves it.

import { expect, type Page, test } from "@playwright/test";
import { GREAT } from "../src/history";
import type { HistoryScreen } from "../src/ui/history";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs the client that is built here");
test.use({ baseURL: url(8091), viewport: { width: 1440, height: 900 } });

type Shown = Window & { sandtableHistory: HistoryScreen };
const day = (page: Page, name: string) => page.getByRole("button", { name, exact: false });
const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/history-${name}.png` });

async function open(page: Page) {
  await page.goto("/?history=1941-east");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1941년 6월 21일");
}

/**
 * Gives every letter a width of its own, about that of a Korean font. Where names go is told by how wide they are,
 * and a machine without a Korean font has them a quarter to two fifths narrower: what is measured here must not hang on that.
 */
const fixedWidths = (page: Page) =>
  page.addInitScript(() => {
    CanvasRenderingContext2D.prototype.measureText = function (text: string) {
      const size = Number(/([\d.]+)px/.exec(this.font)![1]);
      const em = [...text].reduce((sum, c) => sum + (/[가-힣]/.test(c) ? 0.92 : c === " " ? 0.3 : 0.62), 0);
      return { width: em * size } as TextMetrics;
    };
  });

/** The middle of the map at a place of the record, so many pixels to a km. */
const look = (page: Page, i: number, scale: number, name: string) =>
  page.evaluate(([i, scale, name]) => {
    const h = (window as unknown as Shown).sandtableHistory;
    const { at } = h.record!.days[i].formations.find((f) => f.name === name)!;
    Object.assign(h.cam, { scale, x: at.x - h.map!.width / 2 / scale, y: at.y - h.map!.height / 2 / scale });
    h.show(i);
  }, [i, scale, name] as const);

test("it opens from the first screen, and leads back there", async ({ page }) => {
  await page.goto("/?match=default");
  await page.getByRole("link", { name: "1941년 독소전의 기록" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1941년 6월 21일");
  await expect(page.getByText("실제 역사의 기록입니다.")).toBeVisible();
  await page.getByRole("link", { name: "첫 화면으로" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("sandtable");
  expect(new URL(page.url()).search).toBe("?match=default");
});

test("an unknown name is the first screen", async ({ page }) => {
  await page.goto("/?history=1812");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("sandtable");
});

test("nothing is asked of a match while it is open", async ({ page }) => {
  const asked: string[] = [];
  page.on("request", (r) => asked.push(new URL(r.url()).pathname));
  page.on("websocket", (w) => asked.push(new URL(w.url()).pathname));
  await open(page);
  await page.keyboard.press(".");
  await day(page, "10월 6일").click();
  await page.waitForTimeout(2500); // longer than the first screen waits before it asks again
  expect(asked.some((p) => p.endsWith(".json"))).toBe(true);
  expect(asked.filter((p) => p.startsWith("/api") || p.startsWith("/ws"))).toEqual([]);
});

test("the days go by: land, units, the front before and what is said of the day", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await open(page);
  await expect(page.getByRole("button", { name: "이전" })).toBeDisabled();
  await shot(page, "1-first");
  await page.getByRole("button", { name: "다음" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1941년 6월 22일");
  await day(page, "7월 27일").click();
  await expect(page.getByText(/^7\/19 뒤로 추축 쪽으로 \d+칸/)).toBeVisible();
  await expect(page.getByText("큰 그림으로 읽은 날입니다.")).toBeVisible();
  await shot(page, "2-july");
  await page.keyboard.press(".");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1941년 7월 30일");
  await expect(page.getByText(/작은 그림\(4분의 1 크기\)/)).toBeVisible();
  await expect(page.getByText(/번호를 읽지 못한 부대 \d+개/)).toBeVisible();
  await page.keyboard.press(",");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1941년 7월 27일");
  await day(page, "10월 6일").click();
  await expect(page.getByRole("button", { name: "다음" })).toBeDisabled();
  await expect(page.getByText(/^한코, 사레마, 히우마:/)).toBeVisible();
  await expect(page.getByText("소련 부대는 독일이 그날 본 것입니다.")).toBeVisible();
  await expect(page.getByText("Library of Congress, Geography and Map Division")).toBeAttached();
  await expect(page.getByText(/Pamphlet No\. 20-261a/)).toBeAttached();
  await shot(page, "3-october");
  expect(errors).toEqual([]);
});

test("the map is not the same picture on two days", async ({ page }) => {
  await open(page);
  const pixels = () => page.evaluate(() => (document.querySelector(".history canvas") as HTMLCanvasElement).toDataURL().length);
  await page.waitForTimeout(300);
  const first = await pixels();
  await day(page, "9월 16일").click();
  await expect.poll(pixels).not.toBe(first);
});

test("from far the armies have names and the divisions none, and closer they get their numbers", async ({ page }) => {
  await open(page);
  const shown = () => page.evaluate(() => (window as unknown as Shown).sandtableHistory.map!.shown);
  await day(page, "7월 27일").click();
  await expect.poll(async () => (await shown()).formations.length).toBeGreaterThan(30);
  expect((await shown()).numbers).toEqual([]);
  const canvas = (await page.locator(".history canvas").boundingBox())!;
  await page.mouse.move(canvas.x + 640, canvas.y + 300);
  for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -240);
  await expect.poll(async () => (await shown()).numbers.length).toBeGreaterThan(20);
  await page.waitForTimeout(400);
  await shot(page, "4-close");
});

for (const [width, height] of [[1920, 1080], [1440, 900], [1280, 720]]) {
  test(`the great cities have their names on every day at first sight, at ${width} by ${height}`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await open(page);
    for (let i = 0; i < 11; i++) {
      await page.evaluate((i) => (window as unknown as Shown).sandtableHistory.show(i), i);
      await page.waitForTimeout(100);
      const { towns } = await page.evaluate(() => (window as unknown as Shown).sandtableHistory.map!.shown);
      expect(towns, `day ${i}`).toEqual(expect.arrayContaining(GREAT));
    }
  });
}

test("names leave the front and the edge of what is surrounded to be seen", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await fixedWidths(page);
  await open(page);
  for (let i = 0; i < 11; i++) {
    await page.evaluate((i) => (window as unknown as Shown).sandtableHistory.show(i), i);
    await page.waitForTimeout(100);
    /** How much of these lines, in pixels, lies under the names of armies and towns, and how long they are. */
    const { front, rings, smolensk } = await page.evaluate(() => {
      const h = (window as unknown as Shown).sandtableHistory;
      const { scale, formations, towns } = h.map!["layout"]!;
      const day = h.record!.days[h.at];
      const under = (lines: { x: number; y: number }[][], boxes: { x: number; y: number; w: number; h: number }[]) => {
        let [hidden, all] = [0, 0];
        for (const points of lines) {
          for (let k = 0; k + 1 < points.length; k++) {
            const [a, b] = [points[k], points[k + 1]];
            const n = Math.ceil(Math.hypot(b.x - a.x, b.y - a.y) * scale);
            for (let j = 0; j < n; j++) {
              const [x, y] = [(a.x + ((b.x - a.x) * j) / n) * scale, (a.y + ((b.y - a.y) * j) / n) * scale];
              all++;
              if (boxes.some((o) => Math.abs(o.x - x) < o.w / 2 && Math.abs(o.y - y) < o.h / 2)) hidden++;
            }
          }
        }
        return { hidden, share: hidden / Math.max(1, all) };
      };
      const boxes = [...formations, ...towns].map((l) => l.box);
      const front = day.front.map((s) => s.points);
      return {
        front: under(front, boxes),
        rings: under(day.rings.map((r) => [...r.points, r.points[0]]), boxes),
        smolensk: under(front, towns.filter((t) => t.name === "스몰렌스크").map((t) => t.box)),
      };
    });
    expect(front.share, `front of day ${i}`).toBeLessThan(0.05);
    expect(rings.share, `rings of day ${i}`).toBeLessThan(0.1);
    // On 19 July the front turns around the town on three sides.
    if (i !== 5) expect(smolensk.hidden, `Smolensk on day ${i}`).toBeLessThan(10);
  }
});

test("armies are named near where they stand, and not on the land of the other side", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await fixedWidths(page);
  await open(page);
  const names = async (i: number) => {
    await page.evaluate((i) => (window as unknown as Shown).sandtableHistory.show(i), i);
    await page.waitForTimeout(100);
    return page.evaluate(() => {
      const h = (window as unknown as Shown).sandtableHistory;
      const { scale, formations } = h.map!["layout"]!;
      const { geo, days } = h.record!;
      return formations.map(({ what, box, at }) => {
        let [least, on] = [Infinity, -1];
        geo.sites.forEach((s, k) => {
          const far = Math.hypot(s.x * scale - box.x, s.y * scale - box.y);
          if (far < least) [least, on] = [far, k];
        });
        const held = days[h.at].held[on];
        const [dx, dy] = [Math.abs(box.x - at.x) - box.w / 2, Math.abs(box.y - at.y) - box.h / 2];
        return { name: what.name, group: what.group, away: Math.hypot(Math.max(0, dx), Math.max(0, dy)), foreign: !!held && held !== what.side };
      });
    });
  };
  // On 28 June the armored groups are far ahead, and are not named behind the armies that follow them.
  const armored = (await names(2)).filter((f) => /^제[23]기갑집단/.test(f.name));
  expect(armored.length).toBe(2);
  for (const f of armored) expect(f.away, f.name).toBeLessThan(90);
  for (const i of [9, 10]) expect((await names(i)).filter((f) => f.foreign && !f.group).map((f) => f.name), `day ${i}`).toEqual([]);
});

test("no line from a name to its unit runs over a name, of a town as of an army", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await open(page);
  for (const zoom of [1, 2.4]) {
    // What is drawn in one frame of 16 September, in its order.
    const drawn = await page.evaluate(async (zoom) => {
      const h = (window as unknown as Shown).sandtableHistory;
      h.show(9);
      const map = h.map as unknown as Record<"leader" | "text", (...args: unknown[]) => void>;
      const calls: string[] = [];
      for (const what of ["leader", "text"] as const) {
        const was = map[what];
        map[what] = function (...args) {
          calls.push(what === "text" ? String(args[0]) : "line");
          was.apply(this, args);
        };
      }
      const { x, y, scale } = h.cam;
      h.map!.draw(Object.assign(Object.create(Object.getPrototypeOf(h.cam)), h.cam, { x, y, scale: scale * zoom }), [], false);
      for (const what of ["leader", "text"] as const) delete (map as Partial<typeof map>)[what];
      return calls;
    }, zoom);
    expect(drawn).toEqual(expect.arrayContaining(["line", "키이우", "제2기갑집단"]));
    expect(drawn.slice(drawn.findIndex((d) => d !== "line")), `zoom ${zoom}`).not.toContain("line");
  }
});

test("the button of the day can be read while the pointer is on it", async ({ page }) => {
  await open(page);
  const button = day(page, "7월 27일");
  await button.click();
  await button.hover();
  await expect(button).toHaveCSS("background-color", "rgb(232, 193, 74)");
  await expect(button).toHaveCSS("color", "rgb(21, 25, 30)");
});

test("the pointer tells of a unit, and of the land where there is none", async ({ page }) => {
  await open(page);
  await look(page, 10, 3, "제2기갑집단");
  const tip = page.locator(".history-tip");
  const canvas = (await page.locator(".history canvas").boundingBox())!;
  /** Where the first division like this is, away from what lies over the map. */
  const place = (state: string) =>
    page.evaluate((state) => {
      const h = (window as unknown as Shown).sandtableHistory;
      const d = h.record!.days[10].divisions.find((d) => d.side === "soviet" && (state ? d.states.includes(state as never) : !d.states.length && d.number))!;
      Object.assign(h.cam, { x: d.at.x - h.map!.width / 2 / h.cam.scale, y: d.at.y - h.map!.height / 2 / h.cam.scale });
      h.show(10);
      return [h.map!.width / 2, h.map!.height / 2];
    }, state);
  const over = async (state: string) => {
    const [x, y] = await place(state);
    await page.mouse.move(canvas.x + x + 40, canvas.y + y + 40);
    await page.mouse.move(canvas.x + x, canvas.y + y);
  };
  await over("");
  await expect(tip).toContainText(/소련 제\d+/);
  await expect(tip).toContainText("독일이 그날 본 것");
  await over("unread");
  await expect(tip).toContainText("번호 읽지 못함");
  await shot(page, "5-tip");
  await over("listed");
  await expect(tip).toContainText("자리는 어림");
  // Somewhere behind the front, where nobody stands.
  await page.evaluate(() => {
    const h = (window as unknown as Shown).sandtableHistory;
    const { at } = h.record!.towns.find((t) => t.name === "민스크")!;
    Object.assign(h.cam, { x: at.x - h.map!.width / 2 / h.cam.scale, y: at.y - h.map!.height / 2 / h.cam.scale });
    h.show(10);
  });
  await page.mouse.move(canvas.x + canvas.width / 2 + 6, canvas.y + canvas.height / 2 + 6);
  await expect(tip).toContainText("추축 쪽이 쥠");
});

test("a tap tells of a unit as the pointer does", async ({ browser }) => {
  const context = await browser.newContext({ baseURL: url(8091), viewport: { width: 1000, height: 800 }, hasTouch: true });
  const page = await context.newPage();
  await open(page);
  await look(page, 6, 3, "제2기갑집단");
  await page.waitForTimeout(200);
  const canvas = (await page.locator(".history canvas").boundingBox())!;
  await page.touchscreen.tap(canvas.x + canvas.width / 2, canvas.y + canvas.height / 2);
  await page.waitForTimeout(400);
  await expect(page.locator(".history-tip")).not.toBeEmpty();
  await expect(page.locator(".history-tip")).toBeVisible();
  await context.close();
});

test("in a narrow window the panel is out of the way until it is opened", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 800 });
  await open(page);
  const panel = page.getByRole("complementary", { name: "설명" });
  await expect(panel).toBeHidden();
  await shot(page, "6-narrow");
  await page.getByRole("button", { name: "설명" }).click();
  await expect(panel).toBeVisible();
  await page.getByRole("button", { name: "설명" }).click();
  await expect(panel).toBeHidden();
  await day(page, "10월 6일").click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("1941년 10월 6일");
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(420);
});
