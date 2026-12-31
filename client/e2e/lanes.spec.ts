// The seas closed to supplies (docs/economy.md section 8), on the map of Europe as Italy: they are painted on the map
// of the economy, the page says which port no ship would get to any more, and the match goes on under the brush.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, redrawn, resume, run, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8157), viewport: { width: 1280, height: 800 } });

/** Brings a province to the middle of the map, each cell `size` pixels wide. */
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

async function point(page: Page, id: number) {
  const s = (await page.evaluate((id) => window.sandtable.screenOf(id), id))!;
  await page.mouse.move(s.x + 3, s.y);
  await page.mouse.move(s.x, s.y);
}

async function paint(page: Page, id: number) {
  await point(page, id);
  await page.mouse.down();
  await page.mouse.up();
}

const shot = async (page: Page, name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/lanes-${name}.png` });
};
const closed = (page: Page) => page.evaluate(() => [...window.sandtable.store.supply.forbidden]);

test("the player closes seas to supplies and opens them again", async ({ page }) => {
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);
  await page.waitForFunction(() => window.sandtable.store.designator.route(window.sandtable.store.provinces, 1, 0, 0, 1) !== undefined);

  // Palermo and all the seas right off it. The player has it filled up, and closes the seas before a ship
  // gets there: a port that is full waits for nothing.
  const { port, name, off } = await page.evaluate(() => {
    const { store, session } = window.sandtable;
    const st = store.static!;
    const port = st.provinces.find((p) => p.name === "팔레르모")!.id;
    session.order({ case: "rallyStock", value: { province: port, on: true } });
    return { port, name: st.provinces[port].name, off: st.lanes[port].filter((p) => st.isSea(p)) };
  });
  await page.locator('.mapmodes [data-mode="economy"]').click();
  await look(page, port);
  const tool = page.locator('.build-tool[data-build="waters"]');
  await tool.click();
  await expect(tool).toHaveAttribute("aria-pressed", "true");
  const hint = page.locator(".hint");
  await expect(hint).toContainText("바다를 칠하면");
  await point(page, port);
  await expect(hint).toHaveText("바다 칸만 칠합니다");

  await test.step("a single cell, and the port that it cuts off", async () => {
    await expect(page.locator(".held-tool")).toHaveText("브러시 · 한 칸");
    // The same by hand, without a keyboard.
    const brush = page.locator(".sea-brush");
    await expect(brush.locator(".sea-size")).toHaveValue("1");
    await expect(brush.locator(".sea-erase")).toBeDisabled();
    for (const [i, sea] of off.entries()) {
      await point(page, sea);
      await expect(hint).toContainText(`막은 바다 ${i + 1}칸`);
      if (i === off.length - 1) {
        await expect(hint).toContainText(`이대로면 ${name}로 가는 뱃길이 없어집니다`);
        await expect(hint).toHaveClass(/costly/);
        await shot(page, "cut");
      }
      await paint(page, sea);
      await expect.poll(() => closed(page)).toHaveLength(i + 1);
    }
    expect((await closed(page)).sort()).toEqual([...off].sort());
    await expect(page.locator(".closed-seas .count")).toHaveText(`${off.length}칸`);
  });

  await test.step("nothing is sent there, and the page says why", async () => {
    const cut = await run(page, 60, `s.supply.severed.includes(${port}) && !s.sends.some((x) => x.path.some((p) => [${off}].includes(p)))`);
    expect(cut.ok).toBe(true);
    await expect(page.locator(".toast", { hasText: `${name}로 갈 뱃길이 막은 바다뿐이라` })).toBeVisible();
    await tool.click();
    await look(page, port);
    const s = (await page.evaluate((id) => window.sandtable.screenOf(id), port))!;
    await page.mouse.click(s.x, s.y + 20);
    await expect(page.locator(".panel .status-line", { hasText: "막은 바다뿐이라" }).first()).toBeVisible();
    await shot(page, "severed");
    // One press on the port does all of it, both ways.
    const lanes = page.locator(".panel .port-lanes");
    await expect(lanes).toHaveText("뱃길 다시 열기");
    await lanes.click();
    await expect.poll(() => closed(page)).toEqual([]);
    await expect(lanes).toHaveText("뱃길 막기");
    await shot(page, "port");
    // What waits there for a full load past a warship is told at both ports. The staff reports it; here it is put in.
    const other = await page.evaluate((port) => {
      const { store } = window.sandtable;
      const other = store.provinces.findIndex((p, i) => i !== port && !!p.own && p.hub > 0 && store.static!.isHarbor(i) && !store.traffic(port).going.some((t) => t.other === i));
      store.supply = { ...store.supply, gathering: [{ from: port, to: other }] };
      window.sandtable["updatePanel"]();
      return store.static!.provinces[other].name;
    }, port);
    const gathers = page.locator(".panel .traffic.going li", { hasText: "한꺼번에 보내려고 모으는 중" });
    await expect(gathers).toContainText(`→ ${other}`);
    await shot(page, "gathering");
    await lanes.click();
    await expect.poll(async () => (await closed(page)).sort()).toEqual([...off].sort());
    await expect(page.locator(".confirm")).toBeHidden(); // no other port lies behind these seas
    await page.keyboard.press("Escape");
  });

  await test.step("a stroke is not broken off by the match that runs under it, and Shift takes out", async () => {
    await tool.click();
    await look(page, off[0]);
    // Seen at every tick from here on: the port may be full before the match is paused again, and then nothing sails.
    const sailed = await page.evaluateHandle((sea) => {
      const { store } = window.sandtable;
      const seen = { again: false };
      store.subscribe(() => { if (!store.supply.severed.length && store.sends.some((x) => x.path.includes(sea))) seen.again = true; });
      return seen;
    }, off[0]);
    await resume(page);
    await point(page, off[0]);
    await page.keyboard.down("Shift");
    await page.mouse.down();
    const from = await page.evaluate(() => window.sandtable.store.tick);
    await page.waitForFunction((from) => window.sandtable.store.tick > from + 3, from);
    await page.mouse.up();
    await page.keyboard.up("Shift");
    await expect.poll(() => closed(page)).toEqual([...off].filter((p) => p !== off[0]));
    // The eraser stays in hand from one tick to the next.
    await page.keyboard.press("e");
    const then = await page.evaluate(() => window.sandtable.store.tick);
    await page.waitForFunction((then) => window.sandtable.store.tick > then + 3, then);
    await expect(page.locator(".held-tool")).toContainText("지우개");
    await page.keyboard.press("e");
    await expect.poll(() => sailed.evaluate((seen) => seen.again)).toBe(true);
    await pause(page);
  });

  await test.step("a wide brush, Escape, and all of it opened at once", async () => {
    await look(page, off[0], 25);
    await point(page, off[0]); // its size is told beside the pointer, which was left on the button that pauses
    for (let i = 0; i < 4; i++) await page.keyboard.press("]");
    await expect(page.locator(".held-tool")).toHaveText("브러시 · 인접 7칸까지");
    const before = await closed(page);
    await point(page, off[0]);
    await page.mouse.down();
    await page.keyboard.press("Escape");
    await page.mouse.up();
    expect(await closed(page)).toEqual(before);
    await paint(page, off[0]);
    await expect.poll(async () => (await closed(page)).length).toBeGreaterThan(20);
    await shot(page, "wide");
    const brush = page.locator(".sea-brush");
    await brush.locator(".sea-erase").click();
    await expect(brush.locator(".sea-erase")).toHaveAttribute("aria-pressed", "true");
    await brush.locator(".sea-size").selectOption({ label: "한 칸" });
    const wide = await closed(page);
    await paint(page, off[0]);
    await expect.poll(() => closed(page)).toEqual(wide.filter((p) => p !== off[0]));
    await shot(page, "eraser");
    await page.locator(".closed-seas .closed-off").click();
    await expect.poll(() => closed(page)).toEqual([]);
    await expect(page.locator(".closed-seas")).toBeHidden();
    await tool.click();
    await expect(brush).toBeHidden();
  });
});
