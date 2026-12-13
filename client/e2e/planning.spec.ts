// Compose a full plan while paused, check both views, then erase in mid-rally.
import { expect, test, type Page } from "@playwright/test";
import { TaskKind, Wait } from "../src/gen/sandtable/v1/sandtable_pb";
import { applied, clickCell, pause, planned, pointAt, resume, settled, shot, startMatch, stroke } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8097" });

// Read a patch of the painted province outside the order number. Sample the
// canvas directly so the legend changing its button state cannot pass this check.
async function land(page: Page, province: number) {
  await settled(page);
  return page.evaluate((p) => {
    const canvas = document.querySelector<HTMLCanvasElement>("canvas.map")!;
    const box = canvas.getBoundingClientRect();
    const site = window.sandtable.screenOf(p)!;
    const x = (site.x - box.left + 14) * canvas.width / box.width;
    const y = (site.y - box.top) * canvas.height / box.height;
    return Array.from(canvas.getContext("2d")!.getImageData(x, y, 5, 5).data);
  }, province);
}

test("fixed front, brush radius, projected fill and the reservation limit", async ({ page }) => {
  const { north, south, rear, first, second, east, west } = await startMatch(page);
  const targets = [first, west, east];
  // All remaining enemy land in this fixture connects to Teroundal. Derive
  // the expected set from the initial view independently of the fill tool.
  const mainland = await page.evaluate((taken) => {
    const s = window.sandtable.store;
    return s.static!.provinces
      .filter((p) => s.provinces[p.id].controller === 2 && !taken.includes(p.id))
      .map((p) => p.id);
  }, targets);
  expect(mainland.length).toBeGreaterThan(100);
  const front = { kind: TaskKind.FIXED, original: [north, south], current: [north, south] };
  const queue = [
    { kind: TaskKind.OCCUPY, provinces: targets },
    { kind: TaskKind.RALLY, provinces: [first] },
    { kind: TaskKind.TRACKING, provinces: [first] },
    { kind: TaskKind.OCCUPY, provinces: mainland },
  ];
  const pencil = page.getByRole("button", { name: "연필" });
  const kind = page.getByLabel("전선 유지 방식");
  const erase = page.getByRole("button", { name: /지우개/ });

  await test.step("reject a pencil stroke through foreign land and undo an unfinished stroke", async () => {
    await pencil.click();
    await kind.selectOption({ label: "고정 전선" });
    await stroke(page, south, first);
    await expect(page.locator(".hint.invalid")).toContainText("아군 영토에만 지정하세요");
    await page.mouse.up();
    await expect(page.locator(".toast.error")).toContainText("아군 영토에만 지정하세요");
    await stroke(page, south, north, south);
    await expect(page.locator(".hint.invalid")).toContainText("같은 칸을 되짚지 말고");
    await page.mouse.up();
    await stroke(page, north, south);
    await expect(page.locator(".hint")).toContainText("고정 전선 2칸 미리보기");
    await page.keyboard.press("Escape");
    await page.mouse.up();
    await expect(pencil).toHaveAttribute("aria-pressed", "false");
    expect(await planned(page)).toMatchObject({ front: null, queue: [] });
    await pencil.click();
    await stroke(page, north, south);
    await page.mouse.up();
    await expect(page.locator(".held-front .fixed")).toHaveText("고정 전선 · 2칸");
  });

  await test.step("paint only the hostile neighbours and rally on a future gain", async () => {
    await page.getByRole("button", { name: "브러시" }).click();
    await page.getByLabel("브러시 크기").selectOption({ label: "인접 1칸까지" });
    await pointAt(page, south);
    await expect(page.locator(".hint")).toContainText("점령 3칸 미리보기");
    await clickCell(page, south);
    expect((await planned(page)).queue).toEqual(queue.slice(0, 1));
    await expect(page.locator(".forecast")).toHaveText("예상 전선 2칸");

    const before = await land(page, first);
    await page.getByRole("button", { name: "예상 전황" }).click();
    await expect(page.locator(".projection-hint")).toBeVisible();
    expect(await land(page, first)).not.toEqual(before);
    expect(await page.evaluate((p) => window.sandtable.store.provinces[p].controller, first)).toBe(2);
    await shot(page, "projected-gains");
    await page.getByRole("button", { name: "실제 전황" }).click();
    expect(await land(page, first)).toEqual(before);

    // Another army cannot plan on the selected army's projected gains.
    await page.locator('.army[data-army="1"]').click();
    await clickCell(page, first, "right");
    await expect(page.locator(".toast.error").last()).toContainText("아군 영토에만 지정하세요");
    await expect(page.locator(".queue li")).toHaveCount(0);
    await page.locator('.army[data-army="2"]').click();
    await clickCell(page, first, "right");
    expect((await planned(page)).queue).toEqual(queue.slice(0, 2));
    await expect(page.locator(".task-name").last()).toContainText("집결 · Voustuwick");
  });

  await test.step("a rally keeps the fixed limit and a tracking front permits a second occupation", async () => {
    await page.keyboard.press("r");
    await expect(page.getByRole("button", { name: "채우기" })).toHaveAttribute("aria-pressed", "true");
    await pointAt(page, second);
    await expect(page.locator(".hint.invalid")).toContainText("고정 전선에는 점령 작전을 하나만 지정");
    await clickCell(page, second);
    await expect(page.locator(".toast.error").last()).toContainText("연속 작전은 추적 전선");
    await expect(page.locator(".toast.error")).toHaveCount(1);
    expect((await planned(page)).queue).toEqual(queue.slice(0, 2));
    await pencil.click();
    await kind.selectOption({ label: "추적 전선" });
    await clickCell(page, first);
    expect((await planned(page)).queue).toEqual(queue.slice(0, 3));
    await expect(page.locator(".forecast")).toHaveText("예상 전선 1칸");

    await page.getByRole("button", { name: "채우기" }).click();
    await pointAt(page, second);
    const preview = `점령 ${mainland.length}칸 미리보기`;
    await expect(page.locator(".hint")).toContainText(preview);
    // Releasing over friendly ground still sends the set locked on pointer down.
    await stroke(page, second, south);
    await expect(page.locator(".hint")).toContainText(preview);
    await expect(page.locator(".queue li")).toHaveCount(3);
    await shot(page, "fill-preview");
    await page.mouse.up();
    expect((await planned(page)).queue).toEqual(queue);
    await page.keyboard.press("Escape");
  });

  await test.step("keep the current order plus three reservations, in submission order", async () => {
    await expect(page.getByRole("listitem", { name: "현재 명령" })).toHaveCount(1);
    await expect(page.getByRole("listitem", { name: "후속 명령" })).toHaveCount(3);
    await expect(page.locator(".task-name")).toContainText([
      "점령 · 0/3칸", "집결 · Voustuwick", "추적 전선 · 1칸", `점령 · 0/${mainland.length}칸`,
    ]);
    await expect(page.locator(".slots")).toContainText("후속 예약 3 / 3");
    await expect(page.locator(".full")).toHaveText("예약 마감");
    await clickCell(page, rear, "right");
    await expect(page.locator(".toast.error").last()).toContainText("예약 한도에 도달");
    await page.getByLabel("군단장", { exact: true }).selectOption({ label: "Test Commander (Bold)" });
    await expect(page.locator(".temperament")).toHaveText("공격적");
    const pending = { commander: 1, front, queue, running: false };
    expect(await planned(page)).toMatchObject(pending);
    expect(await applied(page)).toMatchObject({ commander: 0, front: null, queue: [] });
    await shot(page, "reservations-full");

    // The server has accepted the orders but no simulation tick has applied them.
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await settled(page);
    await page.locator('.army[data-army="2"]').click();
    expect(await planned(page)).toMatchObject(pending);
    expect(await applied(page)).toMatchObject({ commander: 0, front: null, queue: [] });
    await expect(page.getByRole("button", { name: "작전 실행" })).toBeEnabled();
    await expect(page.locator(".queue li")).toHaveCount(4);
    await resume(page);
    await page.waitForFunction(() => window.sandtable.store.army(2)!.queue.length === 4);
    await pause(page);
    expect(await applied(page)).toMatchObject({ ...pending, wait: Wait.START });
    await expect(page.locator(".pending")).toHaveCount(0);
    await expect(page.locator(".task-status").first()).toHaveText("작전 실행 대기");
  });

  await test.step("hold the fixed line through capture and erase during the rally", async () => {
    await page.getByRole("button", { name: "작전 실행" }).click();
    await resume(page);
    await page.waitForFunction((p) => {
      const s = window.sandtable.store;
      return s.army(2)!.queue.length === 3 && s.armyDivisions(2).some((d) => d.post === p && d.path.length > 0);
    }, first);
    await pause(page);
    expect(await applied(page)).toMatchObject({ front, queue: queue.slice(1), running: true });
    await expect(page.locator(".slots")).toHaveText("후속 예약 2 / 3");
    await expect(page.locator(".held-front")).toContainText("집결 중 유지 중단");
    await shot(page, "fixed-rally");
    const locations = await page.evaluate(() => window.sandtable.store.armyDivisions(2).map((d) => d.province));
    await erase.click();
    const reset = { commander: 1, front: null, queue: [], running: false, readyTick: 0 };
    expect(await planned(page)).toMatchObject(reset);
    expect((await applied(page)).queue).toEqual(queue.slice(1));
    await expect(page.locator(".held-front")).toHaveText("전선 없음");
    await expect(page.locator(".queue li")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "작전 실행" })).toBeDisabled();
    await resume(page);
    await page.waitForFunction(() => window.sandtable.store.army(2)!.front === null);
    await pause(page);
    expect(await applied(page)).toMatchObject(reset);
    const divisions = await page.evaluate(() => window.sandtable.store.armyDivisions(2));
    expect(divisions.map((d) => d.province)).toEqual(locations);
    for (const d of divisions) expect(d).toMatchObject({ post: -1, path: [], progress: 0 });
    expect(await page.evaluate((ids) => ids.map((p) => window.sandtable.store.provinces[p].controller), targets)).toEqual([1, 1, 1]);
    await shot(page, "erased");
  });
});
