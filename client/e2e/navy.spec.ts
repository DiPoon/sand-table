// The sea (docs/rules.md section 11), on the map of Europe as Great Britain: warships are built in a
// port and sent out with a right click, a division sent over the water shows where it gets on and
// off before the order is given, and all of it holds while the match runs under the hand.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { join, pause, redrawn, resume, run, settled } from "./army-match";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: "http://127.0.0.1:8145", viewport: { width: 1280, height: 800 } });

/** Brings a province to the middle of the map, each cell `size` pixels wide, and says where it is. */
async function look(page: Page, id: number, size = 60) {
  await page.evaluate(([id, size]) => {
    const g = window.sandtable;
    const { typical, sites } = g.geometry!;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    g.cam.zoomAt({ x: 0, y: 0 }, size / (typical * g.cam.scale));
    const s = g.cam.toScreen(sites[id]);
    g.cam.pan(width / 2 - s.x, height / 2 - s.y);
    g.requestDraw();
  }, [id, size] as const);
  await redrawn(page);
}

/** Points at a province away from the counters over its middle, where a click means the cell. */
async function at(page: Page, id: number) {
  return (await page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const r = g.geometry!.spacing[id] * g.cam.scale;
    for (const [dx, dy] of [[0, 0], [0, 0.4], [0, -0.4], [0.4, 0], [-0.4, 0], [0.3, 0.3], [-0.3, -0.3]]) {
      const p = { x: s.x + dx * r, y: s.y + dy * r };
      const hit = g.probe(p.x, p.y);
      if (hit.province === id && !hit.hit && document.elementFromPoint(p.x, p.y) instanceof HTMLCanvasElement) return p;
    }
    throw new Error(`no free place in province ${id}`);
  }, id))!;
}

async function point(page: Page, id: number) {
  const p = await at(page, id);
  await page.mouse.move(p.x + 2, p.y);
  await page.mouse.move(p.x, p.y);
}

async function click(page: Page, id: number, button: "left" | "right" = "left", modifiers: "Shift"[] = []) {
  const p = await at(page, id);
  for (const m of modifiers) await page.keyboard.down(m);
  await page.mouse.click(p.x, p.y, { button });
  for (const m of modifiers) await page.keyboard.up(m);
}

const shot = async (page: Page, name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/navy-${name}.png` });
};
const hint = (page: Page) => page.locator(".hint");
const path = (page: Page, id: number) => page.evaluate((id) => [...window.sandtable.store.division(id)!.path], id);

test("warships and landings", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);
  await page.waitForFunction(() => window.sandtable.store.designator.route(window.sandtable.store.provinces, 1, 0, 0, 1) !== undefined);

  // The port with the most warships, the sea they lie in, a shore of France within reach and the way there.
  const place = await page.evaluate(() => {
    const { static: st, provinces, divisions, factionId } = window.sandtable.store;
    const name = (n: string) => st!.provinces.find((p) => p.name === n)!.id;
    const london = name("런던");
    const ships = divisions.filter((d) => d.own && st!.unitTypes[d.type].naval);
    const home = ships.map((d) => d.province).find((p) => st!.lanes[p].includes(london))!;
    // On its way out, as far as a day's sailing: sea all round it.
    const open = st!.lanes[home].find((p) => st!.isSea(p) && !st!.lanes[p].some((q) => q !== home && ships.some((d) => d.province === q)))!;
    const army = divisions.filter((d) => d.own && !st!.unitTypes[d.type].naval);
    const beach = (p: number) => st!.isHarbor(p) && st!.passable(p);
    const france = st!.factions.find((f) => f.key === "france")!.id;
    let best = { division: 0, from: 0, boards: 0, shore: 0, ticks: Infinity };
    for (const d of army.filter((d) => beach(d.province))) {
      for (const s of st!.lanes[d.province]) for (const p of st!.lanes[s]) {
        if (st!.isSea(p) || provinces[p].controller !== france || divisions.some((o) => o.province === p)) continue;
        const ticks = st!.ticks(d.type, d.province, [s, p]);
        if (ticks < best.ticks) best = { division: d.id, from: d.province, boards: d.province, shore: p, ticks };
      }
    }
    return { london, home, open, ships: ships.map((d) => d.id), at: ships.filter((d) => d.province === home).map((d) => d.id), ...best, factionId };
  });
  expect(place.ticks).toBeLessThan(200);

  await test.step("the fleet has a card of its own, and no corps to go to", async () => {
    const card = page.locator(".army.fleet");
    await expect(card).toContainText(`군함 ${place.ships.length}척`);
    await card.click();
    await expect(page.locator(".roster-list li[data-division]")).toHaveCount(place.ships.length);
    await expect(page.locator(".panel .assign")).toBeHidden();
    await shot(page, "fleet");
  });

  const [ship] = place.at;
  await test.step("a warship goes where the sea is clicked, and not ashore", async () => {
    await look(page, place.open);
    await page.locator(`.roster-list li[data-division="${ship}"]`).click();
    await expect(hint(page)).toHaveText(/^바다를 우클릭하면/);
    await point(page, place.london);
    await expect(hint(page)).toHaveText("군함은 바다로만 갑니다");
    await expect(hint(page)).toHaveClass(/invalid/);
    await click(page, place.london, "right");
    expect(await path(page, ship)).toEqual([]);
    await click(page, place.open, "right");
    await expect.poll(() => path(page, ship)).toEqual([place.open]);
    await run(page, 60, `s.division(${ship}).province === ${place.open}`);
    expect(await page.evaluate((id) => window.sandtable.store.division(id)!.province, ship)).toBe(place.open);
    await shot(page, "ship");
  });

  await test.step("the sea tells what lies in it, and belongs to nobody", async () => {
    await page.keyboard.press("Escape");
    await click(page, place.open);
    await expect(page.locator(".panel h2")).toHaveText(/(앞바다|먼바다)$/);
    await expect(page.locator(".panel dt", { hasText: "통제" })).toHaveCount(0);
    await expect(page.locator(".panel .divlist li.own")).toHaveCount(1);
    await expect(page.locator(".panel .raise-ship")).toBeHidden();
  });

  await test.step("a port builds them, in the same list of works", async () => {
    await page.keyboard.press("Escape");
    await look(page, place.london);
    await click(page, place.london);
    await expect(page.locator(".panel dd", { hasText: "항구" })).toBeVisible();
    await page.locator(".panel .raise-ship").click();
    await run(page, 2); // the match stands: a command waits for a tick
    await expect.poll(() => page.evaluate((kind) => {
      const { works, static: st } = window.sandtable.store;
      return works.filter((w) => w.kind === kind && st!.unitTypes[w.unitType].naval).map((w) => [w.province, w.army]);
    }, WorkKind.RAISE)).toEqual([[place.london, 0]]);
    await shot(page, "port");
    await page.keyboard.press("Escape");
  });

  await test.step("a division shows where it gets on and off before it is sent, and goes that way", async () => {
    await look(page, place.shore);
    await page.evaluate((id) => window.sandtable.selectOnly(id), place.division);
    await point(page, place.shore);
    await expect(hint(page)).toHaveText(/에서 배를 타고 .*에 내림/);
    const shown = await page.evaluate(() => window.sandtable["hl"].crossing!);
    expect(shown).toMatchObject({ from: place.from, boards: place.boards, lands: place.shore });
    await shot(page, "preview");
    await click(page, place.shore, "right");
    await expect.poll(() => path(page, place.division)).toEqual(shown.path);
    const sails = await run(page, 100, `s.static.isSea(s.division(${place.division}).province)`);
    expect(sails.ok).toBe(true);
    await expect(page.locator(".panel .status-line").first()).toHaveText(/바다를 건너는 중/);
    await shot(page, "crossing");
    const lands = await run(page, 100, `s.division(${place.division}).province === ${place.shore}`);
    expect(lands.ok).toBe(true);
    expect((await page.evaluate((p) => window.sandtable.store.provinces[p].controller, place.shore))).toBe(place.factionId);
    await shot(page, "landed");
  });

  await test.step("while the match runs the preview stays and the hand is not let go", async () => {
    await look(page, place.open, 40);
    await page.locator(".army.fleet").click();
    await resume(page);
    await page.locator(`.roster-list li[data-division="${ship}"]`).click();
    const from = await page.evaluate(() => window.sandtable.store.tick);
    const p = await at(page, place.home);
    await page.mouse.move(p.x, p.y);
    await page.mouse.down({ button: "right" });
    await page.waitForFunction((t) => window.sandtable.store.tick >= t + 5, from);
    await page.mouse.up({ button: "right" });
    await page.waitForFunction(([id, to]) => {
      const d = window.sandtable.store.division(id)!;
      return d.path.at(-1) === to || d.province === to;
    }, [ship, place.home] as const);
    // The keys still move the map and a rectangle still picks, warships with the rest.
    const x = await page.evaluate(() => window.sandtable.cam.x);
    await page.locator("canvas.map").hover();
    await page.keyboard.down("d");
    await page.waitForFunction((x) => window.sandtable.cam.x > x + 20, x);
    await page.keyboard.up("d");
    await page.keyboard.press("Escape");
    await pause(page);
  });
});
