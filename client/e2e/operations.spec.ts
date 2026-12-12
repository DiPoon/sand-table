// The operational layer in the browser (docs/operations-plan.md section 8, and
// the scenes of the issue): two tabs on the generated map draw a front line
// with the mouse, draw an offensive line and start it, see the front follow
// the captures, change the line while the battle runs, draw a line while
// paused that applies on resuming, fall back, pick a mode and a commander,
// and the other tab sees none of it. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";

test.use({ baseURL: "http://127.0.0.1:8094" });

type Pt = { x: number; y: number };

const SHOTS = "test-results/screens";

function g<T>(page: Page, expr: string): Promise<T> {
  return page.evaluate(`(() => { const g = window.sandtable; return ${expr}; })()`) as Promise<T>;
}

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => (window as any).sandtable.drawn);
  await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

async function joinAs(page: Page, name: string, faction: string) {
  await page.goto("/");
  const button = page.locator(`.faction[data-key="${faction}"]`);
  await expect(button).toBeEnabled();
  await page.getByLabel("이름").fill(name);
  await button.click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
}

async function settled(page: Page, paused: boolean) {
  await page.waitForFunction((v) => {
    const s = (window as any).sandtable.store;
    return s.status?.paused === v && (!v || s.tick === s.status.tick);
  }, paused);
  if (paused) await page.waitForFunction(() => (window as any).sandtable.drawn);
}

async function setPaused(page: Page, paused: boolean) {
  if ((await g<boolean>(page, "g.store.status.paused")) !== paused) await page.keyboard.press("Space");
  await settled(page, paused);
}

/** Screen points of the provinces' sites, in page coordinates. */
async function sitesOf(page: Page, provinces: number[]): Promise<Pt[]> {
  return g<Pt[]>(page, `${JSON.stringify(provinces)}.map(p => g.screenOf(p))`);
}

/** A left drag through the points, with steps in between like a real hand. */
async function drag(page: Page, points: Pt[], shift = false) {
  if (shift) await page.keyboard.down("Shift");
  await page.mouse.move(points[0].x, points[0].y);
  await page.mouse.down();
  for (const p of points.slice(1)) await page.mouse.move(p.x, p.y, { steps: 6 });
  await page.mouse.up();
  if (shift) await page.keyboard.up("Shift");
}

/** Zooms in with the wheel around these provinces, as a player would. */
async function zoomTo(page: Page, provinces: number[], notches: number) {
  const ps = await sitesOf(page, provinces);
  const centre = { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length };
  await page.mouse.move(centre.x, centre.y);
  for (let k = 0; k < notches; k++) await page.mouse.wheel(0, -300);
  await page.waitForFunction(() => (window as any).sandtable.drawn);
}

/** Of these provinces, those on screen, nearest to a point first. */
async function nearOnScreen(page: Page, ids: number[], to: Pt): Promise<number[]> {
  const pts = await sitesOf(page, ids);
  const box = await page.locator("canvas.map").boundingBox();
  return ids
    .map((id, k) => ({ id, p: pts[k] }))
    .filter(({ p }) => p.x > box!.x + 30 && p.y > box!.y + 30 && p.x < box!.x + box!.width - 30 && p.y < box!.y + box!.height - 60)
    .sort((a, b) => Math.hypot(a.p.x - to.x, a.p.y - to.y) - Math.hypot(b.p.x - to.x, b.p.y - to.y))
    .map(({ id }) => id);
}

/** Orders provinces into a chain: start at one end, then always the nearest one left. */
function chain(page: Pt[], ids: number[]): number[] {
  const left = ids.map((id, k) => ({ id, p: page[k] }));
  left.sort((a, b) => a.p.y - b.p.y || a.p.x - b.p.x);
  const out = [left.shift()!];
  while (left.length > 0) {
    const last = out[out.length - 1].p;
    left.sort((a, b) => Math.hypot(a.p.x - last.x, a.p.y - last.y) - Math.hypot(b.p.x - last.x, b.p.y - last.y));
    out.push(left.shift()!);
  }
  return out.map((o) => o.id);
}

/** The view's army, or its lines as they will be once what was sent is applied. */
const armyExpr = (id: number) => `g.store.army(${id})`;
const linesExpr = (id: number) => `g.linesOf(${id})`;

test.describe.serial("operations", () => {
  test("draw a front and an offensive, run it, change it, fall back, and hide it from the other side", async ({ context }) => {
    const a = await context.newPage();
    const b = await context.newPage();
    await joinAs(a, "alice", "bragiatum");
    await joinAs(b, "bob", "zekrildsta");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await setPaused(a, true);
    await settled(b, true);

    // The army bar lists our three armies; the other side has its own three.
    await expect(a.locator(".army")).toHaveCount(3);
    expect(await g<number[]>(a, "g.store.armies.map(x => x.id)")).toEqual([1, 2, 3]);
    expect(await g<number[]>(b, "g.store.armies.map(x => x.id)")).toEqual([4, 5, 6]);

    // 1. The front: pick the 1st Army and drag along the stretch of border it stands on.
    await a.locator('.army[data-army="1"]').click();
    await a.keyboard.press("f");
    await expect(a.locator('.tool[data-tool="front"]')).toHaveAttribute("aria-pressed", "true");
    const stand = await g<number[]>(
      a,
      `[...new Set(g.store.armyDivisions(1).filter(d => g.store.isContact(1, d.province)).map(d => d.province))]`,
    );
    expect(stand.length).toBeGreaterThan(2);
    await zoomTo(a, stand, 2);
    const route = chain(await sitesOf(a, stand), stand);
    await drag(a, await sitesOf(a, route));
    // Sent while paused: drawn faint, and not yet in the view.
    expect(await g<number[]>(a, `${armyExpr(1)}.front`)).toEqual([]);
    const drawn = await g<number[]>(a, `${linesExpr(1)}.front`);
    for (const p of stand) expect(drawn).toContain(p);
    await shot(a, "ops-1a-front-drawn-paused");
    // Resuming applies it on the next tick; the army's divisions walk to their posts along it.
    await a.locator(".speed", { hasText: "5" }).click();
    await setPaused(a, false);
    await a.waitForFunction(() => (window as any).sandtable.store.army(1).front.length > 0);
    await a.waitForFunction(
      () => {
        const s = (window as any).sandtable.store;
        const ds = s.armyDivisions(1);
        return ds.length > 0 && ds.every((d: any) => d.post >= 0 && d.post === d.province);
      },
      undefined,
      { timeout: 60_000 },
    );
    await setPaused(a, true);
    await settled(b, true);
    const front = await g<number[]>(a, `${armyExpr(1)}.front`);
    const posts = await g<number[]>(a, "g.store.armyDivisions(1).map(d => d.post)");
    for (const p of posts) expect(front).toContain(p);
    // Evenly: no province of the front holds two more than another.
    const count = front.map((p) => posts.filter((q) => q === p).length);
    expect(Math.max(...count) - Math.min(...count)).toBeLessThanOrEqual(1);
    await shot(a, "ops-1b-front-held");

    // 2. The offensive line: enemy provinces next to the front, drawn with the offensive tool.
    await a.keyboard.press("g");
    const across = await g<number[]>(
      a,
      `[...new Set(${armyExpr(1)}.front.flatMap(p => g.store.static.neighbours[p]).filter(n => g.store.static.passable(n) && g.store.provinces[n].controller !== 1))]`,
    );
    const target = chain(await sitesOf(a, across), across).slice(0, 4);
    await drag(a, await sitesOf(a, target));
    // The line holds the cells drawn through, in order, and any cell the pointer crossed between
    // them (ours too): it starts and ends where the drag did (docs/attack-lines-plan.md section 5.13).
    const drawnLine = await g<number[][]>(a, `${linesExpr(1)}.stages.map(s => s.provinces)`);
    expect(drawnLine.length).toBe(1);
    expect([drawnLine[0][0], drawnLine[0][drawnLine[0].length - 1]]).toEqual([target[0], target[target.length - 1]]);
    for (const p of target) expect(drawnLine[0]).toContain(p);
    // Its ground is drawn under it.
    expect(await g<number>(a, "g.areasOf(1)[0].area.length")).toBeGreaterThanOrEqual(target.length);
    await shot(a, "ops-2a-offensive-line");
    // Start it; the order takes a few ticks to reach the army.
    await a.getByRole("button", { name: "공세 시작" }).click();
    await setPaused(a, false);
    await a.waitForFunction(() => (window as any).sandtable.store.army(1).executing === 2);
    const ready = await g<number>(a, `${armyExpr(1)}.readyTick`);
    expect(ready).toBeGreaterThan(await g<number>(a, "g.store.tick"));
    // The divisions go for the front row of the ground the server set.
    await a.waitForFunction(() => {
      const s = (window as any).sandtable.store;
      const area = s.army(1).area ?? [];
      return s.armyDivisions(1).some((d: any) => area.includes(d.post) && d.path.length > 0);
    });
    await setPaused(a, true);
    await settled(b, true);
    await shot(a, "ops-2b-offensive-running");
    await setPaused(a, false);
    // A capture: the front follows into the taken province.
    const taken = await a.waitForFunction(
      (t) => {
        const s = (window as any).sandtable.store;
        return t.find((p: number) => s.provinces[p].controller === 1 && s.army(1).front.includes(p));
      },
      drawnLine[0],
      { timeout: 120_000 },
    );
    expect(await taken.jsonValue()).toBeGreaterThanOrEqual(0);
    await setPaused(a, true);
    await settled(b, true);
    await shot(a, "ops-2c-front-advanced");
    await shot(b, "ops-6-other-side");

    // 6. The other side sees none of it: no army of ours, no post or planning on our divisions.
    expect(await g<number[]>(b, "g.store.armies.map(x => x.id)")).toEqual([4, 5, 6]);
    expect(await g<boolean>(b, "g.store.divisions.filter(d => d.faction === 1).every(d => !d.own && d.army === 0 && d.post === -1)")).toBe(true);

    // 3. Change the line while it runs (not paused): a new line along the border; the army turns to it.
    const others = await g<number[]>(
      a,
      `g.store.provinces.map((p, i) => i).filter(i => g.store.static.passable(i) && g.store.provinces[i].controller === 2 && g.store.static.neighbours[i].some(n => g.store.provinces[n].controller === 1) && !${JSON.stringify(target)}.includes(i))`,
    );
    const aim = (await sitesOf(a, target))[0];
    const turn = (await nearOnScreen(a, others, aim)).slice(3, 5);
    expect(turn.length).toBe(2);
    await setPaused(a, false);
    const before = await g<number>(a, "g.store.tick");
    await drag(a, await sitesOf(a, turn));
    expect(await g<number>(a, "g.store.tick")).toBeGreaterThan(before); // it ran while drawing
    // The new line replaces the old one: from where the drag started to where it ended, with the cells passed between.
    const turned = await g<number[][]>(a, `${linesExpr(1)}.stages.map(s => s.provinces)`);
    expect(turned.length).toBe(1);
    expect([turned[0][0], turned[0][turned[0].length - 1]]).toEqual(turn);
    // The first line may have been taken whole while drawing: then the army went back to holding
    // the front (it had no next stage), and the new line waits for the offensive to be started again.
    // Wait for the turn. The view can lag the server by a tick, so look again each time: if the
    // army is holding (with nothing on its way), start the offensive again.
    const deadline = Date.now() + 30_000;
    for (;;) {
      const turnedTo = await g<boolean>(
        a,
        `g.store.armyDivisions(1).some(d => ${JSON.stringify(turned[0])}.includes(d.post))`,
      );
      if (turnedTo) break;
      expect(Date.now()).toBeLessThan(deadline);
      if ((await g<number>(a, "g.ordersOf(1).executing")) !== 2) {
        await a.getByRole("button", { name: "공세 시작" }).click();
      }
      await a.waitForTimeout(250);
    }
    await setPaused(a, true);
    await settled(b, true);
    await shot(a, "ops-3-new-target");

    // 4. Fall back: a fallback line deep in our land, then the button.
    await a.locator(".run .back").click();
    await a.keyboard.press("b");
    const rear = await g<number[]>(
      a,
      `g.store.provinces.map((p, i) => i).filter(i => g.store.static.passable(i) && g.store.provinces[i].controller === 1 && !g.store.isContact(1, i) && g.store.static.neighbours[i].some(n => g.store.isContact(1, n) && g.store.army(1).front.includes(n)))`,
    );
    expect(rear.length).toBeGreaterThan(0);
    const near = (await nearOnScreen(a, rear, aim)).slice(0, 3);
    const back = chain(await sitesOf(a, near), near);
    await drag(a, await sitesOf(a, back));
    expect(await g<number[]>(a, `${linesExpr(1)}.fallback`)).toEqual(back);
    await setPaused(a, false);
    await a.waitForFunction(
      (t) => {
        const s = (window as any).sandtable.store;
        return s.army(1).executing === 3 && s.armyDivisions(1).every((d: any) => d.retreating || t.includes(d.post));
      },
      back,
      { timeout: 30_000 },
    );
    await a.waitForTimeout(1500);
    await setPaused(a, true);
    await settled(b, true);
    await shot(a, "ops-4-fallback");

    // 5. Mode and commander: careful, and the bold test commander.
    await a.locator(".run select.mode").selectOption({ label: "신중" });
    await a.locator(".run select.commander").selectOption({ label: "Test Commander (Bold)" });
    await setPaused(a, false);
    await a.waitForFunction(() => {
      const army = (window as any).sandtable.store.army(1);
      return army.mode === 1 && army.commander === 1;
    });
    await setPaused(a, true);
    await settled(b, true);
    await expect(a.locator('.army[data-army="1"] .army-commander')).toHaveText("Test Commander (Bold)");
    await shot(a, "ops-5-mode-commander");

    // The eraser: a click on the offensive line removes it. If the line was taken whole meanwhile
    // (its stage is then done and gone), draw one first.
    let line = await g<number[][]>(a, `${linesExpr(1)}.stages.map(s => s.provinces)`);
    if (line.length === 0) {
      await a.keyboard.press("g");
      const fresh = await g<number[]>(
        a,
        `[...new Set(g.store.army(1).front.flatMap(p => g.store.static.neighbours[p]).filter(n => g.store.static.passable(n) && g.store.provinces[n].controller !== 1))]`,
      );
      const near = (await nearOnScreen(a, fresh, aim)).slice(0, 2);
      await drag(a, await sitesOf(a, near));
      line = await g<number[][]>(a, `${linesExpr(1)}.stages.map(s => s.provinces)`);
    }
    await a.keyboard.press("x");
    expect(line.length).toBe(1);
    const frontBefore = await g<number[]>(a, `${linesExpr(1)}.front`);
    const mid = (await sitesOf(a, line[0]))[0];
    await a.mouse.click(mid.x, mid.y);
    expect(await g<number[][]>(a, `${linesExpr(1)}.stages.map(s => s.provinces)`)).toEqual([]);
    // The click took the line, not a front cell next to it.
    expect(await g<number[]>(a, `${linesExpr(1)}.front`)).toEqual(frontBefore);
    await a.keyboard.press("Escape");
    expect(await g<string | null>(a, "g.tool")).toBeNull();
  });
});
