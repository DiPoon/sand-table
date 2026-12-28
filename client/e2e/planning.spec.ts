// Build orders while paused, then use a persistent occupation to cut off a real pocket.
import { expect, test } from "@playwright/test";
import { MissionKind, Stance, Wait } from "../src/gen/sandtable/v1/staff_pb";
import { advance, applied, clickCell, frontier, pause, planned, pointAt, redrawn, resume, settled, shot, startMatch, stroke } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8097" });

test("edit and restore a paused queue, then encircle and destroy a pocket", async ({ page }) => {
  const { north, south, rear, first, pocket, ring } = await startMatch(page);
  const tool = (kind: string) => page.locator(`.tool[data-tool="${kind}"]`);
  const edit = (index: number) => page.locator(`.task[data-index="${index}"] .edit`);
  const select = (id: number) => page.locator(`.army[data-army="${id}"]`).click();
  const execute = page.getByRole("button", { name: "작전 실행", exact: true });
  const cancel = page.locator(".army-actions .cancel");
  const initial = await page.evaluate(() => {
    const s = window.sandtable.store;
    const land = s.static!.provinces.filter((p) => s.static!.passable(p.id)).map((p) => p.id);
    const ours = (p: number) => s.provinces[p].controller === s.factionId;
    return { ours: land.filter(ours), enemy: land.filter((p) => !ours(p)) };
  });
  // The generated map has two nations: a destroy takes the other one, a front of our land every border.
  const [enemy, name] = await page.evaluate(() => {
    const s = window.sandtable.store;
    const f = s.static!.factions.find((f) => f.id !== s.factionId)!;
    return [f.id, f.name || f.key] as const;
  });
  const front = { kind: MissionKind.FRONT, targets: [], territory: [], borders: await frontier(page), nations: [], everyone: true, ports: expect.any(Array), coast: expect.any(Array), shore: false };
  const mainland = { kind: MissionKind.MAINLAND, targets: initial.enemy, territory: [], borders: [], nations: [enemy], everyone: false, ports: [], coast: [], shore: false };
  const sweep = { kind: MissionKind.SWEEP, targets: [], territory: initial.ours, borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false };
  const targets = [south, ...ring].sort((a, b) => a - b);
  const occupation = { kind: MissionKind.OCCUPY, targets, territory: [], borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false };

  await test.step("reserve a front and a mainland while seeing actual control only", async () => {
    await page.keyboard.press("r");
    await pointAt(page, first);
    await expect(page.locator(".hint")).toContainText(`${name} 본토 섬멸 · ${initial.enemy.length}칸`);
    await clickCell(page, first);
    await page.keyboard.press("f");
    await clickCell(page, south);
    // The same border from another province of ours is the same order: one is enough.
    await clickCell(page, north);
    expect((await planned(page)).queue).toEqual([mainland, front]);
    await page.keyboard.press("r");
    await clickCell(page, pocket);
    await page.keyboard.press("f");
    await clickCell(page, north);
    await page.keyboard.press("r");
    const full = [mainland, front, mainland, front];
    expect((await planned(page)).queue).toEqual(full);
    await expect(page.getByRole("listitem", { name: "현재 명령" })).toHaveCount(1);
    await expect(page.getByRole("listitem", { name: "후속 명령" })).toHaveCount(3);
    await expect(page.locator(".slots")).toContainText("후속 예약 3 / 3");
    await expect(page.locator(".full")).toHaveText("예약 마감");
    await clickCell(page, first);
    await expect(page.locator(".toast.error").last()).toContainText("예약 한도");
    expect((await planned(page)).queue).toEqual(full);
    await expect(page.getByRole("button", { name: "예상 전황" })).toHaveCount(0);

    // Replacing an earlier slot with a friendly sweep must leave all four intact.
    await edit(0).click();
    await clickCell(page, rear);
    await expect(page.locator(".toast.error").last()).toContainText("지속 임무");
    expect((await planned(page)).queue).toEqual(full);
    await edit(3).click();
    await page.keyboard.press("r");
    await clickCell(page, rear);
    expect((await planned(page)).queue).toEqual([mainland, front, mainland, sweep]);
    await page.locator(".append").click();
    await expect(page.locator(".toast.error").last()).toContainText("포위 지역 소탕");
    await shot(page, "full-mission-list");
  });

  await test.step("a paused plan survives a reload, with what the server has yet to apply", async () => {
    await page.getByLabel("군단장", { exact: true }).selectOption({ label: "Test Commander (Bold)" });
    await page.getByLabel("성향", { exact: true }).selectOption({ label: "공격적" });
    const orders = { queue: [mainland, front, mainland, sweep], orderIds: [1n, 2n, 3n, 4n], lastOrderId: 4n, running: false, stance: Stance.AGGRESSIVE };
    const pending = { ...orders, commander: 1 };
    await expect.poll(() => planned(page)).toMatchObject(pending);
    const plan = () => page.evaluate(() => window.sandtable.store.army(2)!);
    await expect.poll(plan).toMatchObject({ ...orders, commander: 0 });
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await settled(page);
    await select(2);
    expect(await planned(page)).toMatchObject(pending);
    expect(await plan()).toMatchObject({ ...orders, commander: 0 });
    await expect(page.getByLabel("성향", { exact: true })).toHaveValue(String(Stance.AGGRESSIVE));
    await advance(page);
    expect(await applied(page)).toMatchObject({ ...pending, wait: Wait.START });
    await expect(page.locator(".pending")).toHaveCount(0);
    await cancel.click();
    await select(3);
    await tool("destroy").click();
    await clickCell(page, first);
    await tool("front").click();
    await clickCell(page, south);
    expect((await planned(page, 3)).queue).toEqual([mainland, front]);
    await select(2);
  });

  await test.step("paint mixed territory, cancel an unfinished stroke, and erase only the occupation", async () => {
    await page.keyboard.press("g");
    await stroke(page, south, first);
    await expect(page.locator(".hint")).toContainText("지역 점령 · 2칸");
    await page.keyboard.press("Escape");
    await page.mouse.up();
    expect((await planned(page)).queue).toEqual([]);
    await tool("occupy").click();
    await page.getByLabel("브러시 크기").selectOption("2");
    await clickCell(page, south);
    const nearby = await page.evaluate((p) => {
      const st = window.sandtable.store.static!;
      return [p, ...st.neighbours[p].filter((q) => st.passable(q))].sort((a, b) => a - b);
    }, south);
    expect(nearby).toContain(first);
    expect(nearby).toContain(rear);
    expect((await planned(page)).queue[0].targets).toEqual(nearby);
    await page.getByRole("button", { name: "지우개" }).click();
    await clickCell(page, south);
    expect(await planned(page)).toMatchObject({ queue: [], orderIds: [], lastOrderId: 5n });
    expect((await planned(page, 3)).queue).toEqual([mainland, front]);
    // With the last province gone the brush is in hand again, for a new one.
    await expect(tool("occupy")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("button.brush")).toHaveAttribute("aria-pressed", "true");
    await page.getByLabel("브러시 크기").selectOption("1");
    for (const p of targets) await clickCell(page, p);
    expect(await planned(page)).toMatchObject({ queue: [occupation], orderIds: [6n], lastOrderId: 6n });
    await tool("front").click();
    await clickCell(page, south);
    await expect(page.locator(".toast.error").last()).toContainText("지역 점령은");
    expect((await planned(page)).queue).toEqual([occupation]);
    await execute.click();
    await advance(page, 6);
    expect(await applied(page)).toMatchObject({ running: true, queue: [occupation] });
    await edit(0).click();
    await clickCell(page, rear);
    expect((await planned(page)).queue[0].targets).toContain(rear);
    await page.locator(".erase").click();
    await clickCell(page, rear);
    await advance(page);
    expect(await applied(page)).toMatchObject({ running: true, queue: [occupation] });
    await shot(page, "occupation-ring");
  });

  await test.step("cut off Lewothsiark while other missions keep tracking the real border", async () => {
    await resume(page);
    await page.waitForFunction((ids) => {
      const s = window.sandtable.store;
      return ids.every((id) => s.provinces[id].controller === s.factionId);
    }, targets, { timeout: 45000 });
    await pause(page);
    expect(await applied(page)).toMatchObject({ running: true, queue: [occupation] });
    const tracked = (await applied(page, 3)).queue;
    expect(tracked[0].kind).toBe(MissionKind.MAINLAND);
    expect(tracked[0].targets).toContain(pocket);
    expect(tracked[0].targets).toEqual(initial.enemy.filter((p) => !ring.includes(p)));
    expect(tracked[1].borders).not.toEqual(front.borders);
    expect(tracked[1].borders.some((e) => e.hostile === pocket)).toBe(true);
    await select(1);
    await tool("destroy").click();
    await clickCell(page, rear);
    expect((await planned(page, 1)).queue).toMatchObject([{ kind: MissionKind.SWEEP, targets: [pocket] }]);
    await shot(page, "encircled");
  });

  await test.step("finish a pocket, automatically start its follow-up, and leave the friendly sweep dormant", async () => {
    await select(2);
    await cancel.click();
    await tool("destroy").click();
    await pointAt(page, pocket);
    await expect(page.locator(".hint")).toContainText(`${name} 포위 지역 섬멸 · 1칸`);
    await clickCell(page, pocket);
    await tool("occupy").click();
    await redrawn(page); // the tools may have taken another line from the map
    await clickCell(page, pocket);
    const hold = { ...occupation, targets: [pocket] };
    expect(await planned(page)).toMatchObject({
      queue: [{ kind: MissionKind.POCKET, targets: [pocket] }, hold], orderIds: [7n, 8n],
    });
    await execute.click();
    // Begin editing the queued occupation, then let the pocket fall while
    // holding down the brush. The original order moves from second to first.
    await edit(1).click();
    await stroke(page, rear);
    await expect(page.locator(".hint")).toContainText("지역 점령 · 2칸");
    await page.keyboard.press("Space");
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "false");
    // Before the next tick the server still reports the prior one-slot occupation.
    await page.waitForFunction((id) => {
      const s = window.sandtable.store;
      return s.provinces[id].controller === s.factionId && s.army(2)?.queue.length === 1;
    }, pocket, { timeout: 45000 });
    await page.keyboard.press("Space");
    await settled(page);
    expect(await applied(page)).toMatchObject({ queue: [hold], orderIds: [8n], running: true });
    await expect(edit(0)).toHaveAttribute("aria-pressed", "true");
    await page.mouse.up();
    const edited = { queue: [{ ...hold, targets: [rear, pocket] }], orderIds: [8n], lastOrderId: 8n, running: true };
    expect(await planned(page)).toMatchObject(edited);
    await advance(page);
    expect(await applied(page)).toMatchObject(edited);
    await select(1);
    expect((await applied(page, 1)).queue).toMatchObject([{ kind: MissionKind.SWEEP, targets: [] }]);
    await execute.click();
    await advance(page, 6);
    expect(await applied(page, 1)).toMatchObject({ running: true, wait: Wait.NO_TARGETS });
    await expect(page.locator(".task-status")).toContainText("소탕할 포위 지역 없음");
    await shot(page, "sweep-dormant");
  });
});
