// Warships that cross the sea with divisions (docs/operations.md section 5.11), on the map of Europe as Great Britain: a corps
// and a fleet are picked together by their cards, a right click on the far shore has them gather, and they cross side by side.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, redrawn, resume, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8158), viewport: { width: 1280, height: 800 } });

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
  await page.screenshot({ path: `test-results/screens/escort-${name}.png` });
};
const card = (page: Page, name: string) => page.locator(".army", { hasText: name });
const escorts = (page: Page) => page.evaluate(() => window.sandtable.store.escorts);

test("a corps crosses the sea with a fleet beside it", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "3" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);

  // The fleet with the most warships, the first corps, and a shore of France away from the warships of others.
  const { fleet, ships, corps, shore } = await page.evaluate(() => {
    const { store } = window.sandtable;
    const { number, ships } = [...store.fleets].sort((a, b) => b.ships.length - a.ships.length)[0];
    return { fleet: number, ships, corps: store.armies.find((a) => !a.field)!, shore: store.static!.provinces.find((p) => p.name === "르아브르")!.id };
  });

  await test.step("the cards pick both, and the preview says that they go together", async () => {
    await card(page, corps.name).click();
    await card(page, `${fleet}함대`).click({ modifiers: ["Control"] });
    const picked = await page.evaluate(() => [...window.sandtable.selected].map((id) => window.sandtable.store.isShip(window.sandtable.store.division(id)!)));
    expect(picked.filter((ship) => ship)).toHaveLength(ships.length);
    expect(picked.filter((ship) => !ship).length).toBeGreaterThan(1);
    const at = await look(page, shore);
    await page.mouse.move(at.x, at.y);
    await expect(page.locator(".hint")).toHaveText(/브라이턴에 모두 모이면\(.*\) 군함과 함께 떠남 · 르아브르에 내림\(.* 더\)/);
    // Not when all of the warships are worn out: they could not keep anybody from harm.
    const worn = (org: number | null) => page.evaluate(([ids, org]) => {
      const { store } = window.sandtable;
      for (const d of store.divisions) if (ids.includes(d.id)) d.org = org ?? store.static!.unitTypes[d.type].maxOrg;
    }, [ships, org] as const);
    await worn(0);
    await page.mouse.move(at.x, at.y + 60);
    await page.mouse.move(at.x, at.y);
    await expect(page.locator(".hint")).toContainText("고른 군함이 모두 지쳐 지키지 못함");
    await worn(null);
    await page.mouse.move(at.x, at.y + 60);
    await page.mouse.move(at.x, at.y);
    await expect(page.locator(".hint")).toContainText("군함과 함께 떠남");
    // Both cards are lit up, as what is ordered next is for both.
    await expect(page.locator(".army.picked")).toHaveCount(2);
    await shot(page, "preview");
    await page.mouse.click(at.x, at.y, { button: "right" });
  });

  await test.step("they gather at the shore first, and the card of the fleet says so", async () => {
    await expect(card(page, `${fleet}함대`)).toContainText("모이는 중 · 브라이턴");
    await expect(card(page, corps.name)).toContainText("모이는 중");
    expect(await escorts(page)).toMatchObject([{ ships, to: shore, sailing: false }]);
    await shot(page, "gathers");
  });

  await test.step("they set out together, and whoever is first on the water has the warships beside it", async () => {
    // On every tick: a division at sea with nobody ahead of it is where the warships are. When the server's words come late they
    // may be there first, and wait in the next waters.
    await page.evaluate((late) => {
      const g = window.sandtable as unknown as { store: Window["sandtable"]["store"]; alone: number[]; beside: number };
      [g.alone, g.beside] = [[], 0];
      let last = -1;
      const look = () => {
        requestAnimationFrame(look);
        const { store } = g;
        const convoy = store.escorts[0];
        if (!convoy?.sailing || store.tick === last) return;
        last = store.tick;
        const left = convoy.troops.map((id) => store.division(id)!).filter((d) => d?.path.length);
        const first = Math.min(...left.map((d) => d.path.length));
        const ahead = left.filter((d) => d.path.length === first && store.afloat(d));
        if (!ahead.length) return;
        if (ahead.some((d) => convoy.ships.some((id) => [d.province, ...(late ? [d.path[0]] : [])].includes(store.division(id)?.province ?? -1)))) g.beside++;
        else g.alone.push(last);
      };
      look();
    }, !!process.env.E2E_LATE);
    await resume(page);
    await expect(card(page, `${fleet}함대`)).toContainText("호위 중", { timeout: 60_000 });
    await page.waitForFunction(() => {
      const { store } = window.sandtable;
      return store.escorts[0]?.troops.some((id) => store.afloat(store.division(id)!));
    });
    await pause(page);
    await expect(card(page, corps.name)).toContainText("호위받아 건너는 중");
    await shot(page, "crosses");
    await resume(page);
    await page.waitForFunction(() => !window.sandtable.store.escorts.length, undefined, { timeout: 60_000 });
    await expect(page.locator(".toast", { hasText: "호위한 사단이 르아브르에 모두 내렸습니다" })).toBeVisible();
    const { alone, beside } = await page.evaluate(() => window.sandtable as unknown as { alone: number[]; beside: number });
    expect(alone).toEqual([]);
    expect(beside).toBeGreaterThan(3);
    expect(await page.evaluate((p) => window.sandtable.store.provinces[p].controller === window.sandtable.store.factionId, shore)).toBe(true);
    await shot(page, "landed");
  });

  await test.step("one that went ahead is waited for at sea; X tells of all that go on to land in one notice, and that a corps by itself has nothing to take back", async () => {
    const both = async () => {
      await card(page, corps.name).click();
      await card(page, `${fleet}함대`).click({ modifiers: ["Control"] });
    };
    // One goes ahead alone. Sent after it with the fleet, the others and it gather in the waters where they take the ship.
    const { home, first } = await page.evaluate((army) => {
      const { store, session } = window.sandtable;
      const home = store.static!.provinces.find((p) => p.name === "브라이턴")!.id;
      const first = store.divisions.find((d) => d.army === army)!.id;
      session.order({ case: "moveDivision", value: { divisionId: first, destination: home } });
      return { home, first };
    }, corps.id);
    await page.waitForFunction((id) => {
      const { store } = window.sandtable;
      const d = store.division(id)!;
      return store.afloat(d) && d.path.length === 1; // past the waters off the shore it left
    }, first, { timeout: 60_000 });
    await pause(page);
    await both();
    const at = await look(page, home);
    await page.mouse.move(at.x, at.y);
    const hint = page.locator(".hint");
    await expect(hint).toHaveText(/에 모두 모이면\(.*\) 군함과 함께 떠남 · 브라이턴에 내림/);
    await expect(hint).toContainText("사단 1개는 모이는 바다까지 군함 없이 배로 감");
    await expect(hint).toContainText("사단 1개는 모이는 바다로 되돌아옴");
    await shot(page, "comes-back");

    await page.mouse.click(at.x, at.y, { button: "right" });
    await expect.poll(async () => (await escorts(page))[0]?.troops.includes(first)).toBe(true);
    const [{ gather, troops }] = await escorts(page);
    expect(troops.length).toBeGreaterThan(1);
    expect(await page.evaluate((p) => window.sandtable.store.static!.isSea(p), gather)).toBe(true);

    // With a fleet that is days away the one at sea lands to wait, and the preview says so. The others wait where they are.
    const over = await look(page, await page.evaluate(() => window.sandtable.store.static!.provinces.find((p) => p.name === "더블린")!.id));
    const far = await page.evaluate((from) => {
      const { store, geometry } = window.sandtable;
      const { sites } = geometry!;
      const off = (id: number) => { const p = sites[store.division(id)!.province]; return Math.hypot(p.x - sites[from].x, p.y - sites[from].y); };
      return [...store.fleets].sort((a, b) => off(b.ships[0]) - off(a.ships[0]))[0].number;
    }, home);
    await card(page, corps.name).click();
    await card(page, `${far}함대`).click({ modifiers: ["Control"] });
    await page.mouse.move(over.x, over.y + 60);
    await page.mouse.move(over.x, over.y);
    await expect(hint).toContainText("바다의 사단 1개는 가까운 내 해안에 내려 함께 건널 부대가 모이기를 기다림");
    await expect(hint).not.toContainText("군함 없이 바다에서 기다림");
    await shot(page, "far");
    const here = () => page.evaluate((army) => {
      const { store } = window.sandtable;
      return store.divisions.filter((d) => d.army === army).map((d) => [d.id, store.afloat(d), d.path.length]);
    }, corps.id);
    const before = await here();
    await page.mouse.click(over.x, over.y, { button: "right" });
    await expect.poll(async () => (await escorts(page))[0]?.troops.length).toBe(before.length);
    const now = await page.evaluate(() => window.sandtable.store.tick);
    await resume(page);
    await page.waitForFunction((t) => window.sandtable.store.tick >= t, now + 48);
    await pause(page);
    expect((await escorts(page))[0].sailing).toBe(false);
    expect((await here()).filter(([, afloat]) => afloat)).toEqual([]);
    await expect(card(page, corps.name)).toContainText("모이는 중");
    await shot(page, "far-waits");

    await both();
    await look(page, home);
    await page.mouse.move(at.x, at.y + 60);
    await page.mouse.move(at.x, at.y);
    await expect(hint).toContainText("군함과 함께 떠남");
    await page.mouse.click(at.x, at.y, { button: "right" });
    await expect.poll(async () => (await escorts(page))[0]?.ships).toEqual(ships);
    await resume(page);
    const afloat = () => {
      const { store } = window.sandtable;
      return store.escorts[0]?.sailing && store.escorts[0].troops.filter((id) => store.afloat(store.division(id)!)).length > 1;
    };
    await page.waitForFunction(afloat, undefined, { timeout: 60_000 });
    await pause(page);
    await card(page, corps.name).click();
    await page.keyboard.press("x");
    await expect(page.locator(".toast", { hasText: "거둘 명령이 없습니다" })).toContainText(/사단 \d+개는 직접 받은 명령을 따르는 중입니다/);
    expect(await escorts(page)).toHaveLength(1);
    await both();
    await page.keyboard.press("x");
    await expect.poll(() => escorts(page)).toHaveLength(0);
    const landing = page.locator(".toast", { hasText: "내린 다음에 명령을 거둡니다" });
    await expect(landing).toContainText(/ 외 \d+개/);
    await expect(landing).toHaveCount(1);
    await shot(page, "called-off");
    await resume(page);
    await page.waitForFunction((corps) => {
      const { store } = window.sandtable;
      return store.divisions.every((d) => d.army !== corps || (!store.afloat(d) && !d.path.length));
    }, corps.id, { timeout: 60_000 });
  });

  await test.step("a division that comes to the corps is picked with it, but not once the player has taken one out", async () => {
    const mine = () => page.evaluate((corps) => {
      const { store, selected } = window.sandtable;
      const all = store.divisions.filter((d) => d.own && d.army === corps).map((d) => d.id);
      return { all, picked: all.filter((id) => selected.has(id)) };
    }, corps.id);
    const send = (id: number, armyId: number) =>
      page.evaluate(([id, armyId]) => window.sandtable.session.command({ case: "assignDivisions", value: { divisionIds: [id], armyId, newCorps: false } }), [id, armyId]);
    await card(page, corps.name).click();
    await card(page, `${fleet}함대`).click({ modifiers: ["Control"] });
    const { all } = await mine();
    const other = await page.evaluate((corps) => {
      const { store } = window.sandtable;
      return store.divisions.find((d) => d.own && d.army > 0 && d.army !== corps && !store.isShip(d))!;
    }, corps.id);
    await send(other.id, corps.id);
    await expect.poll(async () => (await mine()).all.length).toBe(all.length + 1);
    await expect.poll(async () => (await mine()).picked).toContain(other.id);
    await expect(page.locator(".army.picked")).toHaveCount(2);
    // Nor is it any more when it goes to another corps.
    await send(other.id, other.army);
    await expect.poll(async () => (await mine()).all).toEqual(all);
    await expect.poll(() => page.evaluate((id) => window.sandtable.selected.has(id), other.id)).toBe(false);
    expect((await mine()).picked).toEqual(all);
    // Without warships it is divisions that are picked, and not a corps.
    await page.evaluate((ships) => ships.forEach((id) => window.sandtable.selected.delete(id)), ships);
    await send(other.id, corps.id);
    await expect.poll(async () => (await mine()).all.length).toBe(all.length + 1);
    await page.waitForFunction((t) => window.sandtable.store.tick > t + 2, await page.evaluate(() => window.sandtable.store.tick));
    expect((await mine()).picked).toEqual(all);
    await send(other.id, other.army);
    await expect.poll(async () => (await mine()).all).toEqual(all);
    await page.evaluate(([one, ...ships]) => {
      for (const id of ships) window.sandtable.selected.add(id);
      window.sandtable.selected.delete(one);
    }, [all[0], ...ships]);
    await send(other.id, corps.id);
    await expect.poll(async () => (await mine()).all.length).toBe(all.length + 1);
    await page.waitForFunction((t) => window.sandtable.store.tick > t + 2, await page.evaluate(() => window.sandtable.store.tick));
    expect((await mine()).picked).toEqual(all.slice(1));
  });

  await test.step("a division raised while the corps gathers at sea stays where it is, and the page says how to take it along", async () => {
    await pause(page);
    const before = await page.evaluate(() => Math.max(...window.sandtable.store.divisions.filter((d) => d.own).map((d) => d.id)));
    // A sea so far off that they are still on their way when the division is there.
    const sea = await page.evaluate((ship) => {
      const { store } = window.sandtable;
      const st = store.static!;
      const seen = new Set([store.division(ship)!.province]);
      let edge = [...seen];
      for (let far = 0; far < 9 && edge.length; far++) {
        const next = [...new Set(edge.flatMap((p) => st.lanes[p]))].filter((p) => st.isSea(p) && !seen.has(p));
        if (!next.length) break;
        for (const p of next) seen.add(p);
        edge = next;
      }
      return edge[0];
    }, ships[0]);
    await page.evaluate((armyId) => {
      const { store, session } = window.sandtable;
      const hubs = store.provinces.map((p, id) => ({ id, p })).filter(({ p }) => p.own && p.hub > 0 && !p.inBattle);
      const { id } = hubs.sort((a, b) => b.p.own!.stock - a.p.own!.stock)[0];
      session.command({ case: "raise", value: { province: id, unitType: 0, armyId, count: 1 } });
    }, corps.id);
    // The last tenth of the work is what the march has to outlast.
    await resume(page);
    await page.waitForFunction((army) => {
      const { store } = window.sandtable;
      const work = store.works.find((w) => w.army === army);
      return work && work.progress >= 0.9 * Number(store.static!.unitTypes[work.unitType].raiseCost);
    }, corps.id, { timeout: 90_000 });
    await pause(page);
    await card(page, corps.name).click();
    const at = await look(page, sea);
    await page.mouse.click(at.x, at.y, { button: "right" });
    await expect(card(page, corps.name)).toContainText("모으는 중");
    await resume(page);
    await page.waitForFunction(([army, before]) => window.sandtable.store.divisions.some((d) => d.own && d.army === army && d.id > before), [corps.id, before], { timeout: 90_000 });
    await expect(page.locator(".toast", { hasText: "군단이 바다에 모여 있어 새 사단은 함께 건너지 않습니다" })).toBeVisible();
    await expect(page.locator(".toast", { hasText: "내 해안으로 우클릭해" })).toHaveCount(0); // that is for the list
    await expect(page.locator(".notice-log li", { hasText: "내 해안으로 우클릭해 모두 모으세요" })).not.toHaveCount(0);
    await pause(page);
    await card(page, corps.name).click();
    const apart = page.locator(".slots .apart");
    await expect(apart).toHaveText("따로 기다림 1");
    await expect(card(page, corps.name)).toContainText("모으는 중");
    await shot(page, "raised-waits");
    await apart.click();
    const [picked, ...rest] = await page.evaluate(() => [...window.sandtable.selected]);
    expect([picked > before, rest]).toEqual([true, []]);
    // The row says so in the list, and the panel at length once it is picked on the map.
    await expect(page.locator("li .doing", { hasText: "따로 기다림" })).toHaveCount(1);
    await page.evaluate((id) => window.sandtable.selectOnly(id), picked);
    await expect(page.locator(".status-line", { hasText: "이 사단은 함께 건너지 않음" })).toBeVisible();
    await shot(page, "raised-waits-panel");
    // Once the corps is told anew it is called with the others.
    await card(page, corps.name).click();
    const again = await look(page, sea);
    await page.mouse.click(again.x, again.y, { button: "right" });
    await expect(apart).toHaveCount(0);
    await expect.poll(() => page.evaluate((id) => window.sandtable.store.division(id)!.path.at(-1), picked)).toBe(sea);
  });
});
