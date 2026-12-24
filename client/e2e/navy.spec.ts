// The sea (docs/rules.md section 11), on the map of Europe as Great Britain: warships are built in a
// port and sent out with a right click, a division sent over the water shows where it gets on and
// off before the order is given, and all of it holds while the match runs under the hand.

import { expect, type Page, test } from "@playwright/test";
import { WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { join, pause, redrawn, resume, run, settled } from "./army-match";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: "http://127.0.0.1:8145", viewport: { width: 1280, height: 800 } });

/** Brings a province to the middle of the map, each cell `size` pixels wide, and says where it is. */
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

/** Points at a province away from the counters over its middle, where a click means the cell. */
async function at(page: Page, id: number) {
  return (await page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const r = g.geometry!.spacing[id] * g.cam.scale;
    for (const [dx, dy] of [[0, 0], [0, 0.4], [0, -0.4], [0.4, 0], [-0.4, 0], [0.3, 0.3], [-0.3, -0.3]]) {
      const p = { x: s.x + dx * r, y: s.y + dy * r };
      const hit = g.probe(p.x, p.y);
      if (hit.province === id && !hit.hit && document.elementFromPoint(p.x, p.y) instanceof HTMLCanvasElement) return p;
    }
    throw new Error(`no free place in province ${id}`);
  }, id))!;
}

async function point(page: Page, id: number) {
  const p = await at(page, id);
  await page.mouse.move(p.x + 2, p.y);
  await page.mouse.move(p.x, p.y);
}

async function click(page: Page, id: number, button: "left" | "right" = "left", modifiers: "Shift"[] = []) {
  const p = await at(page, id);
  for (const m of modifiers) await page.keyboard.down(m);
  await page.mouse.click(p.x, p.y, { button });
  for (const m of modifiers) await page.keyboard.up(m);
}

const shot = async (page: Page, name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/navy-${name}.png` });
};
const hint = (page: Page) => page.locator(".hint");
const path = (page: Page, id: number) => page.evaluate((id) => [...window.sandtable.store.division(id)!.path], id);

test("warships and landings", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);
  await page.waitForFunction(() => window.sandtable.store.designator.route(window.sandtable.store.provinces, 1, 0, 0, 1) !== undefined);

  // The port with the most warships, the sea they lie in, a shore of France within reach and the way there.
  const place = await page.evaluate(() => {
    const { static: st, provinces, divisions, factionId } = window.sandtable.store;
    const name = (n: string) => st!.provinces.find((p) => p.name === n)!.id;
    const london = name("런던");
    const ships = divisions.filter((d) => d.own && st!.unitTypes[d.type].naval);
    const home = ships.map((d) => d.province).find((p) => st!.lanes[p].includes(london))!;
    // On its way out, as far as a day's sailing: sea all round it.
    const open = st!.lanes[home].find((p) => st!.isSea(p) && !st!.lanes[p].some((q) => q !== home && ships.some((d) => d.province === q)))!;
    const army = divisions.filter((d) => d.own && !st!.unitTypes[d.type].naval);
    const beach = (p: number) => st!.isHarbor(p) && st!.passable(p);
    const france = st!.factions.find((f) => f.key === "france")!.id;
    let best = { division: 0, from: 0, boards: 0, shore: 0, ticks: Infinity };
    for (const d of army.filter((d) => beach(d.province))) {
      for (const s of st!.lanes[d.province]) for (const p of st!.lanes[s]) {
        if (st!.isSea(p) || provinces[p].controller !== france || divisions.some((o) => o.province === p)) continue;
        const ticks = st!.ticks(d.type, d.province, [s, p]);
        if (ticks < best.ticks) best = { division: d.id, from: d.province, boards: d.province, shore: p, ticks };
      }
    }
    return { london, home, open, ships: ships.map((d) => d.id), at: ships.filter((d) => d.province === home).map((d) => d.id), ...best, factionId };
  });
  expect(place.ticks).toBeLessThan(200);

  await test.step("the fleet has a card of its own, and no corps to go to", async () => {
    const card = page.locator(".army.fleet");
    await expect(card).toContainText(`군함 ${place.ships.length}척`);
    await card.click();
    await expect(page.locator(".roster-list li[data-division]")).toHaveCount(place.ships.length);
    await expect(page.locator(".panel .assign")).toBeHidden();
    await shot(page, "fleet");
  });

  const [ship] = place.at;
  let both: number[] = [];
  await test.step("a warship goes where the sea is clicked, and not ashore", async () => {
    await look(page, place.open);
    await page.locator(`.roster-list li[data-division="${ship}"]`).click();
    await expect(hint(page)).toHaveText(/^바다를 우클릭하면/);
    await point(page, place.london);
    await expect(hint(page)).toHaveText("군함은 바다로만 갑니다");
    await expect(hint(page)).toHaveClass(/invalid/);
    await click(page, place.london, "right");
    expect(await path(page, ship)).toEqual([]);
    await click(page, place.open, "right");
    await expect.poll(() => path(page, ship)).toEqual([place.open]);
    await run(page, 60, `s.division(${ship}).province === ${place.open}`);
    expect(await page.evaluate((id) => window.sandtable.store.division(id)!.province, ship)).toBe(place.open);
    await shot(page, "ship");
  });

  await test.step("the sea tells what lies in it, and belongs to nobody", async () => {
    await page.keyboard.press("Escape");
    await click(page, place.open);
    await expect(page.locator(".panel h2")).toHaveText(/(앞바다|먼바다)$/);
    await expect(page.locator(".panel dt", { hasText: "통제" })).toHaveCount(0);
    await expect(page.locator(".panel .divlist li.own")).toHaveCount(1);
    await expect(page.locator(".panel .raise-ship")).toBeHidden();
  });

  await test.step("a port builds them, in the same list of works", async () => {
    await page.keyboard.press("Escape");
    await look(page, place.london);
    await click(page, place.london);
    await expect(page.locator(".panel dd", { hasText: "항구" })).toBeVisible();
    await expect(page.locator(".panel .raise-elsewhere", { hasText: "군함은 자동 생산 목록이 만들지 않습니다" })).toBeVisible();
    await page.locator(".panel .raise-ship").click();
    await run(page, 2); // the match stands: a command waits for a tick
    await expect.poll(() => page.evaluate((kind) => {
      const { works, static: st } = window.sandtable.store;
      return works.filter((w) => w.kind === kind && st!.unitTypes[w.unitType].naval).map((w) => [w.province, w.army]);
    }, WorkKind.RAISE)).toEqual([[place.london, 0]]);
    await shot(page, "port");
    // The list that raises on its own offers divisions only.
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    await expect(page.locator('.claim[data-line="raise"] select').first()).toBeAttached();
    const offered = await page.locator('.claim[data-line="raise"] select').first().locator("option").allTextContents();
    expect(offered.filter((o) => o.includes("보병"))).not.toEqual([]);
    expect(offered.filter((o) => o.includes("군함"))).toEqual([]);
    await page.locator('.mapmodes button[data-mode="political"]').click();
    // What was sunk stands at the port it was bound for and in the sea where it was.
    const lose = (port: number, sea: number) => page.evaluate(([port, sea]) => {
      const g = window.sandtable;
      (g.store as unknown as { losses: unknown[] }).losses.push({ sunk: new Map([[sea, 7]]), bound: new Map([[port, 7]]) });
      g.store["emit"]("plan");
    }, [port, sea] as const);
    await lose(place.london, place.home);
    await page.keyboard.press("Escape");
    await click(page, place.london);
    await expect(page.locator(".panel dt", { hasText: "오다 잃은 보급" }).locator("+ dd")).toHaveText("7");
    await click(page, place.home);
    await expect(page.locator(".panel dt", { hasText: "지난 하루에 잃은 보급" }).locator("+ dd")).toHaveText("7");
    // A port that nothing gets to says so.
    const cutOff = (ports: number[]) => page.evaluate((ports) => {
      const { store } = window.sandtable;
      (store.supply as { shut: number[] }).shut = ports;
      store["emit"]("plan");
    }, ports);
    await click(page, place.london);
    await expect(page.locator(".panel .shortage", { hasText: "바닷길이 끊겨" })).toHaveCount(0);
    await cutOff([place.london]);
    await expect(page.locator(".panel .shortage", { hasText: "바닷길이 끊겨" })).toBeVisible();
    await cutOff([]);
    // A hub that no ship gets to builds none.
    const inland = await page.evaluate(() => {
      const { provinces, static: st } = window.sandtable.store;
      return provinces.findIndex((p, i) => !!p.own && p.hub > 0 && !st!.isHarbor(i));
    });
    await look(page, inland);
    await click(page, inland);
    await expect(page.locator(".panel h2").first()).toBeVisible();
    await expect(page.locator(".panel .raise-ship")).toBeHidden();
    await page.keyboard.press("Escape");
  });

  await test.step("a division shows where it gets on and off before it is sent, and goes that way", async () => {
    await look(page, place.shore);
    await page.evaluate((id) => window.sandtable.selectOnly(id), place.division);
    await point(page, place.shore);
    await expect(hint(page)).toHaveText(/에서 배를 타고 .*에 내림/);
    const shown = await page.evaluate(() => window.sandtable["hl"].crossing!);
    expect(shown).toMatchObject({ from: place.from, boards: place.boards, lands: place.shore });
    await shot(page, "preview");
    // Those too worn to attack do not get off at a shore of another. One is told of them, and all of them are stopped.
    const mate = await page.evaluate(([id, from]) => {
      const { store } = window.sandtable;
      return store.divisions.find((d) => d.own && d.id !== id && !store.isShip(d) && d.province === from)?.id ?? 0;
    }, [place.division, place.from] as const);
    expect(mate).toBeGreaterThan(0);
    const org = await page.evaluate((id) => {
      const d = window.sandtable.store.division(id)!;
      const { org } = d;
      d.org = 0;
      return org;
    }, place.division);
    await point(page, place.home);
    await point(page, place.shore);
    await expect(hint(page)).toHaveText(/^조직력이 모자라 .*내리지 못함/);
    await expect(hint(page)).toHaveClass(/invalid/);
    await page.evaluate((ids) => window.sandtable["pick"](ids), [place.division, mate]);
    await point(page, place.home);
    await point(page, place.shore);
    await expect(hint(page)).toHaveText(/에 내림 .*조직력이 모자란 사단 1개는 내리지 못함/);
    await page.evaluate(([id, org]) => { window.sandtable.store.division(id)!.org = org; }, [place.division, org] as const);
    // With a warship in hand too the divisions go alone, and the preview says so.
    await page.evaluate((ids) => window.sandtable["pick"](ids), [place.division, ship]);
    await point(page, place.home);
    await point(page, place.shore);
    await expect(hint(page)).toHaveText(/에 내림 .*군함은 남고 사단만 갑니다/);
    await page.evaluate(() => {
      const { session } = window.sandtable;
      const g = window.sandtable as unknown as { told: number[] };
      const move = session.move.bind(session);
      g.told = [];
      session.move = (id, ...rest) => {
        g.told.push(id);
        return move(id, ...rest);
      };
    });
    await click(page, place.shore, "right");
    expect(await page.evaluate(() => (window.sandtable as unknown as { told: number[] }).told)).toEqual([place.division]);
    await expect.poll(() => path(page, place.division)).toEqual(shown.path);
    expect(await path(page, ship)).toEqual([]);
    const sails = await run(page, 100, `s.static.isSea(s.division(${place.division}).province)`);
    expect(sails.ok).toBe(true);
    await page.evaluate((id) => window.sandtable.selectOnly(id), place.division);
    await expect(page.locator(".panel .status-line").first()).toHaveText(/바다를 건너는 중/);
    await shot(page, "crossing");
    // X does not leave it at sea, and says so.
    await page.keyboard.press("x");
    await expect(page.locator(".toast", { hasText: "내린 다음에 명령을 거둡니다" })).toBeVisible();
    await expect.poll(() => page.evaluate((id) => window.sandtable.store.division(id)!.landing, place.division)).toBe(true);
    const lands = await run(page, 100, `s.division(${place.division}).province === ${place.shore}`);
    expect(lands.ok).toBe(true);
    expect((await page.evaluate((p) => window.sandtable.store.provinces[p].controller, place.shore))).toBe(place.factionId);
    await shot(page, "landed");
  });

  await test.step("while the match runs the preview stays and the hand is not let go", async () => {
    await look(page, place.open, 40);
    await page.locator(".army.fleet").click();
    await resume(page);
    await page.locator(`.roster-list li[data-division="${ship}"]`).click();
    const ticks = async (n: number) => {
      const now = await page.evaluate(() => window.sandtable.store.tick);
      await page.waitForFunction((t) => window.sandtable.store.tick >= t, now + n);
    };
    const p = await at(page, place.home);
    await page.mouse.move(p.x, p.y);
    await expect(hint(page)).toHaveText(/(앞바다|먼바다)까지/);
    await page.mouse.click(p.x, p.y, { button: "right" });
    await page.waitForFunction(([id, to]) => {
      const d = window.sandtable.store.division(id)!;
      return d.path.at(-1) === to || d.province === to;
    }, [ship, place.home] as const);
    // The way over the sea stays drawn from tick to tick.
    const waiting = await page.evaluate((gone) => {
      const { static: st, divisions } = window.sandtable.store;
      return divisions.find((d) => d.own && d.id !== gone && !st!.unitTypes[d.type].naval && !st!.isSea(d.province) && !d.path.length)!.id;
    }, place.division);
    await page.evaluate((id) => window.sandtable.selectOnly(id), waiting);
    await point(page, place.home);
    await expect(hint(page)).toHaveText(/배를 타고/);
    type Watched = { hl: { crossing: unknown }; blinks: number };
    await page.evaluate(() => {
      const g = window.sandtable as unknown as Watched;
      g.blinks = 0;
      const look = () => {
        if (g.blinks < 0) return;
        if (!g.hl.crossing) g.blinks++;
        requestAnimationFrame(look);
      };
      look();
    });
    await ticks(5);
    expect(await page.evaluate(() => {
      const g = window.sandtable as unknown as Watched;
      const { blinks } = g;
      g.blinks = -1;
      return blinks;
    })).toBe(0);
    // The card of the fleet is pressed while the view changes under it.
    await page.keyboard.press("Escape");
    await page.locator(".army.fleet").hover();
    await page.mouse.down();
    await ticks(3);
    await page.mouse.up();
    await expect(page.locator(".roster-list li[data-division]").first()).toBeVisible();
    // A rectangle picks warships with the rest, though ticks pass while it is drawn.
    await page.keyboard.press("Escape");
    await look(page, place.london, 40);
    const box = (await page.locator("canvas.map").boundingBox())!;
    const [left, top] = [box.x + 0.25 * box.width, box.y + 0.25 * box.height];
    await page.mouse.move(left, top);
    await page.mouse.down();
    await page.mouse.move(left + 0.25 * box.width, top + 0.25 * box.height, { steps: 4 });
    await ticks(3);
    await page.mouse.move(left + 0.5 * box.width, top + 0.5 * box.height, { steps: 4 });
    await page.mouse.up();
    const picked = await page.evaluate(() => {
      const { store, selected } = window.sandtable;
      const ships = [...selected].map((id) => store.isShip(store.division(id)!));
      return [ships.filter((s) => s).length, ships.filter((s) => !s).length];
    });
    expect(Math.min(...picked)).toBeGreaterThan(0);
    // The keys still move the map.
    const x = await page.evaluate(() => window.sandtable.cam.x);
    await page.locator("canvas.map").hover();
    await page.keyboard.down("d");
    await page.waitForFunction((x) => window.sandtable.cam.x > x + 20, x);
    await page.keyboard.up("d");
    await page.keyboard.press("Escape");
    await pause(page);
  });

  await test.step("X for two corps on their way over the sea stops them ashore, and says so once", async () => {
    // The corps at the shore, made two.
    const first = await page.evaluate(() => {
      const { store } = window.sandtable;
      return store.divisions.find((d) => d.own && d.army && !store.isShip(d) && !store.afloat(d) && !d.path.length)!.army;
    });
    const half = await page.evaluate((id) => {
      const { store, session } = window.sandtable;
      const theirs = store.divisions.filter((d) => d.army === id).map((d) => d.id);
      const half = theirs.slice(0, theirs.length / 2);
      session.order({ case: "assignDivisions", value: { divisionIds: half, newCorps: true } });
      return half;
    }, first);
    const split = await run(page, 10, `s.division(${half[0]}).army && s.division(${half[0]}).army !== ${first}`);
    expect(split.ok).toBe(true);
    const second = await page.evaluate((id) => window.sandtable.store.division(id)!.army, half[0]);
    both = [first, second];

    await look(page, place.shore, 40);
    await page.evaluate(([a, b]) => {
      window.sandtable.selectArmy(a);
      window.sandtable["pickCorps"](b);
    }, both);
    await click(page, place.shore, "right");
    const sails = await run(page, 200, `[${both}].every((id) => s.divisions.some((d) => d.army === id && d.post >= 0 && s.afloat(d)))`);
    expect(sails.ok).toBe(true);
    const afloat = await page.evaluate((both) => {
      const { store } = window.sandtable;
      return store.divisions.filter((d) => both.includes(d.army) && d.post >= 0 && store.afloat(d)).map((d) => d.id);
    }, both);

    // One division of a corps that gathers goes on with it, whatever is pressed: there is nothing to tell.
    await page.evaluate((id) => window.sandtable.selectOnly(id), afloat[0]);
    const answered = () => page.evaluate(() => window.sandtable["recalls"].size + window.sandtable["recalled"].length);
    await page.keyboard.press("x");
    await expect.poll(answered).toBe(0);
    await redrawn(page);
    // Counted once: a line that should not be there goes away by itself before a wait for none would give up.
    expect(await page.locator(".toast", { hasText: "내린 다음에" }).count()).toBe(0);

    await page.evaluate(([a, b]) => {
      window.sandtable.selectArmy(a);
      window.sandtable["pickCorps"](b);
    }, both);
    await page.keyboard.press("x");
    const told = page.locator(".toast", { hasText: "내린 다음에 멈춥니다" });
    await expect(told).toHaveText([new RegExp(`바다를 건너는 사단 ${afloat.length}개는 내린 다음에 멈춥니다`)]);
    const goes = await page.evaluate((both) => {
      const { store } = window.sandtable;
      const shore = (p?: number) => p !== undefined && !store.static!.isSea(p);
      return store.divisions.filter((d) => both.includes(d.army) && d.path.length).map((d) => [d.id, d.landing && store.afloat(d) && shore(d.path.at(-1))]);
    }, both);
    expect(goes).toEqual(afloat.map((id) => [id, true]));
    // The list does not call it an order of the player's.
    await expect(page.locator(`.roster-list li[data-division="${afloat[0]}"] .doing`)).toHaveText("건너는 중 · 내리면 멈춤");
  });

  await test.step("an island without a hub is given its first port by ship", async () => {
    await page.keyboard.press("Escape");
    // Ireland is nobody's, and has no hub. The division nearest to it by sea goes.
    const island = await page.evaluate((busy) => {
      const { static: st, provinces, divisions, designator } = window.sandtable.store;
      const dublin = st!.provinces.find((p) => p.name === "더블린")!.id;
      const own = divisions.filter((d) => d.own && !st!.unitTypes[d.type].naval && !st!.isSea(d.province) && !busy.includes(d.army) && !d.path.length);
      let best = { division: 0, dublin, ticks: Infinity };
      for (const d of own) {
        const path = designator.route(provinces, 1, d.type, d.province, dublin);
        const ticks = path ? st!.ticks(d.type, d.province, path) : Infinity;
        if (ticks < best.ticks) best = { division: d.id, dublin, ticks };
      }
      return best;
    }, both);
    expect(island.ticks).toBeLessThan(300);
    await look(page, island.dublin);
    await page.evaluate((id) => window.sandtable.selectOnly(id), island.division);
    await click(page, island.dublin, "right");
    const lands = await run(page, 300, `s.provinces[${island.dublin}].own && s.division(${island.division}).province === ${island.dublin}`);
    expect(lands.ok).toBe(true);
    await run(page, 8); // the staff looks every six ticks
    await page.keyboard.press("Escape");
    await click(page, island.dublin);
    await expect(page.locator(".panel .status-line", { hasText: "이 해안에 보급 허브를 지으면 배로 옴" })).toBeVisible();
    await shot(page, "no-port");
    await page.locator(".panel .build-hub").click();
    const job = page.locator(".panel .joblist .job-status");
    const comes = await run(page, 30, `s.provinces[${island.dublin}].own.hubWork > 0`);
    expect(comes.ok).toBe(true);
    await expect(job).toHaveText(/배로 오는 중/);
    await expect(page.locator(".panel .status-line", { hasText: "보급이 올 항구를 짓는 중" })).toBeVisible();
    await shot(page, "first-port");
    const port = await run(page, 150, `s.isPort(${island.dublin})`);
    expect(port.ok).toBe(true);
    // From then on the division there is supplied like any other.
    const fed = await run(page, 100, `s.provinces[${island.dublin}].own.stock > 0`);
    expect(fed.ok).toBe(true);
    await expect(page.locator(".panel dd", { hasText: "항구" })).toBeVisible();
    await shot(page, "first-port-done");
  });
});
