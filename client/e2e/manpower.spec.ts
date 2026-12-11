// Division types, manpower and equipment in the browser (docs/m2-plan.md
// section 12): two tabs on the generated map. The panel shows the type and,
// for own divisions, manpower and equipment against the full complement; the
// top bar shows the faction's pool and stockpile; a battle takes men and
// equipment, and the next day refills them from the pool. The other side sees
// no numbers of ours. On the sample map, an armoured division that keeps
// attacking empties the stockpile of tanks, and then refills its men but not its
// strength. Screenshots go to test-results/screens.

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
  return g<number>(page, `g.store.divisions.find(d => d.name === ${JSON.stringify(name)}).id`);
}

const panel = (page: Page) => page.locator(".panel");

/** The value next to a label in the panel. */
const row = (page: Page, label: string) => panel(page).locator("dt", { hasText: label }).locator("+ dd");

test.describe.serial("manpower and equipment", () => {
  test("types and numbers in the panel, the reserves, a battle's losses and the next day's refill", async ({ context }) => {
    const a = await context.newPage();
    const b = await context.newPage();
    await joinAs(a, "alice", "bragiatum");
    await joinAs(b, "bob", "zekrildsta");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await setPaused(a, true);
    await settled(b, true);

    // 2. The top bar shows our pool and stockpile: 20% of the complement of our 30 divisions.
    const reserves = a.locator(".reserves");
    await expect(reserves).toContainText("인력68,760");
    await expect(reserves).toContainText("Artillery266");
    await expect(reserves).toContainText("Small Arms6,060");
    await expect(reserves).toContainText("Tanks240");

    // 1. Three types: the 1st Infantry and the 1st Breakthrough stand next to each other.
    const infantry = await named(a, "1st Infantry");
    const breakthrough = await named(a, "1st Breakthrough");
    const armored = await named(a, "1st Armored");
    const at = (id: number) => g<number>(a, `g.store.division(${id}).province`);
    await zoomTo(a, [await at(infantry), await at(breakthrough)], 3);
    await clickCounter(a, infantry);
    await expect(panel(a).locator("h2")).toHaveText("1st Infantry");
    await expect(row(a, "유형")).toHaveText("Infantry");
    await expect(row(a, "능력")).toHaveText("공격 60 · 방어 20% · 속도 4km/시");
    await expect(row(a, "인력")).toContainText("12,000 / 12,000");
    await expect(row(a, "Small Arms")).toContainText("1,200 / 1,200");
    await expect(row(a, "Artillery")).toContainText("36 / 36");
    await expect(panel(a).locator("dt", { hasText: "Tanks" })).toHaveCount(0); // none in the complement
    await shot(a, "m2-1a-infantry");
    await clickCounter(a, breakthrough);
    await expect(row(a, "유형")).toHaveText("Breakthrough");
    await expect(row(a, "능력")).toHaveText("공격 130 · 방어 5% · 속도 3km/시");
    await expect(row(a, "인력")).toContainText("9,000 / 9,000");
    await expect(row(a, "Artillery")).toContainText("144 / 144");
    await shot(a, "m2-1b-breakthrough");
    // The counters' letters are the first letters of the type names.
    expect(await g<string[]>(a, "g.store.static.unitTypes.map(u => u.name[0])")).toEqual(["A", "B", "I"]);
    await zoomTo(a, [await at(armored)], 2);
    await clickCounter(a, armored);
    await expect(row(a, "유형")).toHaveText("Armor");
    await expect(row(a, "인력")).toContainText("10,800 / 10,800");
    await expect(row(a, "Tanks")).toContainText("200 / 200");
    await shot(a, "m2-1c-armor");

    // 3. Attack across the border: an own division next to a province where an enemy stands.
    const infantryType = await g<number>(a, `g.store.static.unitTypes.findIndex(u => u.key === "infantry")`);
    const [attacker, target] = await g<[number, number]>(
      a,
      `g.store.divisions.filter(d => d.own && d.type === ${infantryType}).flatMap(d => g.store.static.neighbours[d.province]
        .filter(n => g.store.provinces[n].controller !== 1 && g.store.divisionsIn(n).some(e => !e.own))
        .map(n => [d.id, n]))[0]`,
    );
    const enemy = await g<number>(a, `g.store.divisionsIn(${target}).find(e => !e.own).id`);
    await zoomTo(a, [await at(attacker), target], 2);
    await clickCounter(a, attacker);
    await expect(panel(a).locator("h2")).toHaveText(await g<string>(a, `g.store.division(${attacker}).name`));
    await rightClickProvince(a, target);
    await a.locator(".speed", { hasText: "5" }).click();
    await setPaused(a, false);
    await a.waitForFunction(
      (id) => {
        const d = (window as any).sandtable.store.division(id);
        return d && d.manpower <= 11_800;
      },
      attacker,
      { timeout: 60_000 },
    );
    await setPaused(a, true);
    await settled(b, true);
    // Both strength bars are down; our numbers are down, the enemy's are not shown to us.
    const hurt = await g<{ manpower: number; strength: number; tick: number }>(
      a,
      `({ manpower: g.store.division(${attacker}).manpower, strength: g.store.division(${attacker}).strength, tick: g.store.tick })`,
    );
    expect(hurt.strength).toBeLessThan(10_000);
    await zoomTo(a, [await at(attacker), target], 0);
    await clickCounter(a, attacker);
    await expect(row(a, "인력")).toContainText(`${hurt.manpower.toLocaleString("ko-KR")} / 12,000`);
    await shot(a, "m2-3a-own-after-battle");
    if (await g<boolean>(a, `!!g.store.division(${enemy})`)) {
      await zoomTo(a, [await at(enemy)], 2);
      // An enemy division is not selected: the click opens its province, which lists it with its
      // strength and organization bars only.
      await clickCounter(a, enemy);
      const name = await g<string>(a, `g.store.division(${enemy}).name`);
      await expect(panel(a).locator(".divlist li", { hasText: name })).toBeVisible();
      await expect(panel(a)).not.toContainText("인력");
      await expect(panel(a)).not.toContainText("Small Arms");
      await shot(a, "m2-3b-enemy-panel");
    }
    // The other side sees our division without our numbers, and none of our reserves.
    expect(await g<boolean>(b, "g.store.divisions.filter(d => d.faction === 1).every(d => d.manpower === 0 && d.equipment.length === 0)")).toBe(true);
    expect(await g<number>(b, "g.store.reserves.manpower")).toBe(68_760);

    // 4. Stop the attack and let a day pass: the division gets men and equipment from the pool.
    await zoomTo(a, [await at(attacker)], 0);
    await clickCounter(a, attacker);
    await rightClickProvince(a, await at(attacker));
    const pool = await g<number>(a, "g.store.reserves.manpower");
    const before = await g<number>(a, `g.store.division(${attacker}).manpower`);
    const day = Math.floor(hurt.tick / 24 + 1) * 24;
    await setPaused(a, false);
    await a.waitForFunction((t) => (window as any).sandtable.store.tick >= t, day, { timeout: 60_000 });
    await setPaused(a, true);
    await settled(b, true);
    const after = await g<number>(a, `g.store.division(${attacker}).manpower`);
    expect(after).toBeGreaterThan(before);
    expect(await g<number>(a, "g.store.reserves.manpower")).toBeLessThan(pool);
    await zoomTo(a, [await at(attacker)], 0);
    await clickCounter(a, attacker);
    await expect(row(a, "인력")).toContainText(`${after.toLocaleString("ko-KR")} / 12,000`);
    await shot(a, "m2-4-refilled-next-day");
  });
});

test.describe.serial("an empty stockpile", () => {
  test.use({ baseURL: "http://127.0.0.1:8096" });

  test("the armour attacks again and again on the sample map until no tanks are left; then it refills its men but not its strength", async ({ context }) => {
    const a = await context.newPage();
    const b = await context.newPage();
    await joinAs(a, "alice", "azure");
    await joinAs(b, "bob", "crimson");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await a.locator(".speed", { hasText: "5" }).click();
    const armor = await named(a, "1st Armored");
    const tanks = await g<number>(a, `g.store.static.equipment.findIndex(e => e.key === "tanks")`);
    await expect(a.locator(".reserves")).toContainText("Tanks40");

    // Whenever it stands still with some organization back, send it at the nearest enemy in sight.
    const status = () =>
      g<{ tanks: number; own: number; idle: boolean; ready: boolean; target: number | null; tick: number }>(
        a,
        `(() => {
          const s = g.store, d = s.division(${armor});
          const enemies = s.divisions.filter(e => !e.own && !e.retreating);
          const dist = (p) => Math.hypot(s.static.provinces[p].x - s.static.provinces[d.province].x, s.static.provinces[p].y - s.static.provinces[d.province].y);
          enemies.sort((x, y) => dist(x.province) - dist(y.province));
          return { tanks: s.reserves.stockpile[${tanks}], own: d.equipment[${tanks}], idle: d.path.length === 0,
                   ready: d.org >= 400, target: enemies.length ? enemies[0].province : null, tick: s.tick };
        })()`,
      );
    // Until the store is empty and the division has lost some tanks since.
    let now = await status();
    while (now.tanks > 0 || now.own > 195) {
      expect(now.tick, "the stockpile of tanks did not run out").toBeLessThan(24 * 30);
      if (now.idle && now.ready && now.target !== null) {
        await clickCounter(a, armor);
        await rightClickProvince(a, now.target);
      }
      await a.waitForTimeout(200);
      now = await status();
    }
    // No tanks left in store. Stop, and let the days refill what can be refilled.
    await setPaused(a, true);
    await clickCounter(a, armor);
    await rightClickProvince(a, await g<number>(a, `g.store.division(${armor}).province`));
    await setPaused(a, false);
    await a.waitForFunction(
      (id) => (window as any).sandtable.store.division(id).manpower === 10_800,
      armor,
      { timeout: 120_000 },
    );
    await setPaused(a, true);
    const d = await g<{ strength: number; tanks: number }>(
      a,
      `({ strength: g.store.division(${armor}).strength, tanks: g.store.division(${armor}).equipment[${tanks}] })`,
    );
    expect(d.tanks).toBeLessThan(200);
    expect(d.strength).toBeLessThan(6000);
    await clickCounter(a, armor);
    await expect(row(a, "인력")).toContainText("10,800 / 10,800");
    await expect(row(a, "Tanks")).toContainText(`${d.tanks} / 200`);
    await expect(row(a, "병력")).toContainText(`${d.strength.toLocaleString("ko-KR")} / 6,000`);
    await expect(a.locator(".reserves")).toContainText("Tanks0");
    await shot(a, "m2-6-no-tanks-left");
  });
});
