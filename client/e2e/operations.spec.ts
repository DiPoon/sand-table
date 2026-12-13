// Execute two occupations, rally the army and temporarily detach one division.
import { expect, test, type Page } from "@playwright/test";
import { TaskKind, Wait } from "../src/gen/sandtable/v1/sandtable_pb";
import { applied, clickCell, pause, planned, pointAt, resume, settled, shot, startMatch, stroke } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8094" });

async function waitForPosts(page: Page) {
  await page.waitForFunction(() => {
    const s = window.sandtable.store;
    const army = s.army(2)!;
    const members = s.armyDivisions(2);
    return members.length > 0 && members.every((d) => d.post === d.province && army.front?.current.includes(d.post));
  });
}

test("tracking, automatic follow-up, rally, and direct division orders", async ({ page }) => {
  const { other, north, south, rear, first, second } = await startMatch(page);
  const front = { kind: TaskKind.TRACKING, original: [north, south], current: [north, south] };
  const queue = [
    { kind: TaskKind.OCCUPY, provinces: [first] },
    { kind: TaskKind.OCCUPY, provinces: [second] },
  ];
  const execute = page.getByRole("button", { name: "작전 실행" });

  await test.step("draw a front, then paint through it while paused", async () => {
    await page.keyboard.press("f");
    await expect(page.getByRole("button", { name: "연필" })).toHaveAttribute("aria-pressed", "true");
    await stroke(page, north, south);
    await expect(page.locator(".hint")).toContainText("추적 전선 2칸 미리보기");
    expect((await planned(page)).front).toBeNull();
    await page.mouse.up();
    expect(await planned(page)).toMatchObject({ front, queue: [] });
    await expect(page.locator(".held-front")).toContainText("추적 전선 · 2칸");
    await expect(page.locator(".queue li")).toHaveCount(0);
    await expect(execute).toBeDisabled();

    await page.keyboard.press("g");
    await expect(page.getByRole("button", { name: "브러시" })).toHaveAttribute("aria-pressed", "true");
    await pointAt(page, second);
    await expect(page.locator(".hint.invalid")).toContainText("이 군단의 전선에 닿아야 합니다");
    await clickCell(page, second);
    await expect(page.locator(".toast.error")).toContainText("전선에 닿아야 합니다");
    await stroke(page, south, first);
    await expect(page.locator(".hint")).toContainText("점령 1칸 미리보기");
    await expect(page.locator(".forecast")).toHaveText("예상 전선 3칸");
    await expect(page.locator(".queue li")).toHaveCount(0);
    await page.mouse.up();
    expect((await planned(page)).queue).toEqual(queue.slice(0, 1));

    // The second cell only touches the projected front after the first stroke.
    await pointAt(page, second);
    await expect(page.locator(".hint")).toContainText("점령 1칸 미리보기");
    await clickCell(page, second);
    await page.keyboard.press("Escape");
    await expect(page.locator(".forecast")).toHaveText("예상 전선 4칸");
    await expect(page.locator(".slots")).toHaveText("후속 예약 1 / 3");
    await expect(page.locator(".task-status")).toHaveText(["전송 · 적용 대기", "선행 명령 대기"]);
    await expect(execute).toBeEnabled();
    expect(await planned(page)).toMatchObject({ front, queue, running: false });
    expect(await applied(page)).toMatchObject({ front: null, queue: [] });
    await shot(page, "tracking-paused");
  });

  await test.step("apply the plan and hold the front until authorized", async () => {
    await resume(page);
    await waitForPosts(page);
    await pause(page);
    await settled(other);
    expect(await applied(page)).toMatchObject({ front, queue, wait: Wait.START, running: false });
    await expect(page.locator(".task-status").first()).toHaveText("작전 실행 대기");
    await expect(page.locator(".held-front")).toContainText("유지 중");
    const posts = await page.evaluate(() => window.sandtable.store.armyDivisions(2).map((d) => d.post));
    expect(new Set(posts)).toEqual(new Set(front.current));
    await shot(page, "awaiting-execution");

    // Check actual visible enemies so an empty list cannot make the fog test pass.
    const view = await other.evaluate(() => {
      const s = window.sandtable.store;
      return { armies: s.armies.map((a) => a.id), enemies: s.divisions.filter((d) => d.faction === 1) };
    });
    expect(view.armies).toEqual([4, 5, 6]);
    expect(view.enemies.length).toBeGreaterThan(0);
    for (const d of view.enemies) expect(d).toMatchObject({ own: false, army: 0, post: -1, planning: 0, path: [] });
    await shot(other, "other-faction");
  });

  await test.step("authorize once and track the front through each capture", async () => {
    // Listen to every delta. The second task may start and finish between two
    // browser frames on a slow machine, especially at the highest speed.
    const history = await page.evaluateHandle(() => {
      const s = window.sandtable.store;
      const ticks: { tick: number; ready: number; running: boolean; head?: number; front: number[]; advancing: boolean }[] = [];
      const stop = s.subscribe((change) => {
        if (change !== "delta") return;
        const a = s.army(2)!;
        ticks.push({
          tick: s.tick, ready: a.readyTick, running: a.running,
          head: a.queue[0]?.provinces[0], front: a.front!.current,
          advancing: s.armyDivisions(2).some((d) => d.path.length > 0),
        });
        if (!a.queue.length) stop();
      });
      return ticks;
    });
    await execute.click();
    await expect(page.getByRole("button", { name: "점령 승인됨" })).toBeDisabled();
    expect((await planned(page)).running).toBe(true);
    expect((await applied(page)).running).toBe(false);
    await resume(page);
    await page.waitForFunction(() => window.sandtable.store.army(2)!.queue.length === 0);
    await waitForPosts(page);
    await pause(page);
    const ticks = await history.jsonValue();
    const ready = ticks[0].tick + 4;
    expect(ticks[0]).toMatchObject({ ready, running: true, head: first });
    expect(ticks.filter((t) => t.tick < ready).every((t) => !t.advancing)).toBe(true);
    expect(ticks.some((t) => t.head === first && t.advancing)).toBe(true);
    expect(ticks.find((t) => t.head === second)).toMatchObject({ running: true, front: [north, south, first] });
    const current = [north, south, first, second];
    expect(await applied(page)).toMatchObject({ front: { ...front, current }, queue: [], running: false });
    expect(await page.evaluate((ids) => ids.map((p) => window.sandtable.store.provinces[p].controller), current)).toEqual([1, 1, 1, 1]);
    await expect(execute).toBeDisabled();
    await shot(page, "tracking-advanced");
  });

  await test.step("right-click to rally, then return to the same front", async () => {
    const held = (await applied(page)).front;
    await clickCell(page, rear, "right");
    const rally = [{ kind: TaskKind.RALLY, provinces: [rear] }];
    expect((await planned(page)).queue).toEqual(rally);
    await expect(page.locator(".task-name")).toContainText("집결 · Paeveld");
    await resume(page);
    await page.waitForFunction((p) => window.sandtable.store.armyDivisions(2).every((d) => d.post === p), rear);
    await pause(page);
    expect(await applied(page)).toMatchObject({ front: held, queue: rally });
    await expect(page.locator(".held-front")).toContainText("집결 중 유지 중단");
    await shot(page, "rally");
    await resume(page);
    await waitForPosts(page);
    await pause(page);
    expect(await applied(page)).toMatchObject({ front: held, queue: [] });
    await expect(page.locator(".held-front")).toContainText("유지 중");
  });

  await test.step("select a counter and recall only its direct order", async () => {
    const counter = await page.evaluate((p) => {
      const g = window.sandtable;
      const d = g.store.armyDivisions(2).find((d) => d.province === p && g.counterOf(d.id))!;
      return { id: d.id, name: d.name, ...g.counterOf(d.id)! };
    }, second);
    await page.mouse.click(counter.x, counter.y);
    await expect(page.locator(".panel h2")).toHaveText(counter.name);
    await expect(page.locator(".orders")).toBeHidden();
    await clickCell(page, rear, "right");
    await resume(page);
    await page.waitForFunction(({ id, rear }) => window.sandtable.store.division(id)?.path.at(-1) === rear, { id: counter.id, rear });
    await pause(page);
    await expect(page.locator(".panel")).toContainText("Paeveld");
    expect((await applied(page)).queue).toEqual([]);
    const moving = await page.evaluate(() => window.sandtable.store.armyDivisions(2).filter((d) => d.post === -1).map((d) => d.id));
    expect(moving).toEqual([counter.id]);
    await shot(page, "division-moving");
    await page.keyboard.press("s");
    await resume(page);
    await waitForPosts(page);
    await pause(page);
    await expect(page.locator(".panel")).toContainText("정지");
    expect(await page.evaluate((id) => window.sandtable.store.division(id)!.post, counter.id)).toBeGreaterThanOrEqual(0);
  });
});
