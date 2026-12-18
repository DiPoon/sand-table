// The flow of products in the browser (docs/economy.md), the scenes of issue
// #37: two tabs on the lifeline map, where each side lives off one railway. Stocks
// grow and show on the economy map; a long attack drains the hub on the front
// and the railway fills up; a battle on the railway sends the products round;
// a battle at a hub freezes it, and it changes hands with its stock; a
// division cut off recovers nothing and loses nothing; and the panel says why
// a division does not recover. Screenshots go to test-results/screens.

import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { Shortage } from "../src/gen/sandtable/v1/sandtable_pb";
import type { Game } from "../src/ui/game";

declare global {
  interface Window {
    sandtable: Game;
  }
}

async function joinAs(page: Page, name: string, faction: string) {
  await page.goto("/");
  const button = page.locator(`.faction[data-key="${faction}"]`);
  await expect(button).toBeEnabled();
  await page.getByLabel("이름").fill(name);
  await button.click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => window.sandtable?.store.joined);
}

async function settled(page: Page, paused: boolean) {
  await page.waitForFunction((v) => {
    const { store, drawn } = window.sandtable;
    return store.status?.paused === v && (!v || (store.tick === store.status.tick && drawn));
  }, paused);
}

async function setPaused(page: Page, paused: boolean, other?: Page) {
  if ((await page.evaluate(() => window.sandtable.store.status!.paused)) !== paused) await page.keyboard.press("Space");
  await settled(page, paused);
  if (other) await settled(other, paused);
}

/** Lets the match run until the condition holds in the page, then pauses it. */
async function runUntil(page: Page, other: Page, what: string, condition: string, ticks = 400) {
  const limit = (await page.evaluate(() => window.sandtable.store.tick)) + ticks;
  const done = `(() => { const s = window.sandtable.store; const at = (k) => s.provinces[s.static.provinces.findIndex((p) => p.key === k)];
    const rail = (a, b) => { const id = (k) => s.static.provinces.findIndex((p) => p.key === k); return s.rails.find((r) => r.a === id(a) && r.b === id(b)); };
    const named = (n) => s.divisions.find((d) => d.name === n);
    return (${condition}); })()`;
  await setPaused(page, false);
  await page.waitForFunction(`${done} || window.sandtable.store.tick > ${limit}`, undefined, { timeout: 90_000 });
  await setPaused(page, true, other);
  expect(await page.evaluate(() => window.sandtable.store.tick), `${what}: did not happen in ${ticks} ticks`).toBeLessThanOrEqual(limit);
}

const provinceId = (page: Page, key: string) =>
  page.evaluate((key) => window.sandtable.store.static!.provinces.findIndex((p) => p.key === key), key);

/**
 * Sends divisions of the player, by name, to a province: each a click on its
 * counter and a right click. One hidden behind the "+N" of a crowded province
 * has no counter, and is picked as its panel's list would.
 */
async function send(page: Page, names: string[], to: string) {
  const target = await provinceId(page, to);
  for (const name of names) {
    await page.keyboard.press("Escape");
    await page.waitForFunction(() => window.sandtable.drawn);
    const counter = await page.evaluate((name) => {
      const g = window.sandtable;
      return g.counterOf(g.store.divisions.find((d) => d.own && d.name === name)!.id);
    }, name);
    if (counter) await page.mouse.click(counter.x, counter.y);
    else await select(page, name);
    await expect(page.locator(".panel h2")).toHaveText(name);
    const at = (await page.evaluate((p) => window.sandtable.screenOf(p), target))!;
    await page.mouse.click(at.x, at.y, { button: "right" });
  }
  await page.keyboard.press("Escape");
}

/** Opens the panel of a province by a click on a spot of it that no counter covers. */
async function openProvince(page: Page, key: string) {
  await page.keyboard.press("Escape");
  const spot = await page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const cell = g.geometry!.spacing[id] * g.cam.scale;
    for (const [dx, dy] of [[0, -0.42], [0.42, 0.42], [-0.42, 0.42], [0.42, -0.42], [-0.42, -0.42]]) {
      const at = { x: s.x + dx * cell, y: s.y + dy * cell };
      const hit = g.probe(at.x, at.y);
      if (hit.province === id && !hit.hit) return at;
    }
    throw new Error("no free spot");
  }, await provinceId(page, key));
  await page.mouse.click(spot.x, spot.y);
}

async function shot(page: Page, name: string) {
  await page.mouse.move(5, 5); // no hover
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/economy-${name}.png` });
}

const row = (page: Page, label: string) =>
  page.locator(".panel dt", { hasText: new RegExp(`^${label}$`) }).locator("+ dd");

const economyMode = (page: Page) => page.locator('.mapmodes button[data-mode="economy"]').click();

/** Every text the map draws in one frame. */
const drawnTexts = (page: Page) =>
  page.evaluate(() => {
    const g = window.sandtable as any;
    g.renderer.ordersOf = []; // what is kept is written again
    g.renderer.stamps.clear();
    const proto = CanvasRenderingContext2D.prototype;
    const { fillText } = proto;
    const texts: string[] = [];
    proto.fillText = function (this: CanvasRenderingContext2D, text: string, x: number, y: number) {
      texts.push(text);
      fillText.call(this, text, x, y);
    };
    try {
      g.renderer.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      proto.fillText = fillText;
    }
    return texts;
  });

/** How many of the points along a railway, away from its ends, show a colour on the map. */
const railShows = (page: Page, from: string, to: string, color: [number, number, number]) =>
  page.evaluate(([from, to, color]) => {
    const g = window.sandtable as any;
    g.renderer.draw(g.store, g.cam, g.hl, performance.now());
    const site = (key: string) => g.cam.toScreen(g.geometry.sites[g.store.static.provinces.findIndex((p: { key: string }) => p.key === key)]);
    const [a, z] = [site(from), site(to)];
    let shown = 0;
    for (let k = 0; k <= 40; k++) {
      const t = 0.2 + (0.6 * k) / 40;
      const at = [a.x + (z.x - a.x) * t, a.y + (z.y - a.y) * t].map((v) => Math.round(v * g.renderer.dpr));
      // A railway is two pixels wide, and its middle can fall between them.
      const near = g.renderer.ctx.getImageData(at[0] - 1, at[1] - 1, 3, 3).data as Uint8ClampedArray;
      const match = (k: number) => color.every((c, i) => Math.abs(c - near[4 * k + i]) < 24);
      if ([0, 1, 2, 3, 4, 5, 6, 7, 8].some(match)) shown++;
    }
    return shown;
  }, [from, to, color] as const);

/** The hubs the map frames as stopped by a battle: the keys of the provinces around those frames. */
const stoppedHubs = (page: Page) =>
  page.evaluate(() => {
    const g = window.sandtable as any;
    const proto = CanvasRenderingContext2D.prototype;
    const { strokeRect } = proto;
    const keys: string[] = [];
    proto.strokeRect = function (this: CanvasRenderingContext2D, x: number, y: number, w: number, h: number) {
      if (this.strokeStyle === "#a3262b") keys.push(g.store.static.provinces[g.geometry.find(g.cam.toWorld({ x: x + w / 2, y }))].key);
      strokeRect.call(this, x, y, w, h);
    };
    try {
      g.renderer.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      proto.strokeRect = strokeRect;
    }
    return keys;
  });

const FULL: [number, number, number] = [0xe2, 0x57, 0x1e];
const CARRYING: [number, number, number] = [0x2b, 0x6b, 0x4c];
const CUT: [number, number, number] = [0xa3, 0x26, 0x2b];

const stockOf = (page: Page, key: string) =>
  page.evaluate((key) => {
    const s = window.sandtable.store;
    return s.provinces[s.static!.provinces.findIndex((p) => p.key === key)].own?.stock;
  }, key);

/** Two players in a fresh match, paused soon after the start, both looking at the economy map. */
async function start(context: BrowserContext) {
  const a = await context.newPage();
  const b = await context.newPage();
  await joinAs(a, "alice", "azure");
  await joinAs(b, "bob", "crimson");
  await a.locator(".lobby button.primary").click();
  for (const page of [a, b]) await expect(page.locator(".lobby")).toBeHidden();
  await setPaused(a, true, b);
  for (const page of [a, b]) await economyMode(page);
  await a.locator(".speed", { hasText: "5" }).click();
  return { a, b };
}

/** Selects a division by name, wherever it stands. */
async function select(page: Page, name: string) {
  await page.evaluate((name) => {
    const g = window.sandtable;
    g.selectOnly(g.store.divisions.find((d) => d.own && d.name === name)!.id);
  }, name);
  await expect(page.locator(".panel h2")).toHaveText(name);
}

const later = async (page: Page, ticks: number) => `s.tick >= ${await page.evaluate((n) => window.sandtable.store.tick + n, ticks)}`;

/**
 * A division of the player that the server gives this reason, by name. The
 * match runs on for a few ticks before a pause takes hold, and the reason can
 * pass in them: then it runs on until it comes back.
 */
async function shortBy(page: Page, other: Page, why: Shortage): Promise<string> {
  const find = () => page.evaluate((why) => window.sandtable.store.divisions.find((d) => d.own && d.shortage === why)?.name, why);
  for (let k = 0; k < 10; k++) {
    const name = await find();
    if (name) return name;
    await runUntil(page, other, "the reason again", `s.divisions.some((d) => d.own && d.shortage === ${why})`);
  }
  throw new Error(`no division stays short for reason ${why}`);
}

test.use({ viewport: { width: 1280, height: 760 } });

test.describe("stocks and railways", () => {
  test.use({ baseURL: "http://127.0.0.1:8095" });

  test("products gather and show on the map; a long attack drains the front and fills the railway", async ({ context }) => {
    const { a, b } = await start(context);

    await test.step("a division's panel shows its type and how well a hub supplies it", async () => {
      for (const [name, type, stats, strength, org] of [
        ["1st Infantry", "Infantry", "공격 60 · 방어 20% · 속도 4km/시", "10,000 / 10,000", "1,000 / 1,000"],
        ["1st Breakthrough", "Breakthrough", "공격 130 · 방어 5% · 속도 3km/시", "8,000 / 8,000", "500 / 500"],
        ["1st Armored", "Armored", "공격 110 · 방어 10% · 속도 8km/시", "6,000 / 6,000", "800 / 800"],
      ]) {
        await select(a, name);
        await expect(row(a, "유형")).toHaveText(type);
        await expect(row(a, "능력")).toHaveText(stats);
        await expect(row(a, "병력")).toContainText(strength);
        await expect(row(a, "조직력")).toContainText(org);
        await expect(row(a, "분배 효율")).toHaveText("100%");
        await expect(a.locator(".panel .shortage")).toHaveCount(0);
      }
    });

    await test.step("products gather at the nearest hub, and the map shows how full it is", async () => {
      const held = () => a.evaluate(() => window.sandtable.store.stockpile());
      const before = await held();
      const from = await a.evaluate(() => window.sandtable.store.tick);
      await runUntil(a, b, "ten ticks", await later(a, 10));
      const after = await held();
      const ticks = (await a.evaluate(() => window.sandtable.store.tick)) - from;
      expect(after.stock - before.stock).toBeCloseTo(40 * ticks, 1); // the factories of c01 and b01, and nobody spends
      expect(after.storage).toBe(12_000);
      await expect(a.locator(".topbar .stockpile")).toContainText("/ 12,000");
      await expect(a.locator(".topbar .gathered")).toContainText("+40/시간");
      await openProvince(a, "c01");
      await expect(row(a, "생산 시설")).toHaveText("레벨 10 · 시간당 20");
      await expect(row(a, "보급 허브")).toHaveText("레벨 5");
      await expect(row(a, "재고")).toContainText("/ 10,000");
      const texts = await drawnTexts(a);
      expect(texts).toContain(await a.locator(".panel .stock").locator("xpath=preceding-sibling::*").textContent());
      expect(texts.filter((text) => /\/ 2,000$/.test(text))).toHaveLength(1); // b07, and nothing of the other side's
      expect(texts).toContain("10"); // the level of the factories
      expect(await railShows(a, "c02", "c03", CARRYING)).toBeGreaterThan(20);
      await shot(a, "1-stocks");
      // The other side sees that the hub is there, and nothing of what it holds.
      expect(await stockOf(b, "c01")).toBeUndefined();
      await openProvince(b, "c01");
      await expect(row(b, "보급 허브")).toHaveText("레벨 5");
      await expect(row(b, "재고")).toHaveCount(0);
    });

    await test.step("a long attack drains the hub on the front; the railway is full and named as the reason", async () => {
      await send(a, ["1st Infantry", "1st Breakthrough", "1st Armored"], "a08");
      await send(a, ["2nd Infantry", "3rd Infantry", "2nd Armored", "3rd Armored"], "b08");
      await runUntil(a, b, "the hub on the front runs dry",
        `at("b07").own.stock < 30 && s.railState(rail("c01", "c02")) === "full" && s.divisions.some((d) => d.own && d.shortage === ${Shortage.RAIL})`);
      await select(a, await shortBy(a, b, Shortage.RAIL));
      await expect(a.locator(".panel .status-line", { hasText: "철도 한도에 막힘" })).toHaveCount(1);
      // Red only once it is worn: a scratch heals by itself when products come again.
      const [strength, most] = await a.evaluate(() => {
        const g = window.sandtable;
        const d = g.store.division([...g.selected][0])!;
        return [d.strength, g.store.static!.unitTypes[d.type].maxStrength];
      });
      await expect(a.locator(".panel .shortage")).toHaveCount(strength < 0.9 * most ? 1 : 0);
      expect(await railShows(a, "c02", "c03", FULL)).toBeGreaterThan(20);
      await shot(a, "2-drained-front");
      await openProvince(a, "c02");
      await expect(row(a, "철도 → Dorrance")).toHaveText("30 / 30 · 한도까지 참");
      await shot(a, "2-full-railway");
    });
  });
});

test.describe("battles and products", () => {
  test.use({ baseURL: "http://127.0.0.1:8096" });

  test("a cut railway and its detour, a frozen and captured hub, an encirclement", async ({ context }) => {
    const { a, b } = await start(context);

    await test.step("an enemy on the railway cuts it, and the products go round", async () => {
      await send(b, ["11th Infantry"], "c07");
      await runUntil(a, b, "a fight in c07 with the detour in use",
        `at("c07").inBattle && s.railState(rail("c06", "c07")) === "cut" && Math.abs(rail("a03", "a04").flow) > 0 && rail("c05", "c06").flow === 0`);
      expect(await railShows(a, "c06", "c07", CUT)).toBeGreaterThan(3); // dashed
      // By the tick it stops at, the detour may carry all it can.
      const full = await a.evaluate(() => {
        const s = window.sandtable.store;
        const id = (key: string) => s.static!.provinces.findIndex((p) => p.key === key);
        return s.railState(s.rail(id("a03"), id("a04"))!) === "full";
      });
      expect(await railShows(a, "a03", "a04", full ? FULL : CARRYING)).toBeGreaterThan(20);
      await shot(a, "3-detour");
      await runUntil(a, b, "the fight in c07 ends",
        `!at("c07").inBattle && at("c07").own && Math.abs(rail("c05", "c06").flow) > 0 && rail("a03", "a04").flow === 0`);
      expect(await railShows(a, "c06", "c07", CUT)).toBe(0);
      await shot(a, "3-open-again");
    });

    await test.step("a battle at the hub freezes it; its stock goes to whoever takes it", async () => {
      await send(b, ["12th Infantry", "13th Infantry", "12th Armored"], "b07");
      await runUntil(a, b, "a battle at b07", `at("b07").inBattle && at("b07").own.load === 0 && s.divisions.some((d) => d.own && d.shortage === ${Shortage.SEVERED})`);
      const frozen = (await stockOf(a, "b07"))!;
      expect(frozen).toBeGreaterThan(0);
      await runUntil(a, b, "three more ticks of it", await later(a, 3));
      expect(await stockOf(a, "b07")).toBe(frozen);
      await openProvince(a, "b07");
      await expect(a.locator(".panel")).toContainText("교전으로 멈춤 · 재고는 그대로 남음");
      expect(await stoppedHubs(a)).toEqual(["b07"]);
      await shot(a, "4-frozen-hub");
      await select(a, await shortBy(a, b, Shortage.SEVERED));
      await expect(a.locator(".panel .shortage")).toContainText("교전 때문에 허브에서 오는 길이 끊김");
      // The defenders leave: the province and what is in it fall to the attackers.
      await send(a, ["2nd Infantry", "3rd Infantry"], "c07");
      await send(a, ["2nd Armored"], "c06");
      await send(a, ["1st Armored"], "a05");
      await runUntil(a, b, "crimson takes b07", `at("b07").controller === 2`);
      expect(await stockOf(a, "b07")).toBeUndefined();
      expect(await stockOf(b, "b07")).toBeGreaterThan(0);
      await openProvince(b, "b07");
      await expect(row(b, "재고")).toContainText("/ 2,000");
      await shot(b, "4-captured-hub");
    });

    await test.step("a division cut off recovers nothing and loses nothing", async () => {
      await send(b, ["12th Armored"], "b06");
      await runUntil(a, b, "crimson takes b06", `at("b06").controller === 2`);
      await send(b, ["12th Armored"], "a06");
      await runUntil(a, b, "a07 is cut off all round", `at("a06").controller === 2 && at("a07").controller === 1 && !at("a07").inBattle`);
      // One of the defenders that fell back to a07, still short of organization.
      const worn = await a.evaluate(() => {
        const s = window.sandtable.store;
        return s.divisions.find((d) => d.own && !d.retreating && s.static!.provinces[d.province].key === "a07" && d.org < s.static!.unitTypes[d.type].maxOrg)?.name;
      });
      expect(worn, "a worn division of azure is in a07").toBeTruthy();
      const look = () => a.evaluate((name) => {
        const d = window.sandtable.store.divisions.find((d) => d.name === name)!;
        return { strength: d.strength, org: d.org, supply: d.supply, shortage: d.shortage };
      }, worn!);
      const before = await look();
      expect(before).toMatchObject({ supply: 0, shortage: Shortage.NO_HUB });
      await runUntil(a, b, "twenty ticks", await later(a, 20));
      expect(await look()).toEqual(before);
      await select(a, worn!);
      await expect(a.locator(".panel .shortage")).toContainText("닿는 거리에 가동 중인 아군 허브가 없음");
      await expect(row(a, "분배 효율")).toHaveText("0%");
      // The map draws where supplies end: before a05 and c07, not inside the land they reach.
      const line = (from: string, to: string) => a.evaluate(([from, to]) => {
        const g = window.sandtable as any;
        g.renderer.draw(g.store, g.cam, g.hl, performance.now());
        const site = (key: string) => g.cam.toScreen(g.geometry.sites[g.store.static.provinces.findIndex((p: { key: string }) => p.key === key)]);
        const [p, q] = [site(from), site(to)];
        const dpr = g.renderer.dpr;
        const px = g.renderer.ctx.getImageData(Math.round(((p.x + q.x) / 2 - 2) * dpr), Math.round((p.y - 30) * dpr), 5, 60).data as Uint8ClampedArray;
        let shown = 0;
        for (let k = 0; k < px.length; k += 4) if (Math.abs(px[k] - 0x7b) + Math.abs(px[k + 1] - 0x1f) + Math.abs(px[k + 2] - 0xa2) < 40) shown++;
        return shown;
      }, [from, to]);
      expect(await line("c06", "c07")).toBeGreaterThan(20);
      expect(await line("c05", "c06")).toBe(0);
      await shot(a, "5-cut-off");
    });
  });
});
