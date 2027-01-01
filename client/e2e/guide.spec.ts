// The first match of someone who knows none of the words (docs/first-match-plan.md): on the symmetric map against the computer,
// from the join screen until every corps fights. What is pressed is read off the card, the names and the keys, so a text that
// no longer fits the game leaves the player where they are. Then the production list, which starts switched on, and two players.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { MatchPhase } from "../src/gen/sandtable/v1/sandtable_pb";
import { MissionKind } from "../src/gen/sandtable/v1/staff_pb";
import { applied, fitted, redrawn } from "./army-match";
import { url } from "./ports";
import { rejoin } from "./two-browsers";

// As a browser that never was here: elsewhere the checks start as players who know the game (playwright.config.ts).
test.use({ viewport: { width: 1280, height: 760 }, storageState: { cookies: [], origins: [] } });

const at = (port: number) => process.env.SANDTABLE_URL ?? url(port);

let shots = 0;
async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/guide-${++shots}-${name}.png` });
}

/** As `join` of army-match.ts, but nothing is switched off for the check. */
async function enter(page: Page, name: string, faction: string) {
  await page.goto("/");
  await page.getByLabel("이름").fill(name);
  await page.locator(`.faction[data-key="${faction}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => window.sandtable?.store.joined);
}

async function reload(page: Page) {
  await page.reload();
  await page.waitForFunction(() => window.sandtable?.store.joined);
}

const guide = (page: Page) => page.locator(".guide");
const text = (page: Page) => page.locator(".guide-text");
const count = (page: Page) => page.locator(".guide-count");
const offer = (page: Page) => page.getByRole("checkbox", { name: "첫 판 따라 하기" });
const step = (page: Page, kind: string) => expect(page.locator(".game")).toHaveAttribute("data-guide", kind);
const paused = (page: Page, yes: boolean) => expect(page.locator(".pause")).toHaveAttribute("data-paused", String(yes));
const start = (page: Page) => page.locator(".lobby button.primary").click();
/** The card of the n-th corps, from 1. */
const card = (page: Page, n: number) => page.locator(".army[data-army]:not(.loose)").nth(n - 1);
const runs = async (page: Page, n: number) => (await applied(page, Number(await card(page, n).getAttribute("data-army")))).running;

/** The button that the card names, and its key: “섬멸”(R). */
async function told(page: Page) {
  const said = /“([^”]+)”\((\w)\)/.exec((await text(page).textContent())!);
  if (!said) throw new Error("the card names no button");
  return { button: page.locator(".army-actions").getByRole("button", { name: said[1] }), key: said[2] };
}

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

test("a first match is followed along, and then not again", async ({ browser }) => {
  const context = await browser.newContext({ baseURL: at(8146) });
  const page = await context.newPage();

  await test.step("the lobby offers it, on the first visit without a click", async () => {
    await enter(page, "alice", "fuzaldhas");
    await expect(offer(page)).toBeChecked();
    await expect(guide(page)).toBeHidden();
    await shot(page, "lobby");
    await start(page);
    await expect(page.locator(".lobby")).toBeHidden();
  });

  await test.step("a corps is picked: a click on the map does not do, and the match waits", async () => {
    await step(page, "pick");
    await paused(page, true);
    await expect(text(page)).toContainText("판은 멈춰 있으니");
    await expect(page.locator(".army.asked")).toHaveCount(3);
    await clickLand(page, true);
    await step(page, "pick");
    await shot(page, "pick");
    await page.locator(".army.asked").first().click();
    await step(page, "tool");
    await expect(page.locator(".army.asked")).toHaveCount(0);
    await shot(page, "tool");
  });

  await test.step("land of the enemy is marked, and nothing moves until the operation starts", async () => {
    await (await told(page)).button.click();
    await step(page, "target");
    await expect(text(page)).toContainText("Madrost Compact의 땅");
    await shot(page, "target");
    // The keys that the card names move the map, with the tool in hand.
    const named = /지도는 (방향키)나 ([A-Z]+)로 움직입니다/.exec((await text(page).textContent())!)!;
    await page.mouse.wheel(0, -600);
    for (const key of ["ArrowRight", "ArrowLeft", "ArrowDown", "ArrowUp", ...named[2].toLowerCase()]) {
      const from = await page.evaluate(() => [window.sandtable.cam.x, window.sandtable.cam.y]);
      await page.keyboard.down(key);
      await page.waitForFunction(([x, y]) => window.sandtable.cam.x !== x || window.sandtable.cam.y !== y, from);
      await page.keyboard.up(key);
    }
    await step(page, "target");
    await clickLand(page, false);
    await step(page, "run");
    expect(await runs(page, 1)).toBe(false);
    await shot(page, "run");
    await (await told(page)).button.click();
    await step(page, "pick");
    expect(await runs(page, 1)).toBe(true);
    await expect(count(page)).toHaveText("준비한 군단 1/3");
    await expect(page.locator(".army.asked")).toHaveCount(2);
    await shot(page, "next");
  });

  await test.step("a click on the own land is told how to be taken back, and a reload goes on from there", async () => {
    await page.locator(".army.asked").first().click();
    await page.keyboard.press((await told(page)).key);
    await step(page, "target");
    await clickLand(page, true);
    await step(page, "clear");
    await expect(text(page)).toContainText("소탕");
    await shot(page, "clear");
    await reload(page);
    await step(page, "pick");
    await expect(count(page)).toHaveText("준비한 군단 1/3");
    await page.locator(".army.asked").first().click();
    await step(page, "clear");
    await (await told(page)).button.click();
    await step(page, "tool");
    // With the key as well.
    await page.keyboard.press((await told(page)).key);
    await clickLand(page, true);
    await step(page, "clear");
    await page.keyboard.press((await told(page)).key);
  });

  await test.step("off the path and back: a front in the way is taken back, and a corps that was stopped is not ready", async () => {
    const [f, c] = await page.evaluate(() => ["전선", "작전 중지"].map((name) =>
      [...document.querySelectorAll(".army-actions button")].find((b) => b.textContent!.startsWith(name))!.querySelector("kbd")!.textContent!.toLowerCase()));
    await page.keyboard.press(f);
    await clickLand(page, false);
    await step(page, "clear");
    await page.keyboard.press("v");
    await expect.poll(() => runs(page, 2)).toBe(true);
    // 섬멸 behind it would wait for ever, and is not taken for done.
    await page.keyboard.press("r");
    await clickLand(page, false);
    await page.keyboard.press("v");
    await expect(count(page)).toHaveText("준비한 군단 1/3");
    await step(page, "clear");
    await expect(text(page)).toContainText("먼저 맡은 전선이 있습니다");
    await shot(page, "front-first");
    await (await told(page)).button.click();
    await step(page, "tool");
    await page.keyboard.press((await told(page)).key);
    await clickLand(page, false);
    await step(page, "run");
    await page.keyboard.press((await told(page)).key);
    await expect(count(page)).toHaveText("준비한 군단 2/3");
    await page.keyboard.press(c);
    await expect(count(page)).toHaveText("준비한 군단 1/3");
    await step(page, "run");
    await page.keyboard.press((await told(page)).key);
    await expect(count(page)).toHaveText("준비한 군단 2/3");
  });

  await test.step("with the keys it goes as well, and every corps fights", async () => {
    await paused(page, true);
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await step(page, "pick");
    await page.keyboard.press("3");
    await step(page, "tool");
    await page.keyboard.press((await told(page)).key);
    await clickLand(page, false);
    await step(page, "run");
    await page.keyboard.press((await told(page)).key);
    await expect(count(page)).toHaveText("준비한 군단 3/3");
    await step(page, "done");
    // What the card says now is so: each goes for the enemy, with nothing before it. The card counts what the player ordered,
    // also before the staff has answered: what the staff made of it is what is looked at here.
    const first = [];
    for (const id of await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id))) {
      const { queue, running, destination } = await applied(page, id);
      first.push({ kind: queue[0]?.kind, running, destination });
    }
    expect(first).toEqual(Array(3).fill({ kind: MissionKind.MAINLAND, running: true, destination: undefined }));
    await paused(page, false);
    await expect(text(page)).toContainText("생산이 많은 쪽이 이깁니다");
    // Of a list as it starts: what is left over raises no division until the hubs are half full.
    await expect(text(page)).toContainText("허브의 재고가 50%까지 찬 뒤에야 생산 시설과 새 사단에");
    await shot(page, "done");
  });

  await test.step("the card stays the same one while the match runs: a press held over some ticks closes it", async () => {
    const button = guide(page).getByRole("button", { name: "닫기" });
    const { x, y, width, height } = (await button.boundingBox())!;
    await page.mouse.move(x + width / 2, y + height / 2);
    await page.mouse.down();
    const tick = await page.evaluate(() => window.sandtable.store.tick);
    await page.waitForFunction((tick) => window.sandtable.store.tick > tick + 4, tick);
    await page.mouse.up();
    await expect(guide(page)).toBeHidden();
  });

  // At the speeds of a plain server, a minute for a match: the opponent is in the server and never late, and a staff in a page
  // that is can lose what it should win. Whether it wins when nothing is late is asked in crates/opponent/tests/first_match.rs.
  await test.step("what was taught wins the match", async () => {
    await page.locator(".speed", { hasText: "5" }).click();
    await page.waitForFunction((ended) => window.sandtable.store.status!.phase === ended, MatchPhase.ENDED, { timeout: 120_000 });
    // Said when it is not won: how close it was, and how much the server refused, which it does to orders that come late.
    const how = await page.evaluate(() => {
      const { store, measured } = window.sandtable;
      return JSON.stringify({ output: store.status!.result!.factions.map((f) => Number(f.output)), marches: measured.marches, refused: measured.refused });
    });
    await expect(page.locator(".result h2"), how).toHaveText("승리");
    await shot(page, "result");
  });

  await test.step("the next match is played alone, unless it is asked for again, and it can be skipped", async () => {
    await page.locator(".result .primary").click();
    await expect(offer(page)).not.toBeChecked();
    await offer(page).click();
    await start(page);
    await step(page, "pick");
    await paused(page, true);
    await guide(page).getByRole("button", { name: "건너뛰기" }).click();
    await expect(guide(page)).toBeHidden();
    await paused(page, false);
    await reload(page);
    await expect(guide(page)).toBeHidden();
    await expect(page.locator(".army.asked")).toHaveCount(0);
  });

  await test.step("a surrender while the match waits for the player ends it", async () => {
    const surrender = async () => {
      await page.locator(".surrender").click();
      await page.getByRole("button", { name: "항복합니다" }).click();
      await expect(page.locator(".result h2")).toHaveText("패배");
      await page.locator(".result .primary").click();
    };
    // This one goes on through the reload: nothing stops it any more, neither the guide nor the server.
    await paused(page, false);
    await surrender();
    await offer(page).click();
    await start(page);
    await step(page, "pick");
    await paused(page, true);
    await surrender();
    await expect(offer(page)).toBeChecked();
  });
  await context.close();
});

test("the production list starts switched on, and what is switched off stays off", async ({ browser }) => {
  const context = await browser.newContext({ baseURL: at(8147) });
  const [page, other] = [await context.newPage(), await context.newPage()];
  const line = (key: string) => page.locator(`.claim.line[data-line="${key}"] .switch`);
  const economy = () => page.locator('.mapmodes [data-mode="economy"]').click();
  const works = () => page.evaluate(() => window.sandtable.store.works.length);
  const on = (n: number) => expect(page.locator(".claim.line .switch:enabled:checked")).toHaveCount(n);

  await test.step("two players are led each on their own, and the match waits for both from the start", async () => {
    await enter(other, "bob", "madrost"); // the host: the next match is opened by another than the one who is watched
    await enter(page, "alice", "fuzaldhas");
    await start(other);
    for (const p of [page, other]) await step(p, "pick");
    // It begins paused for the two who read, and each of them may let it go on.
    for (const [p, friend] of [[page, "bob"], [other, "alice"]] as const) {
      await paused(p, true);
      await expect(p.locator(".standstill")).toContainText(new RegExp(`^${friend}\\(.*첫 판 따라 하기를 읽고 있어 판을 멈춰 두었습니다`));
      await expect(text(p)).toContainText("판은 멈춰 있으니");
    }
    await shot(page, "two");
    await page.keyboard.press("Space");
    await page.waitForFunction(() => window.sandtable.store.tick > 3);
    await paused(page, false);
    await expect(text(page)).toContainText("Space로 판을 멈출 수 있습니다");
    await page.keyboard.press("Space");
    await paused(page, true);
    await expect(text(page)).toContainText("판은 멈춰 있으니");
    // While the other one is away the guide of this one does nothing about the pause of the two, nor when they are back.
    const pauses = await other.evaluateHandle(() => {
      const seen: boolean[] = [];
      window.sandtable.store.subscribe(() => seen.push(window.sandtable.store.status!.paused));
      return seen;
    });
    await reload(page);
    await expect(other.locator(".player")).toHaveCount(2);
    await other.waitForTimeout(500);
    expect(await pauses.evaluate((seen) => [seen.length > 0, seen.every((yes) => yes)])).toEqual([true, true]);
    await page.keyboard.press("Space");
    await paused(page, false);
    // Nor does it stop the match when they go while it runs.
    await pauses.evaluate((seen) => void seen.splice(0));
    await reload(page);
    await expect(other.locator(".player")).toHaveCount(2);
    expect(await pauses.evaluate((seen) => [seen.length > 0, seen.some((yes) => yes)])).toEqual([true, false]);
    await guide(page).getByRole("button", { name: "건너뛰기" }).click();
    await expect(guide(page)).toBeHidden();
    await expect(guide(other)).toBeVisible();
    await expect(other.locator(".toast", { hasText: /^alice.*첫 판 따라 하기를 끝냈습니다/ })).toBeVisible();
  });

  await test.step("every line is on, and works though nobody opened the list", async () => {
    await other.locator(".speed", { hasText: "4" }).click();
    await expect.poll(works, { timeout: 60_000 }).toBeGreaterThan(0);
    await economy();
    await on(6);
    await shot(page, "list");
  });

  await test.step("what is switched off stays so over a reload and a lost connection", async () => {
    await line("factories").click();
    await line("raise").click();
    await on(4);
    await rejoin(page);
    await on(4);
    await reload(page);
    await economy();
    await on(4);
    for (const key of ["factories", "raise"]) await expect(line(key)).not.toBeChecked();
  });

  await test.step("a new match begins with all of them again", async () => {
    await other.locator(".surrender").click();
    await other.getByRole("button", { name: "항복합니다" }).click();
    await expect(page.locator(".result h2")).toHaveText("승리");
    await other.locator(".result .primary").click();
    await start(other);
    await page.getByRole("button", { name: "닫고 새 판으로" }).click();
    await expect(page.locator(".lobby")).toBeHidden();
    await on(6);
    await reload(page);
    await economy();
    await on(6);
  });
  await context.close();
});
