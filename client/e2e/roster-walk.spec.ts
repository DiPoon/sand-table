// What the list of divisions says of one that marches, and where a double click
// finds it. On the sample map the 2nd Infantry goes from Fallowfield to Jadewater
// while the 12th Infantry goes the other way: only one of them can set out, and
// the other waits until the way is free.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { Halt } from "../src/gen/sandtable/v1/sandtable_pb";
import { advance, clickCell, join, pause, resume } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8111", viewport: { width: 1280, height: 760 } });

interface Side {
  page: Page;
  id: number;
  to: string;
}

const row = ({ page, id }: Side) => page.locator(`.roster-list li[data-division="${id}"]`);
const doing = (s: Side) => row(s).locator(".doing");
const look = ({ page, id }: Side) =>
  page.evaluate((id) => {
    const { progress, halt, path } = window.sandtable.store.division(id)!;
    return { progress, halt, way: path.length };
  }, id);

async function shot({ page }: Side, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/roster-walk-${name}.png` });
}

/** Where the middle of its counter is from the middle of the map, what is under the pointer there, and the size of the map. */
const found = ({ page, id }: Side) =>
  page.evaluate((id) => {
    const g = window.sandtable;
    const map = document.querySelector("canvas.map")!;
    const box = map.getBoundingClientRect();
    const at = g.counterOf(id);
    if (!at) return null;
    return {
      x: at.x - box.x - box.width / 2,
      y: at.y - box.y - box.height / 2,
      open: document.elementFromPoint(at.x, at.y) === map,
      hit: g.probe(at.x, at.y).hit,
    };
  }, id);

async function zoom({ page }: Side, way: 1 | -1) {
  await page.mouse.move(500, 350);
  for (let i = 0; i < 8; i++) await page.mouse.wheel(0, -1000 * way);
  await page.waitForFunction((way) => {
    const { cam, drawn } = window.sandtable;
    return cam.scale === (way > 0 ? cam.maxScale : cam.minScale) && drawn;
  }, way);
}

test("a division on the march, one whose way is blocked, and where they are found", async ({ page }) => {
  const other = await page.context().newPage();
  await join(page, "alice", "azure");
  await join(other, "bob", "crimson");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await pause(page);
  const side = async (page: Page, name: string, to: string): Promise<Side> => {
    const { id, army } = await page.evaluate((name) => window.sandtable.store.divisions.find((d) => d.name === name)!, name);
    await page.locator(`.army[data-army="${army}"]`).click();
    return { page, id, to };
  };
  const sides = [await side(page, "2nd Infantry", "p10"), await side(other, "12th Infantry", "p06")];
  const send = async (s: Side) => {
    await row(s).click();
    await clickCell(s.page, await s.page.evaluate((key) => window.sandtable.store.static!.provinces.find((p) => p.key === key)!.id, s.to), "right");
  };
  for (const s of sides) await send(s);
  await advance(page, 4);
  const [walker, waiter] = (await look(sides[0])).progress > 0 ? sides : [...sides].reverse();

  await test.step("the one that waits for its way says so, in the row and under the pointer", async () => {
    expect(await look(waiter)).toEqual({ progress: 0, halt: Halt.OPPOSED, way: 1 });
    await expect(doing(waiter)).toHaveText("길 막힘 · 직접 명령");
    await expect(doing(waiter)).toHaveAttribute("title", /길이 막힘 · 열리면 출발$/);
    await expect(doing(walker)).toHaveText("이동 중 · 직접 명령");
    await shot(waiter, "blocked");
  });

  await test.step("a double click close up finds the one on the march where its counter is", async () => {
    await advance(page); // it walks for 10 or 15 ticks, as the land is
    expect((await look(walker)).progress).toBeGreaterThan(0);
    await zoom(walker, 1);
    await row(walker).dblclick();
    await walker.page.waitForFunction(() => window.sandtable.drawn);
    const at = (await found(walker))!;
    expect(at.x).toBeCloseTo(0, 0);
    expect(at.y).toBeCloseTo(0, 0);
    expect(at).toMatchObject({ open: true, hit: { division: walker.id } });
    await shot(walker, "found");
  });

  await test.step("from far out the map comes closer, to one on the march and to one that stands", async () => {
    for (const s of [walker, waiter]) {
      await zoom(s, -1);
      const far = await s.page.evaluate(() => window.sandtable.cam.scale);
      await row(s).dblclick();
      await s.page.waitForFunction(() => window.sandtable.drawn);
      expect(await s.page.evaluate(() => window.sandtable.cam.scale)).toBeGreaterThan(far);
      const at = (await found(s))!;
      expect(Math.hypot(at.x, at.y)).toBeLessThan(1);
      expect(at).toMatchObject({ open: true, hit: { division: s.id } });
    }
  });

  await test.step("once the way is free it walks and says so, and is found while the match runs", async () => {
    await row(walker).click();
    await walker.page.keyboard.press("s");
    await zoom(waiter, 1);
    await resume(page);
    await waiter.page.waitForFunction((id) => window.sandtable.store.division(id)!.progress > 8000, waiter.id);
    await expect(doing(waiter)).toHaveText("이동 중 · 직접 명령");
    await expect(doing(waiter)).toHaveAttribute("title", "");
    await row(waiter).dblclick();
    await waiter.page.waitForFunction(() => window.sandtable.drawn);
    const at = (await found(waiter))!;
    // It walks on, 60 to 90 pixels a tick.
    expect(Math.hypot(at.x, at.y)).toBeLessThan(200);
    expect(at).toMatchObject({ open: true, hit: { division: waiter.id } });
    await pause(page);
  });
});
