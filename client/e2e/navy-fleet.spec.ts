// Fleets (docs/operations.md section 5.8), on the map of Europe as Great Britain: warships that lie together begin in one,
// a card, a key and a right click order it as a whole, warships change fleets by key, list and hand, and all of it is there
// again after a reload.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, redrawn, run, settled } from "./army-match";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: "http://127.0.0.1:8154", viewport: { width: 1280, height: 800 } });

/** Brings a province to the middle of the map, and says where it is free of counters. */
async function look(page: Page, id: number) {
  await page.evaluate((id) => {
    const g = window.sandtable;
    const { typical, sites } = g.geometry!;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    g.cam.zoomAt({ x: 0, y: 0 }, 60 / (typical * g.cam.scale));
    const s = g.cam.toScreen(sites[id]);
    g.cam.pan(width / 2 - s.x, height / 2 - s.y);
    g.requestDraw();
  }, id);
  await redrawn(page);
  return page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const r = g.geometry!.spacing[id] * g.cam.scale;
    for (const [dx, dy] of [[0, 0], [0, 0.4], [0, -0.4], [0.4, 0], [-0.4, 0], [0.3, 0.3], [-0.3, -0.3]]) {
      const p = { x: s.x + dx * r, y: s.y + dy * r };
      const hit = g.probe(p.x, p.y);
      if (hit.province === id && !hit.hit && document.elementFromPoint(p.x, p.y) instanceof HTMLCanvasElement) return p;
    }
    throw new Error(`no free place in province ${id}`);
  }, id);
}

const shot = async (page: Page, name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/fleet-${name}.png` });
};
const fleets = (page: Page) => page.evaluate(() => window.sandtable.store.fleets.map((f) => [f.number, ...f.ships]));
const selected = (page: Page) => page.evaluate(() => [...window.sandtable.selected].sort((a, b) => a - b));
const ends = (page: Page, ids: number[]) => page.evaluate((ids) => {
  const { store } = window.sandtable;
  return ids.map((id) => store.division(id)!.path.at(-1) ?? store.division(id)!.province);
}, ids);
const card = (page: Page, name: string) => page.locator(".army.fleet", { hasText: name });

test("warships go in fleets", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);

  // The fleet with the most warships, and a sea next to it.
  const { number, ships, sea, beyond, all } = await page.evaluate(() => {
    const { store } = window.sandtable;
    const st = store.static!;
    const fleet = [...store.fleets].sort((a, b) => b.ships.length - a.ships.length)[0];
    const at = store.division(fleet.ships[0])!.province;
    const seas = (from: number) => st.lanes[from].filter((p) => st.isSea(p) && !store.divisionsIn(p).length);
    const sea = seas(at)[0];
    return { ...fleet, sea, beyond: seas(sea).find((p) => p !== at)!, all: store.divisions.filter((d) => d.own && store.isShip(d)).length };
  });
  expect(ships.length).toBeGreaterThan(2);

  await test.step("a match begins with those that lie together in one, and each has a card", async () => {
    const own = await fleets(page);
    expect(own.reduce((n, [, ...ids]) => n + ids.length, 0)).toBe(all);
    await expect(page.locator(".army.fleet:visible")).toHaveCount(own.length);
    await expect(card(page, `${number}함대`)).toContainText(`군함 ${ships.length}척`);
    await expect(card(page, "함대 없는 군함")).toBeHidden();
    await shot(page, "cards");
  });

  await test.step("Shift and its number picks all of it, and a right click sends all of it", async () => {
    await page.keyboard.press(`Shift+Digit${number}`);
    expect(await selected(page)).toEqual(ships);
    await expect(page.locator(".roster-head")).toContainText(`${number}함대`);
    const p = await look(page, sea);
    await page.mouse.click(p.x, p.y, { button: "right" });
    await expect.poll(() => ends(page, ships)).toEqual(ships.map(() => sea));
    const q = await look(page, beyond);
    await page.keyboard.down("Shift");
    await page.mouse.click(q.x, q.y, { button: "right" });
    await page.keyboard.up("Shift");
    await expect.poll(() => page.evaluate((id) => [...window.sandtable.store.division(id)!.waypoints], ships[0])).toEqual([beyond]);
    await expect(card(page, `${number}함대`)).toContainText("이동 중");
    await shot(page, "sent");
    await page.keyboard.press("x");
    await expect.poll(() => page.evaluate((ids) => ids.every((id) => !window.sandtable.store.division(id)!.path.length), ships)).toBe(true);
    await page.keyboard.press("Shift+Digit9");
    await expect(page.locator(".toast", { hasText: "9함대가 없습니다" })).toBeVisible();
  });

  const [first, second, third] = ships;
  await test.step("warships change fleets by key, from the list and by hand", async () => {
    const row = (id: number) => page.locator(`.roster-list li[data-division="${id}"]`);
    await card(page, `${number}함대`).click();
    await row(first).click();
    await page.keyboard.press("Control+8");
    await expect(card(page, "8함대")).toContainText("군함 1척");
    await row(second).click();
    const choice = page.locator(".panel .assign:visible select");
    await expect(choice.locator("option:checked")).toHaveText(`${number}함대`);
    await choice.selectOption({ label: "함대 없음" });
    await expect(card(page, "함대 없는 군함")).toContainText("군함 1척");
    const from = (await row(third).boundingBox())!;
    const to = (await card(page, "8함대").boundingBox())!;
    await page.mouse.move(from.x + 40, from.y + 8);
    await page.mouse.down();
    await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 5 });
    await expect(card(page, "8함대")).toHaveClass(/drop/);
    await page.mouse.up();
    await expect(card(page, "8함대")).toContainText("군함 2척");
    expect((await fleets(page)).find(([n]) => n === 8)).toEqual([8, first, third]);
    await card(page, "8함대").click();
    await card(page, "함대 없는 군함").click({ modifiers: ["Control"] });
    expect(await selected(page)).toEqual([first, second, third].sort((a, b) => a - b));
    await shot(page, "several");
  });

  await test.step("while the match runs a new warship joins the fleet that lies there, and what is picked", async () => {
    // One is built in the port of the fleet that has not moved.
    const at = await page.evaluate((id) => {
      const { store } = window.sandtable;
      const lies = store.division(id)!.province;
      return { lies, port: store.static!.lanes[lies].find((p) => store.isPort(p) && store.provinces[p].own)! };
    }, first);
    await page.keyboard.press("Escape");
    const p = await look(page, at.port);
    await page.mouse.click(p.x, p.y);
    await page.locator(".panel .raise-ship").click();
    await page.keyboard.press("Shift+Digit8");
    const ready = await run(page, 600, `s.divisions.filter((d) => d.own && s.isShip(d)).length > ${all}`);
    expect(ready.ok).toBe(true);
    const now = await fleets(page);
    const born = await page.evaluate(() => Math.max(...window.sandtable.store.divisions.filter((d) => d.own && window.sandtable.store.isShip(d)).map((d) => d.id)));
    const [home] = now.find((f) => f.slice(1).includes(born)) ?? [0];
    const lies = await page.evaluate((id) => window.sandtable.store.division(id)!.province, born);
    const there = await page.evaluate((p) => window.sandtable.store.fleets.filter((f) => f.ships.some((id) => window.sandtable.store.division(id)!.province === p)).map((f) => f.number), lies);
    expect(home).toBe(there[0]);
    expect(home).toBe(8);
    expect(await selected(page)).toContain(born);
  });

  await test.step("a list of fleets that is open and a warship in hand outlast the ticks", async () => {
    await page.locator(".pause").click();
    const choice = page.locator(".panel .assign:visible select");
    await choice.evaluate((e) => { (window as unknown as { kept: Element }).kept = e; });
    const row = page.locator(".roster-list li[data-division]").first();
    const id = Number(await row.getAttribute("data-division"));
    await row.click(); // of several that are picked all go
    const from = (await row.boundingBox())!;
    const tick = () => page.evaluate(() => Number(window.sandtable.store.tick));
    const before = await tick();
    await page.mouse.move(from.x + 40, from.y + 8);
    await page.mouse.down();
    await page.mouse.move(from.x - 60, from.y + 60, { steps: 5 });
    await expect.poll(tick).toBeGreaterThan(before + 3);
    expect(await choice.evaluate((e) => (window as unknown as { kept: Element }).kept === e)).toBe(true);
    const loose = (await card(page, "함대 없는 군함").boundingBox())!;
    await page.mouse.move(loose.x + loose.width / 2, loose.y + loose.height / 2, { steps: 5 });
    await page.mouse.up();
    await expect.poll(async () => (await fleets(page)).some((f) => f.slice(1).includes(id))).toBe(false);
    await pause(page);
  });

  await test.step("with a division among the warships the keys are those of the corps", async () => {
    await page.keyboard.press("Escape");
    const troop = await page.evaluate(() => {
      const { store } = window.sandtable;
      return store.divisions.find((d) => d.own && !store.isShip(d) && store.static!.passable(d.province))!.id;
    });
    const before = await fleets(page);
    await page.evaluate((ids) => { for (const id of ids) window.sandtable.selected.add(id); }, [troop, first]);
    await page.keyboard.press("Control+9");
    await expect.poll(() => page.evaluate((id) => window.sandtable.store.plans.corpsOf(window.sandtable.store.division(id)!), troop)).not.toBe(1);
    expect(await fleets(page)).toEqual(before);
  });

  const watch = () => page.evaluate(() => window.sandtable.store.fleets.find((f) => f.number === 8)?.watch);
  const lit = () => page.evaluate(() => (window.sandtable as unknown as { hl: { watched: number[] } }).hl.watched.length);

  await test.step("a fleet keeps the sea lanes from where it lies, and from where it is sent", async () => {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Shift+Digit8");
    const button = page.locator(".panel .watch-lanes");
    await expect(button).toContainText("바닷길 지키기");
    expect(await lit()).toBe(0);
    await page.keyboard.press("v");
    await expect(card(page, "8함대")).toContainText("지키는 중");
    await expect(button).toContainText("지키기 그만");
    expect(await lit()).toBeGreaterThan(20);
    await look(page, (await watch())!.home);
    await shot(page, "watch");
    const p = await look(page, beyond);
    await page.mouse.click(p.x, p.y, { button: "right" });
    await expect.poll(async () => (await watch())?.home).toBe(beyond);
    await button.click();
    await expect.poll(watch).toBeUndefined();
    await expect(card(page, "8함대")).not.toContainText("지키는 중");
    expect(await lit()).toBe(0);
    await button.click();
    await expect.poll(async () => (await watch())?.home).toBe(beyond);
    // What keeps it from its watch comes with a tick, not with an answer to the player. The next one says so here.
    await page.evaluate((sea) => {
      const { store } = window.sandtable;
      const delta = store.delta.bind(store);
      store.delta = (d, plan) => {
        plan?.fleets.find((f) => f.number === 8)?.watch?.outmatched.push(sea);
        store.delta = delta;
        return delta(d, plan);
      };
    }, sea);
    await run(page, 1);
    await expect(page.locator(".toast", { hasText: "더 세서 8함대가 나서지 않습니다" })).toBeVisible();
    // Of one of its warships alone there is nothing to ask.
    await page.locator(".roster-list li[data-division]").first().click();
    await expect(button).toBeHidden();
  });

  await test.step("all of it is there after a reload", async () => {
    const before = await fleets(page);
    await run(page, 2);
    await page.reload();
    await settled(page);
    expect(await fleets(page)).toEqual(before);
    await expect(card(page, "8함대")).toContainText("지키는 중");
    expect((await watch())?.home).toBe(beyond);
  });
});
