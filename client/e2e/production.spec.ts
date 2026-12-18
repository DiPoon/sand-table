// The production list on the map of Europe (issue #54, issue #46 piece D), while the match runs: the
// lines are switched, dragged and kept over a reload, each says what it gets or why it gets nothing,
// and with nothing but the list and the orders to the corps Italy fills its fronts, widens its
// railways and builds for 650 ticks. Screenshots go to test-results/screens.

import { fromBinary } from "@bufbuild/protobuf";
import { expect, type Page, test } from "@playwright/test";
import { ClientMessageSchema, WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { ProductionKind } from "../src/gen/sandtable/v1/staff_pb";
import { applied, clickCell, join, pause, redrawn, resume } from "./army-match";

test.use({ baseURL: process.env.SANDTABLE_URL ?? "http://127.0.0.1:8109", viewport: { width: 1280, height: 800 } });

/** The line numbers what the staff gives from here (line.ts); what the player sends is numbered from 1. */
const LINE_SEQ = 2 ** 31;
const ECONOMY = ["build", "buildRail", "raise", "pauseWorks", "cancelWorks", "prioritize", "resetPriority"];

/** The commands of the economy a page sends: the player's, and the staff's. */
function listen(page: Page) {
  const sent = { hand: [] as string[], list: [] as string[] };
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => {
    const { msg } = fromBinary(ClientMessageSchema, payload as Buffer);
    if (msg.case !== "command") return;
    const kind = msg.value.cmd.case ?? "";
    if (ECONOMY.includes(kind)) (msg.value.clientSeq < LINE_SEQ ? sent.hand : sent.list).push(kind);
  }));
  return sent;
}

const line = (page: Page, key: string) => page.locator(`.claim[data-line="${key}"]`);
const status = (page: Page, key: string) => line(page, key).locator(".line-status");
/** What stands beside the name: the amount it gets, or that it is off or done. */
const beside = (page: Page, key: string) => line(page, key).locator(".claim-received");
const order = (page: Page) => page.locator(".claim.line").evaluateAll((all) => all.map((li) => (li as HTMLElement).dataset.line));
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
const ticks = async (page: Page, n: number) => {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n, { timeout: 120_000 });
};

async function shot(page: Page, name: string) {
  await page.mouse.move(640, 8);
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/production-${name}.png` });
}

/** What the player's side has. */
const holdings = (page: Page) => page.evaluate((rail) => {
  const s = window.sandtable.store;
  const own = s.provinces.filter((p) => p.own);
  return {
    tick: s.tick,
    divisions: s.divisions.filter((d) => d.own).length,
    factories: own.reduce((n, p) => n + p.factory, 0),
    rails: s.rails.filter((r) => r.flow !== undefined).reduce((n, r) => n + r.level, 0),
    widening: s.works.filter((w) => w.kind === rail).length,
  };
}, WorkKind.RAIL);

/** Presses on the grip of a line, holds it over some ticks, and lets go above another line. */
async function drag(page: Page, key: string, onto: string) {
  const grip = (await line(page, key).locator(".grip").boundingBox())!;
  const to = (await line(page, onto).boundingBox())!;
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
  await page.mouse.down();
  await ticks(page, 5);
  await page.mouse.move(grip.x + 4, to.y + 6, { steps: 6 });
  await ticks(page, 5);
  await expect(line(page, onto)).toHaveClass(/drop-before/);
}

/** How much of each division of the line is paid for, in percent, from the top. */
const paid = (page: Page) => line(page, "raise").locator(".job")
  .evaluateAll((all) => all.map((li) => parseFloat(li.querySelector<HTMLElement>(".meter-fill")!.style.width)));

/** Cancels or puts first the n-th division of the line; one that has taken something is asked about. */
async function pressOnRaise(page: Page, n: number, button: string) {
  await line(page, "raise").locator(".job").nth(n).locator(button).click();
  const yes = page.locator(".confirm .danger");
  if (await yes.isVisible()) await yes.click();
}

/**
 * The match stands still on a division that the list has begun and that is far from ready. One nearly
 * ready may be done before the next click, and one that has taken nothing the list may take back.
 */
async function pauseOnRaise(page: Page): Promise<number> {
  for (;;) {
    await pause(page);
    const n = (await paid(page)).findIndex((share) => share > 0 && share < 60);
    if (n >= 0) return n;
    await resume(page);
    await ticks(page, 5);
  }
}

test("Italy lives off the production list", async ({ page }) => {
  test.setTimeout(240_000);
  const sent = listen(page);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator('.mapmodes button[data-mode="economy"]').click();
  const standard = ["fighting", "resting", "manual", "front", "connect", "rails", "stock", "factories", "raise"];

  await test.step("1: nine lines in their first order, and what can be switched is off", async () => {
    expect(await order(page)).toEqual(standard);
    for (const key of standard.slice(3)) {
      await expect(line(page, key).locator(".switch")).not.toBeChecked();
      await expect(beside(page, key)).toHaveText("꺼짐");
    }
    await expect(page.locator(".claim.line .switch:enabled")).toHaveCount(6);
    await shot(page, "1-first");
    await page.locator(".speed", { hasText: "5" }).click();
    await ticks(page, 30);
    expect(sent).toEqual({ hand: [], list: [] });
  });

  await test.step("1: a line is dragged while the match runs, and everything is kept over a reload", async () => {
    await line(page, "stock").locator(".switch").click();
    await line(page, "stock").getByLabel("얼마까지").selectOption("10%");
    await drag(page, "raise", "connect");
    await page.screenshot({ path: "test-results/screens/production-1-dragging.png" });
    await page.mouse.up();
    const moved = ["fighting", "resting", "manual", "front", "raise", "connect", "rails", "stock", "factories"];
    expect(await order(page)).toEqual(moved);
    await ticks(page, 10);
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    expect(await order(page)).toEqual(moved);
    await expect(line(page, "stock").locator(".switch")).toBeChecked();
    await expect(line(page, "stock").getByLabel("얼마까지")).toHaveValue("100");
    await expect(line(page, "factories").locator(".switch")).not.toBeChecked();
    // The only player left for a moment: the match stands still.
    await resume(page);
    // Escape gives up a drag.
    await drag(page, "raise", "fighting");
    await page.keyboard.press("Escape");
    await page.mouse.up();
    expect(await order(page)).toEqual(moved);
  });

  await test.step("2: a line without end gets the products, and those below are told that nothing comes", async () => {
    await line(page, "raise").locator(".switch").click();
    await line(page, "factories").locator(".switch").click();
    await expect(status(page, "raise")).toContainText("받는 중");
    await expect(status(page, "raise")).toContainText("끝없이 만듭니다");
    await expect(beside(page, "raise")).toHaveText(/^\+[1-9]\d*\/시간$/);
    await expect(status(page, "factories")).toHaveText("차례가 오지 않습니다");
    await expect(line(page, "factories")).toHaveClass(/unreached/);
    await shot(page, "7-without-end");
    // A number for each corps gives it an end.
    await line(page, "raise").getByLabel("군단마다").selectOption("5개까지");
    await expect(line(page, "factories")).not.toHaveClass(/unreached/);
    await expect(status(page, "factories")).not.toHaveText("차례가 오지 않습니다");
    await line(page, "raise").getByLabel("군단마다").selectOption("끝없이");
  });

  await test.step("8: a work of the list put first stays before every line, as the player's own", async () => {
    const fold = line(page, "raise").locator(".line-works");
    await fold.click();
    await pressOnRaise(page, await pauseOnRaise(page), ".first");
    await resume(page);
    await expect(page.locator(".claim.pinned .claim-name")).toHaveText("따로 앞세운 일");
    await ticks(page, 20);
    expect(await page.evaluate(() => {
      const { order, production } = window.sandtable.store;
      return order[0].id > 0 && !production.works.has(order[0].id);
    })).toBe(true);
    await page.locator(".claim.pinned .unpin").click();
    await expect(page.locator(".claim.pinned")).toHaveCount(0);
    await expect(line(page, "manual").locator(".job")).toHaveCount(1);
    await fold.click();
    sent.hand.length = 0;
  });

  await test.step("9: what the player cancels is not ordered again, and the line says so", async () => {
    const raise = line(page, "raise");
    await raise.locator(".line-works").click();
    const before = await page.evaluate(() => window.sandtable.store.works.length);
    expect(before).toBeGreaterThan(0);
    await pressOnRaise(page, await pauseOnRaise(page), ".cancel-work");
    await resume(page);
    await expect(status(page, "raise")).toContainText("취소한 1곳은 건너뜀");
    await shot(page, "9-cancelled");
    expect(sent.hand).toEqual(["cancelWorks"]);
    await page.locator(".works .automatic").click();
    expect(await order(page)).toEqual(standard);
    await raise.locator(".switch").click(); // off: what it ordered goes on, and nothing new comes
    await ticks(page, 5);
    await pause(page);
    for (const n of (await paid(page)).keys()) await pressOnRaise(page, n, ".cancel-work");
    await resume(page);
    await ticks(page, 20);
    expect(await page.evaluate((raise) => [...window.sandtable.store.production.works.values()].filter((l) => l === raise).length, ProductionKind.RAISE)).toBe(0);
  });

  await test.step("2: without a front there is nothing to fill, and the line says why", async () => {
    await line(page, "front").locator(".switch").click();
    await expect(status(page, "front")).toContainText("전선을 실행 중인 군단이 없음");
  });
});

test.describe("650 ticks of Italy", () => {
  test.use({ baseURL: process.env.SANDTABLE_URL ?? "http://127.0.0.1:8110" });

  test("10: with nothing ordered by hand but the fronts", async ({ page }) => {
    test.setTimeout(180_000);
    const sent = listen(page);
    await join(page, "alice", "italy");
    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
    if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
    await page.locator(".speed", { hasText: "5" }).click();
    const corps = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
    // The first corps holds the whole border of the mainland, which is two provinces more than it has
    // divisions, by a click on our side. The second stays in reserve: corps on the same border make
    // way for each other, and with both of them there is no gap to fill. The last one clicks across
    // the border nearest to it, and holds it with that nation alone.
    for (const [i, id] of corps.entries()) {
      if (i === 1) continue;
      await page.keyboard.press("Escape");
      await page.keyboard.press(String(i + 1));
      await page.keyboard.press("f");
      const cell = await page.evaluate(({ id, across }) => {
        const g = window.sandtable;
        const { static: st, provinces, divisions, factionId } = g.store;
        const at = st!.provinces[divisions.find((d) => d.own && d.army === id)!.province];
        const border = st!.provinces.filter((p) => provinces[p.id].controller === factionId &&
          st!.neighbours[p.id].some((q) => st!.passable(q) && provinces[q].controller !== factionId));
        const far = (p: { x: number; y: number }) => (p.x - at.x) ** 2 + (p.y - at.y) ** 2;
        const nearest = border.reduce((a, b) => (far(b) < far(a) ? b : a)).id;
        if (!across) return nearest;
        const beyond = st!.neighbours[nearest].filter((q) => st!.passable(q) && provinces[q].controller !== factionId);
        return beyond.reduce((a, b) => (far(st!.provinces[b]) < far(st!.provinces[a]) ? b : a));
      }, { id, across: i > 0 });
      await focus(page, cell);
      await clickCell(page, cell);
      const army = await applied(page, id);
      expect(army.queue).toHaveLength(1);
      await page.locator(".attack").click();
    }
    await page.keyboard.press("Escape");
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    for (const key of ["front", "connect", "rails", "stock", "factories", "raise"]) await line(page, key).locator(".switch").click();
    await line(page, "stock").getByLabel("얼마까지").selectOption("10%");
    const before = await holdings(page);
    const hand = sent.hand.length;
    const list = sent.list.length;
    await resume(page);
    await ticks(page, 60);
    await expect(page.locator(".toast.error")).toHaveCount(0);
    await shot(page, "10-after-60");
    await ticks(page, 590);
    await pause(page);
    const after = await holdings(page);
    await shot(page, "10-after-650");
    console.log("Italy, 650 ticks:", JSON.stringify({ before, after, byHand: sent.hand.length - hand, byList: sent.list.length - list }));
    expect(sent.hand.length).toBe(hand); // not one command of the economy by hand
    expect(sent.list.length).toBeGreaterThan(list);
    await expect(beside(page, "front")).toHaveText("목표를 채움"); // every province of the fronts has its division
    expect(after.divisions).toBeGreaterThan(before.divisions);
    expect(after.factories).toBeGreaterThan(before.factories);
    expect(after.rails).toBeGreaterThan(before.rails);
  });
});

/** Moves the camera until the province is clear of the panels. */
async function focus(page: Page, id: number) {
  const box = (await page.locator("canvas.map").boundingBox())!;
  const mid = { x: box.x + box.width * 0.55, y: box.y + box.height / 2 };
  for (let i = 0; i < 12; i++) {
    const at = (await page.evaluate((id) => window.sandtable.screenOf(id), id))!;
    const [dx, dy] = [mid.x - at.x, mid.y - at.y];
    if (Math.abs(dx) < 30 && Math.abs(dy) < 30) break;
    const step = (d: number) => Math.max(-250, Math.min(250, d));
    await page.mouse.move(mid.x, mid.y);
    await page.mouse.down({ button: "middle" });
    await page.mouse.move(mid.x + step(dx), mid.y + step(dy), { steps: 4 });
    await page.mouse.up({ button: "middle" });
  }
  // A province has to be wide enough to click.
  for (let i = 0; i < 6; i++) {
    const wide = await page.evaluate((id) => window.sandtable.geometry!.spacing[id] * window.sandtable.cam.scale, id);
    if (wide > 25) break;
    const at = (await page.evaluate((id) => window.sandtable.screenOf(id), id))!;
    await page.mouse.move(at.x, at.y);
    await page.mouse.wheel(0, -300);
    await redrawn(page);
  }
  await redrawn(page);
}
