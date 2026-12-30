// Fleets (docs/operations.md section 5.8), on the map of Europe as Great Britain: warships that lie together begin in one,
// a card, a key and a right click order it as a whole, warships change fleets by key, list and hand, and all of it is there
// again after a reload.

import { expect, type Page, test } from "@playwright/test";
import { advance, join, pause, redrawn, run, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8154), viewport: { width: 1280, height: 800 } });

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
    // The pointer on the button shows what it would keep from there.
    await button.hover();
    await expect(page.locator(".hint")).toContainText("여기서 지키면 밝은 바다까지 나섭니다");
    const would = await lit();
    await shot(page, "aim");
    await page.mouse.move(640, 300);
    expect(await lit()).toBe(0);
    await expect(page.locator(".panel .watch-facts")).toBeEmpty();
    await page.keyboard.press("v");
    await expect(card(page, "8함대")).toContainText("지키는 중");
    await expect(button).toContainText("지키기 그만");
    await expect(page.locator(".panel .watch-facts")).toContainText("지난 하루");
    expect(await lit()).toBe(would);
    expect(would).toBeGreaterThan(20);
    await look(page, (await watch())!.home);
    await shot(page, "watch");
    const p = await look(page, beyond);
    await page.mouse.click(p.x, p.y, { button: "right" });
    await expect.poll(async () => (await watch())?.home).toBe(beyond);
    await button.click();
    await expect.poll(watch).toBeUndefined();
    await expect(card(page, "8함대")).not.toContainText("지키는 중");
    // The pointer is still on the button, which shows what it would keep again.
    await page.mouse.move(640, 300);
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
    await advance(page, 1); // no more: it would be there already
    await expect(page.locator(".toast", { hasText: "더 세서 8함대가 나서지 않습니다" })).toBeVisible();
    // Of one of its warships alone there is nothing to ask.
    await page.locator(".roster-list li[data-division]").first().click();
    await expect(button).toBeHidden();
    // Called off alone it ends the watch of them all, and the page says so.
    await page.keyboard.press("x");
    await expect(page.locator(".toast", { hasText: "8함대가 바닷길 지키기를 그만둡니다" })).toBeVisible();
    await expect.poll(watch).toBeUndefined();
    await page.keyboard.press("Escape");
    await page.keyboard.press("Shift+Digit8");
    // Its order to sail went too, so all of them are sent again.
    const back = await look(page, beyond);
    await page.mouse.click(back.x, back.y, { button: "right" });
    await page.keyboard.press("v");
    await expect.poll(async () => (await watch())?.home).toBe(beyond);
  });

  await test.step("all of it is there after a reload", async () => {
    const before = await fleets(page);
    await advance(page);
    await page.reload();
    await settled(page);
    expect(await fleets(page)).toEqual(before);
    await expect(card(page, "8함대")).toContainText("지키러 가는 중");
    expect((await watch())?.home).toBe(beyond);
  });

  await test.step("a card says how much organization the fleet has, and how many are too worn to strike", async () => {
    const bar = card(page, "8함대").locator(".army-org");
    /** Gives the first of the fleet so much organization, in thousandths, in the view of the page: the match is paused. */
    const wear = (org: number) => page.evaluate((org) => {
      const g = window.sandtable;
      const ships = g.store.fleets.find((f) => f.number === 8)!.ships.map((id) => g.store.division(id)!);
      const most = g.store.static!.unitTypes[ships[0].type].maxOrg;
      for (const [i, d] of ships.entries()) d.org = i ? most : (most * org) / 1000;
      g["updateArmies"]();
      return Math.floor((100 * (ships.length - 1) + org / 10) / ships.length);
    }, org);
    for (const [org, weary] of [[1000, false], [250, false], [249, true]] as const) {
      const percent = await wear(org);
      // Wherever the pointer is on the card: the bar alone is three pixels high.
      await expect(bar).not.toHaveAttribute("title");
      await expect(card(page, "8함대")).toHaveAttribute("title", new RegExp(`^함대의 조직력 ${percent}%${weary ? " · 1척은 .*치지 못함" : "\\n"}`));
      const [is, whole] = await bar.evaluate((e) => [e.firstElementChild!, e].map((b) => b.getBoundingClientRect().width));
      expect(Math.abs(is / whole - percent / 100)).toBeLessThan(0.02);
      await expect(card(page, "8함대").locator(".army-weary")).toHaveText(weary ? ["1척 지침"] : []);
    }
    await shot(page, "worn");
    await wear(1000);
  });

  await test.step("beside the tools of a corps every fleet can be reached, though the window is narrow", async () => {
    const ids = await page.evaluate(() => {
      const { store } = window.sandtable;
      return store.divisions.filter((d) => d.own && store.isShip(d)).map((d) => d.id).slice(0, 8);
    });
    expect(ids).toHaveLength(8);
    for (const [i, id] of ids.entries()) {
      await page.keyboard.press("Escape");
      await page.evaluate((id) => window.sandtable.selectOnly(id), id);
      await page.keyboard.press(`Control+${i + 1}`);
      await expect.poll(async () => (await fleets(page)).some(([n, ...of]) => n === i + 1 && of.includes(id))).toBe(true);
    }
    await page.keyboard.press("Escape");
    await page.keyboard.press("1");
    await expect(page.locator(".corps-tools")).toBeVisible();
    await redrawn(page);
    await shot(page, "beside-corps");
    // Of one that is worn out nothing is left of the bar, and still it is red; and what is most urgent is not cut off. In the
    // view of the page, as the match is paused: the second fleet has no organization, the third retreats, the fourth has
    // three ships and one of them is weary.
    await page.evaluate((ids) => {
      const g = window.sandtable;
      const [ruin, flees, worn, ...fresh] = ids.slice(1).map((id) => g.store.division(id)!);
      ruin.org = worn.org = flees.org = 0;
      flees.retreating = true;
      const fleet = (n: number) => g.store.fleets.find((f) => f.number === n)!;
      Object.assign(window, { was: fleet(4).ships });
      fleet(4).ships = [worn.id, fresh[0].id, fresh[1].id];
      g["updateArmies"]();
    }, ids);
    const cards = await page.locator(".army.fleet:visible").evaluateAll((all) => all.map((e) => {
      const { right } = e.getBoundingClientRect();
      const words = [...e.querySelectorAll(".army-line span")];
      const [r, g, b] = getComputedStyle(e).borderLeftColor.match(/\d+/g)!.map(Number);
      return { name: e.querySelector(".army-name")!.lastChild!.textContent, words: words.map((w) => w.textContent), red: r > 2 * g && r > 2 * b, cut: words.some((w) => w.getBoundingClientRect().right > right - 1) };
    }));
    await shot(page, "worn-beside-corps");
    const find = (n: number) => cards.find((c) => c.name === `${n}함대`);
    expect(find(1)).toMatchObject({ red: false, cut: false });
    expect(find(2)).toEqual({ name: "2함대", words: ["지침"], red: true, cut: false });
    expect(find(3)).toEqual({ name: "3함대", words: ["후퇴 중"], red: true, cut: false });
    expect(find(4)).toEqual({ name: "4함대", words: ["1/3척 지침"], red: true, cut: false });
    const ground = await card(page, "2함대").locator(".army-org").evaluate((e) => [e.getBoundingClientRect().height, getComputedStyle(e).backgroundColor]);
    expect(ground[0]).toBeGreaterThan(2);
    expect(ground[1]).not.toBe("rgba(0, 0, 0, 0)");
    await page.evaluate(() => {
      const g = window.sandtable;
      g.store.fleets.find((f) => f.number === 4)!.ships = (window as unknown as { was: number[] }).was;
      g["updateArmies"]();
    });
    // In sight as far as the last of its edges.
    const covered = await page.locator(".army.fleet:visible").evaluateAll((all) => all.flatMap((e) => {
      const { left, right, top, bottom } = e.getBoundingClientRect();
      const seen = [[left + 6, top + 6], [right - 3, bottom - 6]].every(([x, y]) => e.contains(document.elementFromPoint(x, y)));
      return seen ? [] : [e.textContent];
    }));
    expect(covered).toEqual([]);
    await card(page, "7함대").click();
    expect(await selected(page)).toEqual((await fleets(page)).find(([n]) => n === 7)!.slice(1).sort((a, b) => a - b));
  });

  await test.step("one press keeps supplies from a land with two ports, and one opens both", async () => {
    await page.keyboard.press("Escape");
    const [alexandria, beside] = await page.evaluate(() => ["알렉산드리아", "텔아비브"].map((name) => window.sandtable.store.static!.provinces.find((p) => p.name === name)!.id));
    const closed = () => page.evaluate((ports) => {
      const { store } = window.sandtable;
      const st = store.static!;
      return ports.map((port) => st.lanes[port].filter((p) => st.isSea(p)).every((p) => store.supply.forbidden.includes(p)));
    }, [alexandria, beside]);
    const at = await look(page, alexandria);
    await page.mouse.click(at.x, at.y);
    const lanes = page.locator(".panel .port-lanes");
    const ask = page.locator(".confirm");
    await lanes.click();
    await expect(ask).toContainText("이 땅으로 가는 보급은 이제 텔아비브(으)로 갑니다");
    await shot(page, "close-land");
    await ask.getByRole("button", { name: "그만두기" }).click();
    expect(await closed()).toEqual([false, false]);
    await lanes.click();
    await ask.getByRole("button", { name: "이 항구만" }).click();
    await expect.poll(closed).toEqual([true, false]);
    const note = page.locator(".panel .port-shut");
    await expect(note).toHaveText("뱃길을 막아 둠 · 이 땅으로 가는 보급은 텔아비브(으)로 감");
    // The whole of its name is in one line.
    expect(await page.locator(".panel .rally").evaluate((e) => e.getBoundingClientRect().height)).toBeLessThan(36);
    await shot(page, "closed-port");
    await lanes.click(); // nothing to ask
    await expect.poll(closed).toEqual([false, false]);
    await lanes.click();
    await ask.getByRole("button", { name: "이 땅의 항구 모두" }).click();
    await expect.poll(closed).toEqual([true, true]);
    await expect(note).toHaveText("뱃길을 막아 둠 · 배로 오가는 보급 없음");
    await lanes.click();
    await expect(ask).toContainText("같은 땅의 텔아비브도 막아 두었습니다");
    await ask.getByRole("button", { name: "이 땅의 항구 모두" }).click();
    await expect.poll(closed).toEqual([false, false]);
  });
});
