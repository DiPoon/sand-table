// A division whose organization ran out waits before enemy land until it has 25%
// again, whichever order sends it (docs/rules.md section 2). On the sample map
// the 2nd Infantry attacks Jadewater, in the hills, until its attack breaks.
// Later it stands before Northgate, which nobody defends.
import { expect, test } from "@playwright/test";
import { Wait } from "../src/gen/sandtable/v1/sandtable_pb";
import { advance, applied, clickCell, join, pause, resume, shot } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8098" });

test("a broken division waits for its organization under every order", async ({ page }) => {
  const other = await page.context().newPage();
  await join(page, "alice", "azure");
  await join(other, "bob", "crimson");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await pause(page);
  await page.locator(".speed", { hasText: "3" }).click();

  const ids = await page.evaluate(() => {
    const { static: st, divisions } = window.sandtable.store;
    const province = (key: string) => st!.provinces.find((p) => p.key === key)!.id;
    const division = (name: string) => divisions.find((d) => d.name === name)!.id;
    return { home: province("p06"), target: province("p10"), infantry: division("2nd Infantry"), armored: division("1st Armored") };
  });
  const { home, target, infantry, armored } = ids;
  const select = async (id: number) => {
    const at = await page.evaluate((id) => window.sandtable.counterOf(id)!, id);
    await page.mouse.click(at.x, at.y);
  };
  const look = () => page.evaluate(({ infantry, target }) => {
    const s = window.sandtable.store;
    const d = s.division(infantry)!;
    return {
      org: d.org, path: d.path, recovering: d.recovering, attacking: s.attackTarget(d),
      battle: s.provinces[target].inBattle,
      enemy: s.divisionsIn(target).reduce((n, e) => n + e.strength, 0),
    };
  }, { infantry, target });
  const broken = () => page.waitForFunction((id) => {
    const d = window.sandtable.store.division(id)!;
    return d.path.length === 0 && d.org < 100;
  }, infantry, { timeout: 60_000 });
  const status = page.locator(".panel .status-line");

  await test.step("attack until the organization runs out", async () => {
    await select(armored);
    await clickCell(page, home, "right");
    await select(infantry);
    await clickCell(page, target, "right");
    await advance(page);
    expect(await look()).toMatchObject({ attacking: target, recovering: false });
    await expect(status).toHaveText("Jadewater 공격 중");
    await resume(page);
    await broken();
    await pause(page);
    expect((await look()).battle).toBe(false);
  });

  await test.step("right-clicking again and again hurts nobody", async () => {
    const { enemy } = await look();
    let now = await look();
    while (now.org < 200) {
      await clickCell(page, target, "right");
      await advance(page, 3);
      now = await look();
      expect(now).toMatchObject({ path: [target], recovering: true, battle: false });
      expect(now.attacking).toBeUndefined();
      expect(now.enemy).toBeGreaterThanOrEqual(enemy);
      await expect(status).toHaveText("Jadewater 앞에서 대기 · 사단 회복 중");
      if (now.org < 100) await shot(page, "recovery-waiting");
    }
  });

  await test.step("the attack starts by itself at 25%", async () => {
    await resume(page);
    await page.waitForFunction((id) => !window.sandtable.store.division(id)!.recovering, infantry);
    await pause(page);
    expect(await look()).toMatchObject({ attacking: target, battle: true });
    await expect(status).toHaveText("Jadewater 공격 중");
    await shot(page, "recovery-attacking");
    await resume(page);
    await broken();
    await pause(page);
  });

  await test.step("a corps attacks with the divisions that are fit", async () => {
    await page.locator('.army[data-army="1"]').click();
    await clickCell(page, target, "right");
    await advance(page);
    expect(await look()).toMatchObject({ recovering: true, battle: true });
    expect((await look()).attacking).toBeUndefined();
    expect(await page.evaluate((id) => {
      const s = window.sandtable.store;
      return s.attackTarget(s.division(id)!);
    }, armored)).toBe(target);
    expect((await applied(page, 1)).wait).toBe(Wait.PARTIAL);
    await expect(page.locator(".order-summary")).toContainText("나머지는 회복 중");
    await shot(page, "recovery-corps");
  });

  await test.step("an occupation leaves the worn division out of the attack", async () => {
    await page.locator(".army-actions .cancel").click();
    await page.keyboard.press("g");
    await clickCell(page, target);
    await page.getByRole("button", { name: "작전 실행", exact: true }).click();
    await advance(page, 6);
    expect(await look()).toMatchObject({ path: [], recovering: false, battle: true });
    expect((await look()).org).toBeLessThan(250);
    await shot(page, "recovery-occupation");
  });

  await test.step("a worn division does not enter undefended enemy land either", async () => {
    const owner = (p: number) => page.evaluate((p) => window.sandtable.store.provinces[p].controller, p);
    const ours = await page.evaluate(() => window.sandtable.store.factionId);
    const holds = (p: number) => page.waitForFunction((p) => {
      const s = window.sandtable.store;
      return s.provinces[p].controller === s.factionId;
    }, p, { timeout: 60_000 });
    await resume(page);
    await holds(target);
    await pause(page);
    await page.locator(".army-actions .cancel").click();
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    const [ironbridge, northgate] = await page.evaluate(() => ["p09", "p14"].map((key) =>
      window.sandtable.store.static!.provinces.find((p) => p.key === key)!.id));
    await select(infantry);
    await clickCell(page, target, "right");
    await resume(page);
    await page.waitForFunction(([id, p]) => window.sandtable.store.division(id)!.province === p, [infantry, target]);
    await pause(page);
    // Wear it out against the full division in Ironbridge.
    await clickCell(page, ironbridge, "right");
    await advance(page);
    await resume(page);
    await broken();
    await pause(page);
    await clickCell(page, northgate, "right");
    await advance(page, 5);
    expect(await look()).toMatchObject({ path: [northgate], recovering: true });
    expect(await page.evaluate((id) => window.sandtable.store.division(id)!.progress, infantry)).toBe(0);
    await expect(status).toHaveText("Northgate 앞에서 대기 · 사단 회복 중");
    expect(await owner(northgate)).not.toBe(ours);
    await shot(page, "recovery-empty");
    await resume(page);
    await holds(northgate);
    await pause(page);
    expect(await page.evaluate((id) => window.sandtable.store.division(id)!.province, infantry)).toBe(northgate);
  });
});
