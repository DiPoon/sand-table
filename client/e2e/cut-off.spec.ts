// The X key on a division that fights in enemy land and has lost its way out,
// while the match runs. On the sample map the 2nd Infantry attacks Jadewater out
// of Fallowfield, the only province of its side next to it, and the enemy walks
// into Fallowfield behind it. Played twice: the player sends the division, and
// in the next match its corps does. X takes back what was ordered to the division
// itself and gives it back to its corps (docs/operations.md section 5.6): it never
// leaves an order of its own behind.
import { fromBinary } from "@bufbuild/protobuf";
import { expect, type Page, test } from "@playwright/test";
import { ClientMessageSchema } from "../src/gen/sandtable/v1/sandtable_pb";
import { clickCell, join, pause, resume } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8104) });

test("a division with no way out fights on, and forgets where it was to go next", async ({ page }) => {
  // What the page sends to move its divisions.
  const marches: number[] = [];
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => {
    const { msg } = fromBinary(ClientMessageSchema, payload as Buffer);
    if (msg.case === "command" && (msg.value.cmd.case === "marchDivision" || msg.value.cmd.case === "haltDivision")) {
      marches.push(msg.value.cmd.value.divisionId);
    }
  }));
  const other = await page.context().newPage();
  await join(page, "alice", "azure");
  await join(other, "bob", "crimson");
  const start = async () => {
    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
    await page.locator(".speed", { hasText: "3" }).click();
    if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
  };
  await start();

  const { home, target, next, way, infantry, defender, raider, first } = await page.evaluate(() => {
    const { static: st, divisions } = window.sandtable.store;
    const province = (key: string) => st!.provinces.find((p) => p.key === key)!.id;
    const division = (name: string) => divisions.find((d) => d.name === name)!.id;
    return {
      home: province("p06"), target: province("p10"), next: province("p14"), way: province("p07"),
      infantry: division("2nd Infantry"), defender: division("12th Infantry"), raider: division("13th Infantry"),
      first: division("1st Infantry"),
    };
  });
  const select = async (on: Page, id: number) => {
    const at = await on.evaluate((id) => window.sandtable.counterOf(id)!, id);
    await on.mouse.click(at.x, at.y);
    await expect.poll(() => on.evaluate(() => [...window.sandtable.selected])).toEqual([id]);
  };
  const queue = async (on: Page, province: number) => {
    await on.keyboard.down("Shift");
    await clickCell(on, province, "right");
    await on.keyboard.up("Shift");
  };
  const look = () => page.evaluate(({ infantry, home, target }) => {
    const s = window.sandtable.store;
    const d = s.division(infantry)!;
    return {
      at: d.province, path: d.path, waypoints: d.waypoints, attacks: s.attacks(d),
      home: s.provinces[home].controller, battle: s.provinces[target].inBattle,
    };
  }, { infantry, home, target });

  const ticks = async (n: number) => {
    const at = await page.evaluate(() => window.sandtable.store.tick);
    await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
  };
  const reaches = (on: Page, id: number, p: number) =>
    on.waitForFunction(([id, p]) => window.sandtable.store.division(id)?.province === p, [id, p], { timeout: 60_000 });

  /** The raider waits in the next province while `attack` sends the infantry, and walks in behind it. */
  const cutOff = async (attack: () => Promise<void>, waypoints: number[]) => {
    await select(other, raider);
    await clickCell(other, way, "right");
    await reaches(other, raider, way);
    await attack();
    await page.waitForFunction((id) => window.sandtable.store.division(id)!.path.length > 0, infantry);
    // Both walk ten ticks. The raider sets out three later, when the other has not
    // left yet, and arrives when it has: too soon would be a battle for Fallowfield,
    // too late the end of the one in Jadewater.
    await ticks(3);
    await clickCell(other, home, "right");
    await expect.poll(look, { timeout: 60_000 }).toEqual({ at: target, path: [], waypoints, attacks: true, home: 2, battle: true });
    await select(other, defender);
  };
  /** The defender leaves. The winner stays where it won. */
  const winAndStay = async () => {
    await clickCell(other, next, "right");
    await expect.poll(async () => (await look()).attacks, { timeout: 60_000 }).toBe(false);
    await ticks(5);
    expect(await look()).toMatchObject({ at: target, path: [], waypoints: [] });
  };
  const noWayOut = page.locator(".toast", { hasText: "물러날 곳이 없어 계속 싸웁니다" });

  await cutOff(async () => {
    await select(page, infantry);
    await clickCell(page, target, "right");
    await queue(page, next);
  }, [next]);

  await page.keyboard.press("x");
  await expect(noWayOut).toBeVisible();
  await expect.poll(async () => (await look()).waypoints).toEqual([]);
  expect(await look()).toMatchObject({ at: target, path: [], attacks: true, battle: true });

  // Pressed again, there is nothing left to take back, and nothing is ordered: a
  // division that pulls out as soon as it can must not be told to stay.
  const told = marches.length;
  await page.keyboard.press("x");
  await ticks(2);
  expect(marches.slice(told).filter((id) => id === infantry)).toEqual([]);

  await winAndStay();

  // The next match. The infantry is a corps of its own, and the corps attacks.
  await other.locator(".surrender").click();
  await other.getByRole("button", { name: "항복합니다" }).click();
  await page.locator(".result .primary").click();
  await other.getByRole("button", { name: "닫고 대기실로" }).click();
  await start();
  await cutOff(async () => {
    await select(page, infantry);
    await page.keyboard.press("Control+2");
    await page.locator(".army[data-army]", { hasText: "제2군단" }).click();
    await clickCell(page, target, "right");
  }, []);

  // While paused, the player queues a move of its own and calls it off. The
  // division is its corps' again, and fights on for it.
  const forCorps = page.locator(".toast", { hasText: "군단의 작전으로 싸우는 중" });
  const post = () => page.evaluate((id) => window.sandtable.store.division(id)!.post, infantry);
  await pause(page);
  await select(page, infantry);
  await queue(page, next);
  await expect.poll(async () => (await look()).path).toEqual([next]);
  await page.keyboard.press("x");
  await expect(forCorps).toBeVisible();
  await expect.poll(look).toEqual({ at: target, path: [], waypoints: [], attacks: true, home: 2, battle: true });
  expect(await post()).toBe(target);
  await resume(page);
  await ticks(2);
  expect(await look()).toEqual({ at: target, path: [], waypoints: [], attacks: true, home: 2, battle: true });
  await winAndStay();

  // The way back is opened: the raider leaves Fallowfield and the 1st Infantry walks
  // in. Supplied again, the infantry gets its organization back. A quarter is enough to
  // attack, but not to still be in the battle once everything below has been looked at.
  await select(other, raider);
  await clickCell(other, way, "right");
  await select(page, first);
  await clickCell(page, home, "right");
  await expect.poll(async () => (await look()).home, { timeout: 60_000 }).toBe(1);
  await page.waitForFunction((id) => {
    const s = window.sandtable.store;
    const d = s.division(id)!;
    return d.org * 10 >= s.static!.unitTypes[d.type].maxOrg * 9;
  }, infantry, { timeout: 60_000 });
  // The corps goes on to where the defender went. There is a way back this time,
  // and the division still does not leave the battle its corps sent it to.
  await page.locator(".army[data-army]", { hasText: "제2군단" }).click();
  await clickCell(page, next, "right");
  await expect.poll(look, { timeout: 60_000 }).toMatchObject({ at: next, attacks: true });
  await pause(page);
  await select(page, infantry);
  await queue(page, target);
  await expect.poll(async () => (await look()).path).toEqual([target]);
  await page.keyboard.press("x");
  await expect(forCorps.first()).toBeVisible();
  await expect.poll(look).toMatchObject({ at: next, path: [], waypoints: [], attacks: true });
  await resume(page);
  await ticks(2);
  expect(await look()).toMatchObject({ at: next, path: [], waypoints: [], attacks: true });
  // Once a tick has passed, X again changes nothing: the fight is still its corps'.
  await page.keyboard.press("x");
  await ticks(2);
  expect(await look()).toMatchObject({ at: next, path: [], waypoints: [], attacks: true });
  expect(await post()).toBe(next);
});
