// Operate a field army and its corps in a live, two-player generated match.
import { expect, test } from "@playwright/test";
import { MissionKind, Wait } from "../src/gen/sandtable/v1/staff_pb";
import { advance, applied, clickCell, frontier, pause, planned, pointAt, resume, settled, shot, startMatch } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8094) });

test("field army sectors, stopped corps, and direct orders at all three levels", async ({ page }) => {
  const { other, north, south, rear, first } = await startMatch(page);
  const execute = page.getByRole("button", { name: "작전 실행", exact: true });
  const stop = page.getByRole("button", { name: "작전 중지", exact: true });
  const cancel = page.locator(".army-actions .cancel");
  const corps = (id: number) => page.locator(`.army[data-army="${id}"]`);
  const borders = await frontier(page);
  // The generated map has two nations: a front told on either side is the same border.
  const name = await page.evaluate(() => {
    const s = window.sandtable.store;
    const f = s.static!.factions.find((f) => f.id !== s.factionId)!;
    return f.name || f.key;
  });
  const front = { kind: MissionKind.FRONT, borders, targets: [], territory: [], nations: [], everyone: true, shore: false };
  const posts = [...new Set(borders.map((b) => b.friendly))];
  let field = 0;

  await test.step("click any cell of our land, far from the border too, to take every hostile border, including unmanned sectors", async () => {
    await page.keyboard.press("f");
    await expect(page.getByRole("button", { name: "전선", exact: true })).toHaveAttribute("aria-pressed", "true");
    await pointAt(page, first);
    await expect(page.locator(".hint")).toContainText(`${name} 전선 · 국경 ${posts.length}칸`);
    for (const p of [north, rear]) {
      await pointAt(page, p);
      await expect(page.locator(".hint")).toContainText(`국경과 해안 전선 · 국경 ${posts.length}칸, 값진 항구 1곳, 나머지 해안 `);
    }
    await clickCell(page, rear);
    expect((await planned(page)).queue).toMatchObject([front]);
    expect((await applied(page)).queue).toMatchObject([front]); // the plan does not wait for a tick
    expect(borders.filter((e) => e.friendly === north).length).toBeGreaterThan(1);
    expect(posts.length).toBeGreaterThan(10);
    await expect(page.locator(".task-status")).toContainText("사단 없는 곳");
    await expect(page.locator(".legend")).toContainText("사단 미배치");
    await expect(execute).toBeEnabled();
    await advance(page);
    expect(await applied(page)).toMatchObject({ queue: [front], wait: Wait.START, running: false });
    await expect(page.locator(".task-status")).toContainText("작전 실행 대기");
    await settled(other);
    const view = await other.evaluate(() => {
      const s = window.sandtable.store;
      return { armies: s.armies.map((a) => a.id), enemies: s.divisions.filter((d) => !d.own) };
    });
    expect(view.armies).toEqual([4, 5, 6]);
    expect(view.enemies.length).toBeGreaterThan(0);
    for (const d of view.enemies) expect(d).toMatchObject({ own: false, army: 0, post: -1, path: [] });
    await shot(page, "front-awaiting-start");
  });

  await test.step("start, then stop deployments without losing responsibility", async () => {
    await execute.click();
    expect((await applied(page)).running).toBe(true);
    // Its divisions have their ways at once, and the server learns of them when the match goes on.
    const ways = () => page.evaluate(() => {
      const divisions = window.sandtable.store.armyDivisions(2);
      return { planned: divisions.filter((d) => d.path.length).length, served: divisions.filter((d) => d.walk.path.length).length };
    });
    expect(await ways()).toMatchObject({ planned: expect.any(Number), served: 0 });
    expect((await ways()).planned).toBeGreaterThan(0);
    await advance(page);
    expect((await ways()).served).toBeGreaterThan(0);
    expect(await applied(page)).toMatchObject({ running: true });
    const assigned = await page.evaluate(() => window.sandtable.store.armyDivisions(2).map((d) => d.post));
    expect(assigned.some((p) => p >= 0)).toBe(true);
    const { ports } = (await applied(page)).queue[0]; // a share of them goes to the port
    expect(assigned.every((p) => p < 0 || posts.includes(p) || ports.includes(p))).toBe(true);
    await stop.click();
    await advance(page);
    expect(await applied(page)).toMatchObject({ queue: [front], running: false, wait: Wait.PAUSED });
    expect(await page.evaluate(() => window.sandtable.store.armyDivisions(2).every((d) => !d.path.length))).toBe(true);
    await expect(page.locator(".task-status")).toContainText("중지됨");
  });

  await test.step("create a field army and attach another corps while the first retains its stopped mission", async () => {
    await page.locator(".create-field").click();
    await expect(page.locator(".field-army")).toHaveCount(1);
    field = (await applied(page)).parent;
    expect(field).toBeGreaterThan(0);
    await expect(corps(field)).toContainText("야전군");
    await corps(1).click();
    await page.getByLabel("소속 야전군").selectOption(String(field));
    expect((await planned(page, 1)).parent).toBe(field);
    await corps(field).click();
    await expect(page.locator(".commander")).toBeHidden();
    await page.keyboard.press("f");
    await clickCell(page, south);
    await execute.click();
    await advance(page, 6);
    const assigned = await applied(page, field);
    expect(assigned).toMatchObject({ field: true, running: true, queue: [front] });
    const held = [...posts, ...assigned.due].sort((a, b) => a - b);
    expect(assigned.sectors.map((s) => s.province).sort((a, b) => a - b)).toEqual(held);
    expect(assigned.sectors.every((s) => s.corps === 1)).toBe(true);
    expect(await applied(page)).toMatchObject({ parent: field, wait: Wait.PAUSED, queue: [front] });
    await settled(other);
    expect(await other.evaluate((id) => window.sandtable.store.army(id), field)).toBeUndefined();
  });

  await test.step("release the stopped corps, adjust one actual sector and restore automatic allocation", async () => {
    await corps(2).click();
    await cancel.click();
    await advance(page);
    expect(new Set((await applied(page, field)).sectors.map((s) => s.corps))).toEqual(new Set([1, 2]));
    await corps(field).click();
    const choose = page.getByLabel("담당 군단");
    const current = (await applied(page, field)).sectors.find((s) => s.province === north)!.corps;
    const corpsId = current === 1 ? 2 : 1;
    await choose.selectOption(String(corpsId));
    await clickCell(page, north);
    const pin = { province: north, corps: corpsId };
    expect((await planned(page, field)).pins).toEqual([pin]);
    await advance(page);
    expect((await applied(page, field)).sectors).toContainEqual(pin);
    await expect(page.locator(".legend")).toContainText("수동 지정");
    await shot(page, "field-assigned");
    await choose.selectOption("0");
    await clickCell(page, north);
    await advance(page);
    expect((await applied(page, field)).pins).toEqual([]);
  });

  await test.step("manual division orders take priority and can be recalled independently", async () => {
    await corps(2).click();
    const counter = await page.evaluate((rear) => {
      const g = window.sandtable;
      for (const d of g.store.armyDivisions(2)) {
        const at = g.counterOf(d.id);
        if (d.province === rear || !at || !(document.elementFromPoint(at.x, at.y) instanceof HTMLCanvasElement)) continue;
        return { id: d.id, name: d.name, ...at };
      }
      throw new Error("no visible 2nd Army counter");
    }, rear);
    await page.mouse.click(counter.x, counter.y);
    await expect(page.locator(".panel h2")).toHaveText(counter.name);
    await expect(page.locator(".orders")).toBeHidden();
    await clickCell(page, rear, "right");
    await advance(page);
    const d = await page.evaluate((id) => window.sandtable.store.division(id)!, counter.id);
    expect(d.path.at(-1)).toBe(rear);
    expect(d.post).toBe(-1);
    await page.keyboard.press("x");
    await resume(page);
    await page.waitForFunction((id) => window.sandtable.store.division(id)!.post >= 0, counter.id, { timeout: 15000 });
    await pause(page);
    expect((await applied(page, field)).queue).toMatchObject([front]);
  });

  await test.step("a right-click stops only the selected organization's operations, and keeps them", async () => {
    await corps(2).click();
    await page.keyboard.press("g");
    await clickCell(page, north);
    await advance(page);
    await corps(field).click();
    await clickCell(page, first, "right"); // hostile destination
    expect(await planned(page, field)).toMatchObject({ queue: [front], running: false, destination: first });
    await advance(page);
    expect(await applied(page, field)).toMatchObject({ queue: [front], running: false, destination: first });
    expect((await applied(page)).queue).toMatchObject([{ kind: MissionKind.OCCUPY, targets: [north] }]);
    expect(await page.evaluate((p) => window.sandtable.store.armyDivisions(1).some((d) => d.path.at(-1) === p), first)).toBe(true);
    await shot(page, "field-direct");
    await cancel.click();
    await corps(2).click();
    await page.getByLabel("소속 야전군").selectOption("0");
    await clickCell(page, rear, "right");
    const gathering = { queue: [{ kind: MissionKind.OCCUPY, targets: [north] }], running: false, parent: 0, destination: rear };
    expect(await planned(page)).toMatchObject(gathering);
    await advance(page);
    expect(await applied(page)).toMatchObject(gathering);
    // The cheapest way back for some crosses the enemy, but all keep to our own land.
    const routes = await page.evaluate((to) => {
      const { static: st, provinces, factionId, armyDivisions } = window.sandtable.store;
      const ours = (p: number) => provinces[p].controller === factionId;
      const cheapest = (from: number) => {
        const cost = new Map([[from, 0]]);
        const previous = new Map<number, number>();
        const open = new Set([from]);
        while (open.size) {
          const here = [...open].reduce((a, b) => (cost.get(b)! < cost.get(a)! ? b : a));
          open.delete(here);
          for (const next of st!.neighbours[here]) {
            const step = st!.passable(next) ? st!.stepCost(here, next) : undefined;
            if (step === undefined || cost.get(here)! + step >= (cost.get(next) ?? Infinity)) continue;
            cost.set(next, cost.get(here)! + step);
            previous.set(next, here);
            open.add(next);
          }
        }
        const path = [to];
        while (path[0] !== from) path.unshift(previous.get(path[0])!);
        return path;
      };
      return armyDivisions.call(window.sandtable.store, 2).filter((d) => d.path.length)
        .map((d) => ({ name: d.name, path: d.path, home: d.path.every(ours), tempted: !cheapest(d.province).every(ours) }));
    }, rear);
    expect(routes.length).toBeGreaterThan(0);
    for (const route of routes) expect(route).toMatchObject({ home: true });
    expect(routes.some((route) => route.tempted)).toBe(true);
    await shot(page, "corps-falls-back");
    await corps(field).click();
    await page.locator(".disband-field").click();
    await advance(page);
    await expect(corps(field)).toHaveCount(0);
    expect((await applied(page, 1)).parent).toBe(0);
    expect((await applied(page)).destination).toBe(rear);
    await shot(page, "field-disbanded");
  });
});
