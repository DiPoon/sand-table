// Division types and the daily refill in the browser (docs/m2-plan.md section
// 12): two tabs on the generated map. The panel shows the type and its numbers;
// the top bar shows the faction's reserve; a battle takes strength, and the
// next day refills it from the reserve. The other side sees none of our
// reserve. On the sample map, divisions that keep attacking empty the reserve,
// and then a damaged division stays as it is. Screenshots go to
// test-results/screens.

import { expect, type Page, test } from "@playwright/test";

test.use({ baseURL: "http://127.0.0.1:8095" });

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

/** Drags the map so that the middle of these provinces comes to the middle of the map, then zooms in with the wheel there, as a player would. */
async function zoomTo(page: Page, provinces: number[], notches: number) {
  // The panel of a selection covers the right of the map: clear the selection first.
  await page.keyboard.press("Escape");
  await expect(page.locator(".panel")).toBeHidden();
  const box = (await page.locator("canvas.map").boundingBox())!;
  const middle = { x: box.x + box.width * 0.4, y: box.y + box.height / 2 };
  const inside = (p: Pt) => p.x > box.x && p.y > box.y && p.x < box.x + box.width && p.y < box.y + box.height;
  let before = await g<Pt[]>(page, `${JSON.stringify(provinces)}.map(p => g.screenOf(p))`);
  // Off the screen: zoom out around the middle until they are on it.
  for (let k = 0; k < 10 && !before.every(inside); k++) {
    await page.mouse.move(middle.x, middle.y);
    await page.mouse.wheel(0, 300);
    await page.waitForFunction(() => (window as any).sandtable.drawn);
    before = await g<Pt[]>(page, `${JSON.stringify(provinces)}.map(p => g.screenOf(p))`);
  }
  const from = { x: before.reduce((s, p) => s + p.x, 0) / before.length, y: before.reduce((s, p) => s + p.y, 0) / before.length };
  await page.mouse.move(from.x, from.y);
  await page.mouse.down({ button: "middle" });
  await page.mouse.move(middle.x, middle.y, { steps: 8 });
  await page.mouse.up({ button: "middle" });
  const ps = await g<Pt[]>(page, `${JSON.stringify(provinces)}.map(p => g.screenOf(p))`);
  const centre = { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length };
  await page.mouse.move(centre.x, centre.y);
  for (let k = 0; k < notches; k++) await page.mouse.wheel(0, -300);
  await page.waitForFunction(() => (window as any).sandtable.drawn);
}

async function clickCounter(page: Page, division: number) {
  await page.waitForFunction((id) => !!(window as any).sandtable.counterOf(id), division);
  const p = await g<Pt>(page, `g.counterOf(${division})`);
  await page.mouse.click(p.x, p.y);
}

async function rightClickProvince(page: Page, province: number) {
  const p = await g<Pt>(page, `g.screenOf(${province})`);
  await page.mouse.click(p.x, p.y, { button: "right" });
}

/** The ID of the division with this name. */
function named(page: Page, name: string): Promise<number> {
  return g<number>(page, `g.store.divisions.find(d => d.own && d.name === ${JSON.stringify(name)}).id`);
}

const panel = (page: Page) => page.locator(".panel");

/** The value next to a label in the panel. */
const row = (page: Page, label: string) => panel(page).locator("dt", { hasText: label }).locator("+ dd");

test.describe.serial("types and the daily refill", () => {
  test("types in the panel, the reserve, a battle's losses and the next day's refill", async ({ context }) => {
    const a = await context.newPage();
    const b = await context.newPage();
    await joinAs(a, "alice", "starerkbom");
    await joinAs(b, "bob", "sotirkvale");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await setPaused(a, true);
    await settled(b, true);

    // 2. The top bar shows our reserve: 20% of the max strength of our 30 divisions.
    await expect(a.locator(".topbar .reserve")).toHaveText("예비 병력54,000");

    // 1. Three types: the 1st Infantry and the 1st Breakthrough, both on the border.
    const infantry = await named(a, "1st Infantry");
    const breakthrough = await named(a, "1st Breakthrough");
    const armored = await named(a, "1st Armored");
    const at = (id: number) => g<number>(a, `g.store.division(${id}).province`);
    await zoomTo(a, [await at(infantry), await at(breakthrough)], 3);
    await clickCounter(a, infantry);
    await expect(panel(a).locator("h2")).toHaveText("1st Infantry");
    await expect(row(a, "유형")).toHaveText("Infantry");
    await expect(row(a, "능력")).toHaveText("공격 60 · 방어 20% · 속도 4km/시");
    await expect(row(a, "병력")).toContainText("10,000 / 10,000");
    await expect(panel(a).locator("dt", { hasText: "인력" })).toHaveCount(0);
    await shot(a, "m2-1a-infantry");
    await clickCounter(a, breakthrough);
    await expect(row(a, "유형")).toHaveText("Breakthrough");
    await expect(row(a, "능력")).toHaveText("공격 130 · 방어 5% · 속도 3km/시");
    await expect(row(a, "병력")).toContainText("8,000 / 8,000");
    await expect(row(a, "조직력")).toContainText("500 / 500");
    await shot(a, "m2-1b-breakthrough");
    // The counters' letters are the first letters of the type names.
    expect(await g<string[]>(a, "g.store.static.unitTypes.map(u => u.name[0])")).toEqual(["A", "B", "I"]);
    await zoomTo(a, [await at(armored)], 2);
    await clickCounter(a, armored);
    await expect(row(a, "유형")).toHaveText("Armor");
    await expect(row(a, "능력")).toHaveText("공격 110 · 방어 10% · 속도 8km/시");
    await expect(row(a, "병력")).toContainText("6,000 / 6,000");
    await shot(a, "m2-1c-armor");

    // 3. Attack across the border: an own infantry division next to a province where an enemy
    // infantry division stands, the one with the shortest way back out.
    const infantryType = await g<number>(a, `g.store.static.unitTypes.findIndex(u => u.key === "infantry")`);
    const [attacker, target] = await g<[number, number]>(
      a,
      `g.store.divisions.filter(d => d.own && d.type === ${infantryType}).flatMap(d => g.store.static.neighbours[d.province]
        .filter(n => g.store.provinces[n].controller !== g.store.factionId && g.store.divisionsIn(n).some(e => !e.own) && g.store.divisionsIn(n).every(e => e.type === ${infantryType}))
        .map(n => [d.id, n, g.store.static.edgeCost(n, d.province)])).sort((x, y) => x[2] - y[2])[0].slice(0, 2)`,
    );
    const enemy = await g<number>(a, `g.store.divisionsIn(${target}).find(e => !e.own).id`);
    await zoomTo(a, [await at(attacker), target], 2);
    await clickCounter(a, attacker);
    await expect(panel(a).locator("h2")).toHaveText(await g<string>(a, `g.store.division(${attacker}).name`));
    await a.locator(".speed", { hasText: "5" }).click();
    // It walks in at 4 km a tick. Set out so that the fight begins just after the first day's
    // refill: then it is back out before the second one, with the battle's losses to fill.
    const walk = await g<number>(a, `Math.ceil(g.store.static.edgeCost(${await at(attacker)}, ${target}) / 4000)`);
    await setPaused(a, false);
    await a.waitForFunction((t) => (window as any).sandtable.store.tick >= t, 25 - walk, { timeout: 60_000 });
    await setPaused(a, true);
    await rightClickProvince(a, target);
    await setPaused(a, false);
    await a.waitForFunction(
      (id) => {
        const d = (window as any).sandtable.store.division(id);
        return d && d.strength <= 9_900;
      },
      attacker,
      { timeout: 60_000 },
    );
    await setPaused(a, true);
    await settled(b, true);
    const hurt = await g<number>(a, `g.store.division(${attacker}).strength`);
    await zoomTo(a, [await at(attacker), target], 0);
    await clickCounter(a, attacker);
    await expect(row(a, "병력")).toContainText(`${hurt.toLocaleString("ko-KR")} / 10,000`);
    await shot(a, "m2-3a-own-after-battle");
    if (await g<boolean>(a, `!!g.store.division(${enemy})`)) {
      // An enemy division is not selected: the click opens its province, which lists it with its
      // strength and organization bars.
      await zoomTo(a, [await at(enemy)], 2);
      await clickCounter(a, enemy);
      const name = await g<string>(a, `g.store.division(${enemy}).name`);
      await expect(panel(a).locator(".divlist li", { hasText: name })).toBeVisible();
      await shot(a, "m2-3b-enemy-panel");
    }
    // 4. Pull out of the attack and let a day pass: the division gets strength from the reserve.
    const home = await g<number>(a, `g.store.division(${attacker}).enteredFrom`);
    await zoomTo(a, [await at(attacker), home], 0);
    await clickCounter(a, attacker);
    await rightClickProvince(a, home);
    await setPaused(a, false);
    await a.waitForFunction(([id, p]) => (window as any).sandtable.store.division(id)?.province === p, [attacker, home], { timeout: 60_000 });
    await setPaused(a, true);
    await settled(b, true);
    const reserve = await g<number>(a, "g.store.reserve");
    const before = await g<number>(a, `g.store.division(${attacker}).strength`);
    // Strength of all our divisions: what the day adds to them is what it takes from our reserve.
    const ownTotal = `g.store.divisions.filter(d => d.own).reduce((s, d) => s + d.strength, 0)`;
    const totalBefore = await g<number>(a, ownTotal);
    const day = Math.floor((await g<number>(a, "g.store.tick")) / 24 + 1) * 24;
    await setPaused(a, false);
    await a.waitForFunction((t) => (window as any).sandtable.store.tick >= t, day, { timeout: 60_000 });
    await setPaused(a, true);
    await settled(b, true);
    const after = await g<number>(a, `g.store.division(${attacker}).strength`);
    expect(after).toBeGreaterThan(before);
    const now = await g<number>(a, "g.store.reserve");
    expect(now).toBeLessThan(reserve);
    expect(reserve - now).toBe((await g<number>(a, ownTotal)) - totalBefore);
    await zoomTo(a, [await at(attacker)], 0);
    await clickCounter(a, attacker);
    await expect(row(a, "병력")).toContainText(`${after.toLocaleString("ko-KR")} / 10,000`);
    await expect(a.locator(".topbar .reserve")).toHaveText(`예비 병력${now.toLocaleString("ko-KR")}`);
    await shot(a, "m2-4-refilled-next-day");
  });
});

test.describe.serial("an empty reserve", () => {
  test.use({ baseURL: "http://127.0.0.1:8096" });

  test("on the sample map, attacks again and again until the reserve runs out; then a damaged division stays as it is", async ({ context }) => {
    const a = await context.newPage();
    const b = await context.newPage();
    await joinAs(a, "alice", "azure");
    await joinAs(b, "bob", "crimson");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await a.locator(".speed", { hasText: "5" }).click();
    await expect(a.locator(".topbar .reserve")).toHaveText("예비 병력7,200");

    // Whenever an own division stands still with some organization back, send it at the nearest
    // enemy in sight. Until the reserve is empty and some division is down since.
    type Status = { reserve: number; idle: [number, number][]; hurt: number | null; tick: number };
    const status = () =>
      g<Status>(
        a,
        `(() => {
          const s = g.store, st = s.static;
          const enemies = s.divisions.filter(e => !e.own && !e.retreating);
          const dist = (p, q) => Math.hypot(st.provinces[p].x - st.provinces[q].x, st.provinces[p].y - st.provinces[q].y);
          const idle = s.divisions.filter(d => d.own && !d.retreating && d.path.length === 0
              && d.org * 2 >= st.unitTypes[d.type].maxOrg && enemies.length > 0)
            .map(d => [d.id, enemies.slice().sort((x, y) => dist(x.province, d.province) - dist(y.province, d.province))[0].province]);
          // Down, at home, and drawn: one still fighting in enemy land could be destroyed.
          const hurt = s.divisions.find(d => d.own && d.strength < st.unitTypes[d.type].maxStrength
            && !d.retreating && !s.attacks(d) && d.path.length === 0 && g.counterOf(d.id));
          return { reserve: s.reserve, idle, hurt: hurt ? hurt.id : null, tick: s.tick };
        })()`,
      );
    let now = await status();
    while (now.reserve > 0 || now.hurt === null) {
      expect(now.tick, "the reserve did not run out").toBeLessThan(24 * 60);
      for (const [id, target] of now.idle) {
        if (!(await g<boolean>(a, `!!g.counterOf(${id})`))) continue;
        await clickCounter(a, id);
        await rightClickProvince(a, target);
      }
      await a.waitForTimeout(200);
      now = await status();
    }
    // The reserve is empty and a division is down. Let a day pass: it gets nothing.
    const hurt = now.hurt!;
    const start = await g<{ strength: number; tick: number }>(
      a,
      `({ strength: g.store.division(${hurt}).strength, tick: g.store.tick })`,
    );
    // The second day boundary from now, so that at least one whole day passes.
    const day = Math.floor(start.tick / 24 + 2) * 24;
    await a.waitForFunction((t) => (window as any).sandtable.store.tick >= t, day, { timeout: 60_000 });
    await setPaused(a, true);
    const d = await g<{ strength: number; max: number }>(
      a,
      `({ strength: g.store.division(${hurt}).strength, max: g.store.static.unitTypes[g.store.division(${hurt}).type].maxStrength })`,
    );
    expect(await g<number>(a, "g.store.reserve")).toBe(0);
    expect(d.strength).toBeLessThanOrEqual(start.strength);
    expect(d.strength).toBeLessThan(d.max);
    await a.evaluate((id) => (window as any).sandtable.selectOnly(id), hurt); // others may have joined it
    await expect(row(a, "병력")).toContainText(`${d.strength.toLocaleString("ko-KR")} / ${d.max.toLocaleString("ko-KR")}`);
    await expect(a.locator(".topbar .reserve")).toHaveText("예비 병력0");
    await shot(a, "m2-6-reserve-empty");
  });
});
