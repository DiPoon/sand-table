// The first match of someone who knows none of the words (docs/README.md): on the symmetric map
// against the computer, from the join screen until every corps fights. Each step goes on when it is
// done and not before, a wrong click is told how to be taken back, and the production list is on
// though nobody opened it. Screenshots go to test-results/screens.

import { fromBinary } from "@bufbuild/protobuf";
import { expect, type Page, test } from "@playwright/test";
import { ClientMessageSchema, MatchPhase } from "../src/gen/sandtable/v1/sandtable_pb";
import { applied, fitted, join, redrawn } from "./army-match";

// As a browser that never was here: elsewhere the checks start as players who know the game (playwright.config.ts).
test.use({
  baseURL: process.env.SANDTABLE_URL ?? "http://127.0.0.1:8122", viewport: { width: 1280, height: 760 },
  storageState: { cookies: [], origins: [] },
});

/** The line numbers what the staff gives from here (line.ts); what the player sends is numbered from 1. */
const LINE_SEQ = 2 ** 31;

let shots = 0;
async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/guide-${++shots}-${name}.png` });
}

const guide = (page: Page) => page.locator(".guide");
const text = (page: Page) => page.locator(".guide-text");
const step = (page: Page, kind: string) => expect(page.locator(".game")).toHaveAttribute("data-guide", kind);
/** The card of the n-th corps, from 1. */
const card = (page: Page, n: number) => page.locator(".army:not(.loose)").nth(n - 1);
/** Whether the operation of the n-th corps runs, once the staff has answered. */
const runs = async (page: Page, n: number) => (await applied(page, Number(await card(page, n).getAttribute("data-army")))).running;

/** Clicks land of this side where nothing lies over the map. */
async function clickLand(page: Page, own: boolean) {
  await fitted(page);
  await redrawn(page);
  const at = await page.evaluate((own) => {
    const g = window.sandtable;
    const { provinces, factionId, static: st } = g.store;
    const points = provinces.flatMap((p, id) => (p.controller !== 0 && (p.controller === factionId) === own && st!.passable(id) ? [g.screenOf(id)!] : []));
    return points.find(({ x, y }) => document.elementFromPoint(x, y) instanceof HTMLCanvasElement);
  }, own);
  await page.mouse.click(at!.x, at!.y);
}

test("a first match is followed along, and then not again", async ({ page }) => {
  const economy: string[] = [];
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => {
    const { msg } = fromBinary(ClientMessageSchema, payload as Buffer);
    if (msg.case !== "command" || !["build", "buildRail", "raise"].includes(msg.value.cmd.case!)) return;
    economy.push(`${msg.value.cmd.case} ${msg.value.clientSeq < LINE_SEQ ? "by hand" : "by the list"}`);
  }));

  await test.step("the lobby offers it, on the first visit without a click", async () => {
    await join(page, "alice", "fuzaldhas");
    await expect(page.getByRole("checkbox", { name: "첫 판 따라 하기" })).toBeChecked();
    await expect(guide(page)).toBeHidden();
    await shot(page, "lobby");
    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
  });

  await test.step("a corps is picked: a click on the map does not do, and the match waits", async () => {
    await step(page, "pick");
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "true");
    await expect(text(page)).toContainText("판은 멈춰 있으니");
    await expect(text(page)).toContainText("빛나는 카드");
    await expect(page.locator(".army.asked")).toHaveCount(3);
    await clickLand(page, true);
    await step(page, "pick");
    await shot(page, "pick");
    await card(page, 1).click();
    await step(page, "tool");
    await expect(page.locator(".army.asked")).toHaveCount(0);
    await shot(page, "tool");
  });

  await test.step("land of the enemy is marked, and nothing moves until the operation starts", async () => {
    await page.locator('.tool[data-tool="destroy"]').click();
    await step(page, "target");
    await expect(text(page)).toContainText("Madrost Compact의 땅");
    await shot(page, "target");
    await clickLand(page, false);
    await step(page, "run");
    expect(await runs(page, 1)).toBe(false);
    await shot(page, "run");
    await page.locator(".run .attack").click();
    await step(page, "pick");
    expect(await runs(page, 1)).toBe(true);
    await expect(page.locator(".guide-count")).toHaveText("준비한 군단 1/3");
    await expect(page.locator(".army.asked")).toHaveCount(2);
    await shot(page, "next");
  });

  await test.step("a click on the own land is told how to be taken back, and a reload goes on from there", async () => {
    await card(page, 2).click();
    await page.keyboard.press("r");
    await clickLand(page, true);
    await step(page, "clear");
    await expect(text(page)).toContainText("소탕");
    await shot(page, "clear");
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await step(page, "pick");
    await expect(page.locator(".guide-count")).toHaveText("준비한 군단 1/3");
    await card(page, 2).click();
    await step(page, "clear");
    await page.locator(".run .cancel").click();
    await step(page, "tool");
  });

  await test.step("with the keys it goes as well, and every corps fights", async () => {
    for (const n of [2, 3]) {
      await page.keyboard.press(String(n));
      await page.keyboard.press("r");
      await clickLand(page, false);
      await step(page, "run");
      await page.keyboard.press("v");
      await expect(page.locator(".guide-count")).toHaveText(`준비한 군단 ${n}/3`);
    }
    await step(page, "done");
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "false");
    await expect(text(page)).toContainText("생산이 많은 쪽이 이깁니다");
    await shot(page, "done");
    await guide(page).getByRole("button", { name: "닫기" }).click();
    await expect(guide(page)).toBeHidden();
  });

  await test.step("the production list worked by itself, and the match goes to its end", async () => {
    await page.locator(".speed", { hasText: "5" }).click();
    await page.waitForFunction(() => window.sandtable.store.tick > 400);
    await page.keyboard.press("Escape");
    await shot(page, "fighting");
    await page.locator('[data-mode="economy"]').click();
    await expect(page.locator(".claim.line .switch:enabled:checked")).toHaveCount(6); // every line that can be switched
    await shot(page, "production");
    await page.waitForFunction((ended) => window.sandtable.store.status!.phase === ended, MatchPhase.ENDED, { timeout: 60_000 });
    expect(economy.length).toBeGreaterThan(0);
    expect(economy.filter((what) => what.endsWith("by hand"))).toEqual([]);
    await shot(page, "result");
  });

  await test.step("the next match is played alone, unless it is asked for again", async () => {
    await page.locator(".result .primary").click();
    const offer = page.getByRole("checkbox", { name: "첫 판 따라 하기" });
    await expect(offer).not.toBeChecked();
    await offer.click();
    await page.locator(".lobby button.primary").click();
    await step(page, "pick");
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "true");
    await guide(page).getByRole("button", { name: "건너뛰기" }).click();
    await expect(guide(page)).toBeHidden();
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", "false");
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await expect(guide(page)).toBeHidden();
  });
});
