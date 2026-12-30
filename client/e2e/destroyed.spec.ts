// Enemy divisions that are destroyed (issue #291), on the map of one theater. France shuts one of them in and attacks it
// from all sides. Another browser plays Italy: what happens is not left to chance. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { clickCell, fitted, focus, join, pause, redrawn, run } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of North Africa on its own server");
test.use({ baseURL: url(8183), viewport: { width: 1440, height: 900 } });

const shot = async (page: Page, name: string) => {
  await page.screenshot({ path: `test-results/screens/destroyed-${name}.png` });
};

test("who is surrounded and destroyed is told in one notice, and who only goes out of sight is not", async ({ page, context }) => {
  const other = await context.newPage();
  await join(page, "alice", "france");
  await join(other, "bob", "italy");
  await page.bringToFront();
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await page.locator(".speed", { hasText: "5" }).click();
  await fitted(page);

  // Italy walks one division over a border that France has left open, into a cell with only French land around it.
  const { gap, trap, aside, intruder, runaway, away, guards, hunters } = await page.evaluate(() => {
    const { store } = window.sandtable;
    const st = store.static!;
    const { neighbours } = st;
    const france = store.factionId;
    const at = (p: number) => store.provinces[p].controller;
    const land = (p: number) => st.passable(p);
    const inland = (p: number) => st.lanes[p].length === 0;
    const units = (p: number) => store.divisionsIn(p).filter((d) => !store.isShip(d));
    const cells = store.provinces.map((_, p) => p).filter((p) => land(p));
    for (const from of cells.filter((p) => at(p) !== france && at(p) > 0 && units(p).length >= 2)) {
      for (const gap of neighbours[from].filter((p) => land(p) && at(p) === france && inland(p))) {
        for (const trap of neighbours[gap].filter((p) => land(p) && inland(p) && neighbours[p].every((q) => at(q) === france))) {
          const aside = neighbours[trap].find((p) => p !== gap && land(p) && neighbours[p].every((q) => at(q) === france));
          if (aside === undefined) continue;
          const guards = [...units(gap), ...units(trap)].map((d) => d.id);
          const { x, y } = st.provinces[trap];
          const near = store.divisions.filter((d) => d.own && !store.isShip(d))
            .sort((a, b) => Math.hypot(st.provinces[a.province].x - x, st.provinces[a.province].y - y) - Math.hypot(st.provinces[b.province].x - x, st.provinces[b.province].y - y) || a.id - b.id)
            .map((d) => d.id);
          const [intruder, runaway] = units(from).map((d) => d.id);
          const away = st.provinces.find((p) => p.name === "트리폴리")!.id;
          return { gap, trap, aside, intruder, runaway, away, guards, hunters: near.slice(0, 8) };
        }
      }
    }
    throw new Error("no such place on the border");
  });
  /** By the hand of the player: these divisions in hand, and a right click. */
  const send = async (on: Page, ids: number[], to: number) => {
    await on.bringToFront();
    await on.evaluate((ids) => window.sandtable["pick"](ids), ids);
    await fitted(on);
    await focus(on, to, false);
    await redrawn(on);
    await clickCell(on, to, "right");
  };
  const until = async (what: string, condition: string, ticks = 200) => {
    await page.bringToFront();
    expect((await run(page, ticks, condition)).ok, what).toBe(true);
  };
  if (guards.length) {
    await send(page, guards, aside);
    await until("the border is not open", `!s.divisionsIn(${gap}).length && !s.divisionsIn(${trap}).length`);
  }
  await send(other, [intruder], gap);
  await until("nobody came over the border", `s.division(${intruder})?.province === ${gap} && s.provinces[${gap}].controller !== s.factionId`);
  await send(other, [intruder], trap);
  await until("nobody went into the trap", `s.division(${intruder})?.province === ${trap} && s.provinces[${trap}].controller !== s.factionId`);
  const [closer, ...others] = hunters;
  await send(page, [closer], gap);
  await until("the trap is not shut", `s.provinces[${gap}].controller === s.factionId`);

  // What each view takes away is written down apart from the notices.
  await page.evaluate(() => {
    const { store } = window.sandtable;
    const gone = { fell: [] as number[], hidden: 0 };
    let before = new Map<number, number>();
    const look = () => { before = new Map(store.divisions.filter((d) => !d.own && !store.isShip(d)).map((d) => [d.id, d.province])); };
    look();
    store.subscribe((change) => {
      if (change !== "delta") return;
      for (const { id, destroyed } of store.lastRemoved) {
        const at = before.get(id);
        if (at !== undefined && destroyed) gone.fell.push(at);
        else if (at !== undefined) gone.hidden++;
      }
      look();
    });
    Object.assign(window, { gone });
  });
  const lines = page.locator(".notice-log li", { hasText: "섬멸 · " });
  // One that walks away, out of sight, is not told of.
  await send(other, [runaway], away);
  await until("nobody went out of sight", "window.gone.hidden > 0");
  await expect(lines).toHaveCount(0);

  await send(page, others, trap);
  await until("nobody was surrounded and destroyed", "window.gone.fell.length > 0", 600);
  const gone = await page.evaluate(() => (window as unknown as { gone: { fell: number[] } }).gone);
  expect(gone.fell).toEqual([trap]);
  const name = await page.evaluate((p) => window.sandtable.store.static!.provinces[p].name, trap);
  await expect(page.locator(".toast", { hasText: `적 사단 1개 섬멸 · ${name}` })).toHaveCount(1);
  await shot(page, "1-notice");
  await page.locator(".log-button").click();
  const told = async () => (await lines.allTextContents()).reduce((sum, text) => sum + Number(/적 사단 (\d+)개 섬멸/.exec(text)![1]), 0);
  await expect.poll(told).toBe(1);
  await shot(page, "2-list");
  await page.evaluate(() => window.sandtable.cam.pan(300, 0));
  await lines.last().locator("button").click();
  await expect.poll(() => page.evaluate((p) => {
    const { x, y } = window.sandtable.screenOf(p)!;
    const map = document.querySelector("canvas.map")!.getBoundingClientRect();
    return Math.hypot(x - map.x - map.width / 2, y - map.y - map.height / 2);
  }, trap)).toBeLessThan(5);

  // What happens to warships again and again has lines of its own, and neither takes one of the other, in the list or over the map.
  const before = await lines.allTextContents();
  const tell = (what: "routed" | "kills", ship = 0) => page.evaluate(async ([what, ship, province]) => {
    const g = window.sandtable;
    if (what === "kills") g["kills"].push({ faction: 2, province, landless: false });
    else {
      const foe = { nation: "N", count: 1, others: false };
      g["seaNews"].push({ kind: "routed", ships: [ship], name: `S${ship}`, province, foe, how: "out", to: province, watched: "all", port: false });
    }
    g["tell"]([]);
    while (g["telling"]) await new Promise((r) => setTimeout(r, 20));
  }, [what, ship, trap] as const);
  const ships = page.locator(".notice-log li", { hasText: /S90\d/ });
  const fleets = Array.from({ length: before.length + 2 }, (_, i) => 901 + i);
  for (const ship of fleets) await tell("routed", ship);
  await expect(ships).toHaveCount(fleets.length);
  expect(await lines.allTextContents()).toEqual(before);
  await tell("kills");
  await expect.poll(told).toBe(gone.fell.length + 1);
  const killed = page.locator(".toast:not(.gone):not(.leaving)", { hasText: "섬멸 · " });
  const text = await killed.textContent();
  for (const ship of fleets) await tell("routed", ship);
  expect(await killed.textContent()).toBe(text);
  await expect(ships).toHaveCount(fleets.length);
  expect(await told()).toBe(gone.fell.length + 1);
});
