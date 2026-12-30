// Orders that are refused, on the map of Europe as Great Britain: the player hears of the refusal and of nothing that did not
// happen, and what they order next goes as if the refused one had never been.

import { expect, type Page, test } from "@playwright/test";
import { focus, join, pause, resume, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8181), viewport: { width: 1280, height: 800 } });

const toast = (page: Page, text: string) => page.locator(".toast:not(.gone)", { hasText: text });
/** All that was told since `forget`: the toasts themselves go away. */
const told = (page: Page) => page.evaluate(() => (window as unknown as { told: string[] }).told);
const forget = (page: Page) => page.evaluate(() => void (window as unknown as { told: string[] }).told.splice(0));
const home = (page: Page, fleet: number) => page.evaluate((n) => window.sandtable.store.fleets.find((f) => f.number === n)?.watch?.home, fleet);

/** The next order of this kind is answered so, or not at all, and goes no further. */
const answer = (page: Page, kind: string, accepted?: boolean) => page.evaluate(([kind, accepted]) => {
  const { session } = window.sandtable as unknown as { session: { order(o: { case: string }): number; seq: number; given(seq: number, status: number, reason?: number): void } };
  const order = session.order.bind(session);
  session.order = (o) => {
    if (o.case !== kind) return order(o);
    session.order = order;
    const seq = ++session.seq;
    if (accepted !== undefined) queueMicrotask(() => session.given(seq, accepted ? 1 : 2, accepted ? 0 : 5));
    return seq;
  };
}, [kind, accepted] as const);

/** A right click on a province, brought into view, away from every marker. */
async function send(page: Page, id: number) {
  await focus(page, id);
  const at = await page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const r = g.geometry!.spacing[id] * g.cam.scale;
    for (const [dx, dy] of [[0, 0], [0, 0.4], [0, -0.4], [0.4, 0], [-0.4, 0]]) {
      const p = { x: s.x + dx * r, y: s.y + dy * r };
      const hit = g.probe(p.x, p.y);
      if (hit.province === id && !hit.hit && document.elementFromPoint(p.x, p.y) instanceof HTMLCanvasElement) return p;
    }
    throw new Error(`no free place in province ${id}`);
  }, id);
  await page.mouse.click(at.x, at.y, { button: "right" });
}

test("a refused order leaves nothing behind", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.evaluate(() => {
    const { toasts } = window.sandtable as unknown as { toasts: { show(text: string, ...rest: unknown[]): unknown } };
    const show = toasts.show.bind(toasts);
    const told: string[] = ((window as unknown as { told: string[] }).told = []);
    toasts.show = (text, ...rest) => (told.push(text), show(text, ...rest));
  });
  const { number, ships, corps, lake, seas } = await page.evaluate(() => {
    const { store } = window.sandtable;
    const st = store.static!;
    const fleet = [...store.fleets].sort((a, b) => b.ships.length - a.ships.length)[0];
    const at = store.division(fleet.ships[0])!.province;
    const next = (p: number) => st.lanes[p].filter((q) => st.isSea(q) && !store.divisionsIn(q).length);
    const near = next(at)[0];
    return {
      number: fleet.number, ships: fleet.ships.length, corps: store.corps().length,
      lake: store.provinces.findIndex((_, p) => !st.reachable(p)), seas: [near, next(near).find((p) => p !== at)!],
    };
  });
  expect(ships).toBeGreaterThan(1);
  expect(lake).toBeGreaterThan(0);
  const fleet = page.locator(".army.fleet", { hasText: `${number}함대` });
  const pickFleet = async () => {
    await page.keyboard.press("Escape");
    await page.keyboard.press(`Shift+Digit${number}`);
    await expect.poll(() => page.evaluate(() => window.sandtable.selected.size)).toBe(ships);
  };

  await test.step("in the lobby no corps is told of that is not founded", async () => {
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { pick(ids: number[]): void; store: typeof window.sandtable.store };
      g.pick([g.store.divisions.find((d) => d.own && !g.store.isShip(d))!.id]);
    });
    await forget(page);
    await page.keyboard.press(`Control+${corps + 1}`);
    await expect(toast(page, "명령 거부")).toBeVisible();
    expect((await told(page)).filter((t) => t.includes("새 군단은"))).toEqual([]);
  });

  await test.step("nor that a port is closed", async () => {
    const port = await page.evaluate(() => {
      // With a hub there it is a port that shares its sea with another one: that one being closed as well is what is told.
      const { store } = window.sandtable;
      const at = store.static!.provinces.findIndex((p) => p.name === "도버");
      store.provinces[at].hub = 1;
      return at;
    });
    await forget(page);
    await page.evaluate((port) => (window.sandtable as unknown as { closePort(port: number, on: boolean): void }).closePort(port, true), port);
    const ask = page.locator("dialog.confirm[open]");
    if (await ask.isVisible()) await ask.locator("button.danger").click();
    await expect.poll(async () => (await told(page)).join()).toMatch(/^명령 거부/);
  });

  await test.step("a fleet that was refused other warships there takes orders once the match runs", async () => {
    await pickFleet();
    await forget(page);
    await page.keyboard.press("Control+8");
    await expect.poll(async () => (await told(page)).some((t) => t.includes("명령 거부"))).toBe(true);
    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
    await pickFleet();
    await page.keyboard.press("v");
    await expect(fleet).toContainText("지키는 중");
  });

  await test.step("nor is it told of a post that it is not given", async () => {
    await pause(page);
    await settled(page);
    await pickFleet();
    const post = await home(page, number);
    await forget(page);
    await send(page, lake);
    await expect.poll(async () => (await told(page)).join()).toBe("그곳으로 가는 경로가 없습니다");
    // The staff may know better than the page.
    await forget(page);
    await answer(page, "moveFleet", false);
    await send(page, seas[1]);
    await expect.poll(async () => (await told(page)).join()).toMatch(new RegExp(`^명령 거부: 군함 ${ships}척 — `));
    expect(await home(page, number)).toBe(post);
    await forget(page);
    await send(page, seas[1]);
    await expect.poll(() => home(page, number)).toBe(seas[1]);
    expect((await told(page)).join()).toMatch(/지키는 자리를 .*로 옮깁니다$/);
  });

  await test.step("and while the match stands still it takes orders after a refusal too, but not between an answer and its plan", async () => {
    await forget(page);
    await answer(page, "assignShips", false);
    await page.keyboard.press("Control+8");
    await expect.poll(async () => (await told(page)).join()).toContain("명령 거부");
    await pickFleet();
    await page.keyboard.press("v");
    // Its plan itself, whatever the card says of a fleet on its way: that plan would end the wait that comes next.
    await expect.poll(() => home(page, number)).toBeUndefined();
    await pickFleet();
    await answer(page, "assignShips", true);
    await page.keyboard.press("Control+8");
    await pickFleet();
    await forget(page);
    await page.keyboard.press("v");
    await expect.poll(async () => (await told(page)).join()).toBe("함대를 통째로 골라야 지키기를 걸 수 있습니다");
    await expect(fleet).not.toContainText("지키는 중");
  });

  await test.step("but from its plan on it does, and after joining again whatever was not answered", async () => {
    const watching = (n: number) => page.evaluate((n) => !!window.sandtable.store.fleets.find((f) => f.number === n)?.watch, n);
    const pick = async (n: number) => {
      await page.keyboard.press("Escape");
      await page.keyboard.press(`Shift+Digit${n}`);
      await expect.poll(() => page.evaluate(() => window.sandtable.selected.size)).toBe(ships);
    };
    await pickFleet();
    await page.keyboard.press("Control+8");
    await expect.poll(() => page.evaluate(() => window.sandtable.store.fleets.find((f) => f.number === 8)?.ships.length)).toBe(ships);
    await pick(8);
    const before = await watching(8);
    await page.keyboard.press("v");
    await expect.poll(() => watching(8)).toBe(!before);
    // One that nobody has answered yet: the fleets may be others by now.
    await answer(page, "assignShips");
    await page.keyboard.press("Control+7");
    await pick(8);
    await forget(page);
    await page.keyboard.press("v");
    await expect.poll(async () => (await told(page)).join()).toBe("함대를 통째로 골라야 지키기를 걸 수 있습니다");
    // The answer will not come any more.
    const generation = () => page.evaluate(() => (window.sandtable as unknown as { session: { generation: number } }).session.generation);
    const was = await generation();
    await page.evaluate(() => {
      const { session } = window.sandtable as unknown as { session: { generation: number; line: { reconnect(generation: number): void } } };
      session.line.reconnect(session.generation);
    });
    await expect.poll(generation).toBeGreaterThan(was);
    await expect.poll(() => page.evaluate(() => (window.sandtable as unknown as { session: { ready: boolean } }).session.ready)).toBe(true);
    await settled(page);
    if (await watching(8)) {
      await pick(8);
      await page.keyboard.press("v");
      await expect.poll(() => watching(8)).toBe(false);
    }
    await pick(8);
    await page.keyboard.press("v");
    await expect.poll(() => watching(8)).toBe(true);
  });

  await test.step("what is called off or stays behind is told once it is so", async () => {
    // One warship of a fleet that keeps the sea lanes: the others keep them no more.
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { pick(ids: number[]): void; store: typeof window.sandtable.store };
      g.pick([g.store.fleets.find((f) => f.number === 8)!.ships[0]]);
    });
    for (const accepted of [false, true]) {
      if (!accepted) await answer(page, "recallDivision", false);
      await forget(page);
      await page.keyboard.press("x");
      await expect.poll(async () => (await told(page)).join()).toMatch(accepted ? /^한 척을 거두어 8함대가/ : /^명령 거부/);
    }
    type Inner = { listedArmies(): number[]; cancelListedOrders(): void };
    const [first, name] = await page.evaluate(() => {
      const { store, session } = window.sandtable;
      const [corps] = store.corps();
      const { province } = store.divisions.find((d) => d.own && d.army === corps.id)!;
      const destination = store.static!.neighbours[province].find((p) => store.provinces[p].own && store.static!.passable(p))!;
      session.order({ case: "moveArmy", value: { armyId: corps.id, destination } });
      return [corps.id, corps.name] as const;
    });
    await expect.poll(() => page.evaluate((id) => window.sandtable.store.army(id)!.destination !== undefined, first)).toBe(true);
    for (const accepted of [false, true]) {
      if (!accepted) await answer(page, "cancelOrders", false);
      await forget(page);
      await page.evaluate((id) => {
        const g = window.sandtable as unknown as Inner;
        const listed = g.listedArmies;
        g.listedArmies = () => [id];
        g.cancelListedOrders();
        g.listedArmies = listed;
      }, first);
      await expect.poll(async () => (await told(page)).join()).toMatch(accepted ? new RegExp(name) : /^명령 거부/);
      expect(await told(page)).toHaveLength(1);
    }
    // Warships do not go ashore with a division.
    const land = await page.evaluate((ships) => {
      const g = window.sandtable as unknown as { pick(ids: number[]): void; store: typeof window.sandtable.store };
      const { store } = g;
      const d = store.divisions.find((d) => d.own && !store.isShip(d))!;
      g.pick([...ships, d.id]);
      return store.static!.neighbours[d.province].find((p) => store.provinces[p].own && store.static!.passable(p))!;
    }, await page.evaluate((n) => [...window.sandtable.store.fleets.find((f) => f.number === n)!.ships], 8));
    await forget(page);
    await answer(page, "moveDivision", false);
    await send(page, land);
    await expect.poll(async () => (await told(page)).join()).toMatch(/^명령 거부/);
    expect(await told(page)).toHaveLength(1);
    await forget(page);
    await send(page, land);
    await expect.poll(async () => (await told(page)).join()).toBe("군함은 남고 사단만 갑니다");
  });

  await test.step("with nothing selected a right click on the enemy at sea does nothing", async () => {
    await page.keyboard.press("Escape");
    await expect.poll(() => page.evaluate(() => window.sandtable.selected.size)).toBe(0);
    await page.evaluate(() => {
      const { store, prey } = window.sandtable as unknown as { store: typeof window.sandtable.store; prey: { at(s: unknown, sea: number): unknown } };
      const own = store.divisions.find((d) => d.own)!.id;
      prey.at = (_, sea) => ({ ids: [own + 100_000], sea });
    });
    await forget(page);
    await send(page, seas[0]);
    await resume(page);
    await pause(page);
    expect((await told(page)).filter((t) => t.includes("거부"))).toEqual([]);
  });
});
