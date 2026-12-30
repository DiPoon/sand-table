// Products in the browser (docs/economy.md), the scenes of issue #37 on the
// lifeline map, where each side lives off one railway: they pile up where they
// are made and the staff sends them to the hubs and on to the front, as much as
// the railway carries; an attack outruns the railways, and the hub behind it keeps
// what the last way is too narrow for; a battle on the railway
// sends them round; products get into a province where there is a battle but none
// leave it, and it changes hands with its stock; a division cut off recovers
// neither strength nor organization and loses nothing; and the panel says why a division goes without. Screenshots
// go to test-results/screens.

import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { Lack } from "../src/gen/sandtable/v1/staff_pb";
import { listOff, run } from "./army-match";
import { url } from "./ports";

async function joinAs(page: Page, name: string, faction: string) {
  await page.goto("/");
  const button = page.locator(`.faction[data-key="${faction}"]`);
  await expect(button).toBeEnabled();
  await page.getByLabel("이름").fill(name);
  await button.click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => window.sandtable?.store.joined);
  await listOff(page);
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
  const { ok } = await run(page, ticks, condition);
  await settled(other, true);
  expect(ok, `${what}: did not happen in ${ticks} ticks`).toBe(true);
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

const CUT: [number, number, number] = [0xa3, 0x26, 0x2b];
const CARRIES: [number, number, number] = [0x2b, 0x6b, 0x4c];
const FULL: [number, number, number] = [0xe2, 0x57, 0x1e];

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
  for (const page of [a, b]) {
    await economyMode(page);
    await page.locator(".works .fold").click(); // the rear lies under the list
  }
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
 * A division of the player that the staff gives this reason, by name. The
 * match runs on for a few ticks before a pause takes hold, and the reason can
 * pass in them: then it runs on until it comes back.
 */
async function shortBy(page: Page, other: Page, why: Lack): Promise<string> {
  const find = () => page.evaluate((why) => window.sandtable.store.divisions.find((d) => d.own && d.lack === why)?.name, why);
  for (let k = 0; k < 10; k++) {
    const name = await find();
    if (name) return name;
    await runUntil(page, other, "the reason again", `s.divisions.some((d) => d.own && d.lack === ${why})`);
  }
  throw new Error(`no division stays short for reason ${why}`);
}

test.use({ viewport: { width: 1280, height: 760 } });

test.describe("stocks and railways", () => {
  test.use({ baseURL: url(8095) });

  test("products gather and show on the map; an attack outruns the railways", async ({ context }) => {
    const { a, b } = await start(context);

    await test.step("a division's panel shows its type, and nothing is amiss", async () => {
      for (const [name, type, stats, strength, org] of [
        ["1st Infantry", "보병", "공격 60 · 방어 20% · 속도 4km/시", "10,000 / 10,000", "1,000 / 1,000"],
        ["1st Breakthrough", "돌파", "공격 130 · 방어 5% · 속도 3km/시", "8,000 / 8,000", "500 / 500"],
        ["1st Armored", "기갑", "공격 110 · 방어 10% · 속도 8km/시", "6,000 / 6,000", "800 / 800"],
      ]) {
        await select(a, name);
        await expect(row(a, "유형")).toHaveText(type);
        await expect(row(a, "능력")).toHaveText(stats);
        await expect(row(a, "병력")).toContainText(strength);
        await expect(row(a, "조직력")).toContainText(org);
        await expect(a.locator(".panel .shortage")).toHaveCount(0);
      }
    });

    await test.step("products pile up where they are made, the staff brings them to the hubs, and the map shows how full those are", async () => {
      const held = () => a.evaluate(() => window.sandtable.store.provinces.reduce((n, p) => n + (p.own?.stock ?? 0), 0));
      const before = await held();
      const front = (await stockOf(a, "b07"))!;
      const from = await a.evaluate(() => window.sandtable.store.tick);
      await runUntil(a, b, "ten ticks", await later(a, 10));
      const after = await held();
      const ticks = (await a.evaluate(() => window.sandtable.store.tick)) - from;
      expect(after - before).toBeCloseTo(40 * ticks, 1); // the factories of c01 and b01, and nobody spends: nothing is lost on the way
      expect(await a.evaluate(() => window.sandtable.store.sends.some((x) => x.moved > 0))).toBe(true);
      expect(await stockOf(a, "b07"), "the front is being stocked").toBeGreaterThan(front);
      await expect(a.locator(".topbar .stockpile")).toHaveAttribute("title", /\/ 12,000, /); // what the hubs hold
      await expect(a.locator(".topbar .stockpile .value")).toHaveText(Math.floor(after + 1e-6).toLocaleString("ko-KR"));
      await expect(a.locator(".topbar .made")).toContainText("+40 / 40");
      await openProvince(a, "c01");
      await expect(row(a, "생산 시설")).toHaveText("레벨 10 · 시간당 20");
      await expect(row(a, "보급 허브")).toHaveText("레벨 5");
      await expect(row(a, "재고")).toContainText("/ 10,000");
      const texts = await drawnTexts(a);
      expect(texts).toContain(await a.locator(".panel .stock").locator("xpath=preceding-sibling::*").textContent());
      expect(texts.filter((text) => /\/ 2,000$/.test(text))).toHaveLength(1); // b07, and nothing of the other side's
      expect(texts).toContain("10"); // the level of the factories
      await shot(a, "1-stocks");
      // The front is being filled, and the railway carries all it can now, though not for a day:
      // the number is orange, and the line is green. (While c01 is open, the way of what leaves it lies on top.)
      await openProvince(a, "c02");
      expect(await railShows(a, "c02", "c03", CARRIES)).toBeGreaterThan(12); // an arrow and the amount lie over the rest
      const load = row(a, "철도 → Dorrance");
      await expect(load).toHaveText("60 / 60 · 한도까지 참");
      // Beside a name too long for its line, what went along stays on one line, here and on the other ways.
      const lines = await load.evaluate((dd) => {
        const count = (e: Element) => {
          const text = document.createRange();
          text.selectNodeContents(e);
          return new Set([...text.getClientRects()].map((r) => Math.round(r.top))).size;
        };
        const name = dd.previousElementSibling!;
        const before = name.textContent;
        name.textContent = "철도 → 상트페테르부르크 북쪽";
        dd.textContent = "300 / 300 · 한도까지 참";
        const seen = [count(name), Math.max(...[...dd.closest("dl")!.querySelectorAll(".way dd")].map(count))];
        name.textContent = before;
        dd.textContent = "60 / 60 · 한도까지 참";
        return seen;
      });
      expect(lines[0]).toBeGreaterThan(1);
      expect(lines[1]).toBe(1);
      await shot(a, "1-full-railway");
      // Once it was full for a day the line is orange too. (That it counts so is for store.test.ts: here the front is full before.)
      await a.evaluate(() => {
        const s = window.sandtable.store;
        const id = (key: string) => s.static!.provinces.findIndex((p) => p.key === key);
        s.rail(id("c02"), id("c03"))!.day = { state: "full", way: 1 };
      });
      expect(await railShows(a, "c02", "c03", FULL)).toBeGreaterThan(12);
      expect(await railShows(a, "c02", "c03", CARRIES)).toBe(0);
      // The other side sees that the hub is there, and nothing of what it holds.
      expect(await stockOf(b, "c01")).toBeUndefined();
      await openProvince(b, "c01");
      await expect(row(b, "보급 허브")).toHaveText("레벨 5");
      await expect(row(b, "재고")).toHaveCount(0);
    });

    await test.step("the attack goes on past the railways: the last way is too narrow, and named as the reason", async () => {
      await send(a, ["1st Infantry", "1st Breakthrough", "1st Armored"], "a08");
      await send(a, ["2nd Infantry", "3rd Infantry", "2nd Armored", "3rd Armored"], "b08");
      await runUntil(a, b, "the divisions in the land they took go short",
        `at("b08").controller === s.factionId && at("b08").own.stock < 100 && s.divisions.some((d) => d.own && d.lack === ${Lack.NARROW})`);
      // It is not that there is nothing: the hub one province behind them has some, though the battle has taken most of it.
      expect(await stockOf(a, "b07")).toBeGreaterThan(0);
      await select(a, await shortBy(a, b, Lack.NARROW));
      await expect(a.locator(".panel .status-line", { hasText: "구간이 좁음" })).toHaveCount(1);
      // Red only once it is worn: a scratch heals by itself when products come again.
      const [strength, most] = await a.evaluate(() => {
        const g = window.sandtable;
        const d = g.store.division([...g.selected][0])!;
        return [d.strength, g.store.static!.unitTypes[d.type].maxStrength];
      });
      await expect(a.locator(".panel .shortage")).toHaveCount(strength < 0.9 * most ? 1 : 0);
      await shot(a, "2-past-the-railways");
    });
  });
});

test.describe("battles and products", () => {
  test.use({ baseURL: url(8096) });

  test("a cut railway and its detour, a hub in a battle, taken, an encirclement", async ({ context }) => {
    const { a, b } = await start(context);

    await test.step("a battle on the railway lets nothing through, and the products go round", async () => {
      await send(b, ["11th Infantry"], "c07");
      // Whatever way the staff takes, it does not lead through the battle.
      const [hub, shut] = [await provinceId(a, "b07"), await provinceId(a, "c07")];
      const round = `s.sends.some((x) => x.moved > 0 && x.path.at(-1) === ${hub} && x.path.length > 2 && !x.path.includes(${shut}))`;
      // One division holds c07 for a few ticks: at the last speed all of them can go by before the pause.
      await a.locator(".speed", { hasText: "3" }).click();
      await runUntil(a, b, "a fight in c07, and products for b07 going round it",
        `at("c07").inBattle && s.railState(rail("b07", "c07")) !== "cut" && ${round}`);
      expect(await a.evaluate((shut) => window.sandtable.store.sends.filter((x) => x.moved > 0 && x.path.slice(0, -1).includes(shut)).length, shut)).toBe(0);
      expect(await railShows(a, "b07", "c07", CUT)).toBeLessThan(4); // not dashed: what is needed there still gets in. The marks of the battle are red too
      await openProvince(a, "c07");
      await expect(row(a, "철도 → Underhay")).not.toContainText("끊김");
      await shot(a, "3-detour");
      await a.locator(".speed", { hasText: "5" }).click();
      await runUntil(a, b, "the fight in c07 ends",
        `!at("c07").inBattle && at("c07").own && Math.abs(rail("c06", "c07").flow) > 0`);
      expect(await railShows(a, "b07", "c07", CUT)).toBe(0);
      await shot(a, "3-open-again");
    });

    await test.step("products get into a hub in a battle but do not leave it; its stock goes to whoever takes it", async () => {
      await send(b, ["12th Infantry", "13th Infantry", "12th Armored"], "b07");
      await a.locator(".speed", { hasText: "3" }).click(); // so that it is not over before the pause
      await runUntil(a, b, "a battle at b07", `at("b07").inBattle`);
      await runUntil(a, b, "three more ticks of it", await later(a, 3));
      expect(await a.evaluate((hub) => window.sandtable.store.sends.filter((x) => x.moved > 0 && x.path.slice(0, -1).includes(hub)).length, await provinceId(a, "b07"))).toBe(0);
      await openProvince(a, "b07");
      await expect(a.locator(".panel")).toContainText("교전 중 · 들어오기는 하지만 나가지 못함");
      expect(await stoppedHubs(a)).toEqual(["b07"]);
      await shot(a, "4-hub-in-battle");
      // The defenders leave: the province and what is in it fall to the attackers. Worn as they are, they use it up in the next tick:
      // the ticks are slow enough here for the pause to come before that one.
      await a.locator(".speed", { hasText: "2" }).click();
      await send(a, ["2nd Infantry", "3rd Infantry"], "c07");
      await send(a, ["2nd Armored"], "c06");
      await send(a, ["1st Armored"], "a05");
      await runUntil(a, b, "crimson takes b07", `at("b07").controller === 2`);
      expect(await railShows(a, "b07", "c07", CUT)).toBeGreaterThan(3); // dashed
      expect(await stockOf(a, "b07")).toBeUndefined();
      expect(await stockOf(b, "b07")).toBeGreaterThan(0);
      await openProvince(b, "b07");
      await expect(row(b, "재고")).toContainText("/ 2,000");
      await shot(b, "4-captured-hub");
      await a.locator(".speed", { hasText: "5" }).click();
    });

    await test.step("a division cut off recovers nothing and loses nothing", async () => {
      await send(b, ["12th Armored"], "b06");
      await runUntil(a, b, "crimson takes b06", `at("b06").controller === 2`);
      await send(b, ["12th Armored"], "a06");
      await runUntil(a, b, "a07 is cut off all round", `at("a06").controller === 2 && at("a07").controller === 1 && !at("a07").inBattle`);
      // One of those in it tries to break out, is beaten, and falls back worn: nothing but a way gives it back what it was.
      const inside = `s.divisions.filter((d) => d.own && !d.retreating && !d.path.length && d.province === s.static.provinces.findIndex((p) => p.key === "a07"))`;
      const look = (name?: string) => a.evaluate(([inside, name]) => {
        const held = new Function("s", `return ${inside};`)(window.sandtable.store) as { name: string; strength: number; org: number; lack: number }[];
        const d = name ? held.find((d) => d.name === name) : held[0];
        return d && { name: d.name, strength: d.strength, org: d.org, lack: d.lack };
      }, [inside, name] as const);
      await runUntil(a, b, "a division of azure stands in a07", `${inside}.length > 0`);
      const worn = (await look())!.name;
      // It hears of it before it is worn, and so does its corps.
      await select(a, worn);
      await expect(a.locator(".panel .shortage")).toContainText("보급 끊김");
      await expect(a.locator(".army[data-army] .army-cut")).toHaveText(/^! [1-9]$/);
      await shot(a, "5-cut-off-whole");
      await send(a, [worn], "b07");
      await runUntil(a, b, "it is beaten back", `${inside}.some((d) => d.name === ${JSON.stringify(worn)} && d.org < 0.5 * s.static.unitTypes[d.type].maxOrg) && !at("b07").inBattle`);
      const before = (await look(worn))!;
      await runUntil(a, b, "twenty ticks", await later(a, 20));
      const after = (await look(worn))!;
      expect(after).toMatchObject({ org: before.org, lack: Lack.CUT });
      expect(after.strength).toBeGreaterThanOrEqual(before.strength); // from what is left in a07
      await select(a, worn);
      await expect(a.locator(".panel .shortage")).toContainText("보급 끊김");
      await shot(a, "5-cut-off");
    });
  });
});
