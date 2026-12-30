// A division walks into the province it attacks and fights there, retreats to
// where it came from when its organization runs out, and waits before enemy land
// until it has 25% again, whichever order sends it (docs/rules.md sections 1
// to 4). On the sample map the 2nd Infantry attacks Jadewater, in the hills,
// out of Fallowfield.
import { expect, test } from "@playwright/test";
import { Halt } from "../src/gen/sandtable/v1/sandtable_pb";
import { Wait } from "../src/gen/sandtable/v1/staff_pb";
import { advance, applied, clickCell, join, pause, resume, shot } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8098) });

test("divisions fight inside the province they attack", async ({ page }) => {
  const other = await page.context().newPage();
  await join(page, "alice", "azure");
  await join(other, "bob", "crimson");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await pause(page);
  await page.locator(".speed", { hasText: "4" }).click();

  const { home, target, infantry, defender } = await page.evaluate(() => {
    const { static: st, divisions } = window.sandtable.store;
    const province = (key: string) => st!.provinces.find((p) => p.key === key)!.id;
    const division = (name: string) => divisions.find((d) => d.name === name)!.id;
    return {
      home: province("p06"), target: province("p10"),
      infantry: division("2nd Infantry"), defender: division("12th Infantry"),
    };
  });
  const counter = (on: typeof page, id: number) => on.evaluate((id) => window.sandtable.counterOf(id)!, id);
  const select = async (id: number) => {
    const at = await counter(page, id);
    await page.mouse.click(at.x, at.y);
  };
  const look = (id = infantry) => page.evaluate(({ id, target }) => {
    const s = window.sandtable.store;
    const d = s.division(id)!;
    return {
      at: d.province, path: d.path, progress: d.progress, halt: d.halt, from: d.enteredFrom,
      retreating: d.retreating, attacks: s.attacks(d), battle: s.provinces[target].inBattle,
      owner: s.provinces[target].controller,
    };
  }, { id, target });
  // Runs until the division is in the province, or on its way out of it.
  const reaches = async (id: number, p: number) => {
    await resume(page);
    await page.waitForFunction(([id, p]) => window.sandtable.store.division(id)!.province === p, [id, p], { timeout: 60_000 });
    await pause(page);
  };
  const status = page.locator(".panel .status-line").first();

  await test.step("it walks in first, and the fight is in the province it attacks", async () => {
    await select(infantry);
    await clickCell(page, target, "right");
    await advance(page, 3);
    expect(await look()).toMatchObject({ at: home, path: [target], attacks: false, battle: false, from: -1 });
    await reaches(infantry, target);
    expect(await look()).toMatchObject({ at: target, path: [], attacks: true, battle: true, from: home, owner: 2 });
    await expect(status).toHaveText("Jadewater 안에서 공격 중");
    // The sides stand apart in one cell; the attacker on the side it came from, the north.
    const [ours, theirs] = [await counter(page, infantry), await counter(page, defender)];
    expect(Math.abs(ours.x - theirs.x)).toBeLessThan(5);
    expect(theirs.y - ours.y).toBeGreaterThan(20);
    await shot(page, "engage-inside");
    // The defender's player sees the attacker in the cell too, but not where it came from.
    const seen = await other.evaluate((id) => {
      const s = window.sandtable.store;
      const d = s.division(id)!;
      return { at: d.province, attacks: s.attacks(d), from: d.enteredFrom, path: d.path };
    }, infantry);
    expect(seen).toEqual({ at: target, attacks: true, from: -1, path: [] });
    await shot(other, "engage-inside-defender");
  });

  await test.step("the province panel lists the two sides", async () => {
    await page.keyboard.press("Escape");
    const enemy = await counter(page, defender);
    await page.mouse.click(enemy.x, enemy.y);
    await expect(page.locator(".panel-here h3")).toHaveText(["방어 1", "공격 1"]);
    await shot(page, "engage-panel");
  });

  await test.step("it can be pulled out, and is under attack until it has left", async () => {
    await select(infantry);
    await page.keyboard.press("x");
    await advance(page, 2);
    expect(await look()).toMatchObject({ at: target, path: [home], battle: true, attacks: true });
    await expect(status).toContainText("Jadewater에서 물러나는 중");
    await shot(page, "engage-pulling-out");
    // Right-clicking the province it fights in calls that off.
    await clickCell(page, target, "right");
    await advance(page, 2);
    expect(await look()).toMatchObject({ at: target, path: [], progress: 0, battle: true });
  });

  await test.step("beaten, it retreats to where it came from", async () => {
    await resume(page);
    await page.waitForFunction((id) => window.sandtable.store.division(id)!.retreating, infantry, { timeout: 60_000 });
    await pause(page);
    expect(await look()).toMatchObject({ at: target, path: [home], attacks: false, owner: 2 });
    await shot(page, "engage-retreat");
    await reaches(infantry, home);
  });

  await test.step("right-clicking again and again does not send it before 25%", async () => {
    for (let i = 0; i < 3; i++) {
      await clickCell(page, target, "right");
      await advance(page, 3);
      expect(await look()).toMatchObject({ at: home, path: [target], progress: 0, halt: Halt.ORGANIZATION });
      await expect(status).toHaveText("Jadewater 앞에서 대기 · 사단 회복 중");
    }
    await shot(page, "engage-recovering");
    await resume(page);
    await page.waitForFunction((id) => window.sandtable.store.division(id)!.progress > 0, infantry);
    await pause(page);
    expect(await look()).toMatchObject({ halt: Halt.UNSPECIFIED, path: [target] });
    await clickCell(page, home, "right");
    await advance(page);
  });

  await test.step("a paused operation brings its divisions back", async () => {
    await page.locator('.army[data-army="1"]').click();
    await page.keyboard.press("g");
    await clickCell(page, target);
    await page.getByRole("button", { name: "작전 실행", exact: true }).click();
    const fighting = async () => {
      await resume(page);
      const id = await (await page.waitForFunction((p) => {
        const s = window.sandtable.store;
        return s.divisions.find((d) => d.own && d.province === p && s.attacks(d))?.id;
      }, target, { timeout: 60_000 })).jsonValue();
      await pause(page);
      return id!;
    };
    const id = await fighting();
    await page.getByRole("button", { name: "작전 중지", exact: true }).click();
    await advance(page, 2);
    const from = (await look(id)).from;
    expect(await look(id)).toMatchObject({ at: target, path: [from], battle: true });
    expect((await applied(page, 1)).wait).toBe(Wait.PAUSED);
    await shot(page, "engage-paused");
    await page.getByRole("button", { name: "작전 실행", exact: true }).click();
    await fighting();
  });

  await test.step("the winner owns the province at once", async () => {
    await resume(page);
    await page.waitForFunction((p) => {
      const s = window.sandtable.store;
      return s.provinces[p].controller === s.factionId;
    }, target, { timeout: 120_000 });
    await pause(page);
    const inside = await page.evaluate((p) => {
      const s = window.sandtable.store;
      return s.divisions.filter((d) => d.own && d.province === p && !s.attacks(d)).length;
    }, target);
    expect(inside).toBeGreaterThan(0);
    await shot(page, "engage-won");
  });
});
