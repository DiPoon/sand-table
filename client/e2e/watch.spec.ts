// Once only opponents are left (issue #112) everybody seated sees the whole map while the match goes on, gives no order, and
// the host may end it there. Whoever is out earlier than the last person sees no more than before.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { fromBinary } from "@bufbuild/protobuf";
import { ClientMessageSchema, MatchPhase } from "../src/gen/sandtable/v1/sandtable_pb";
import { join } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: process.env.SANDTABLE_URL ?? url(8148), viewport: { width: 1440, height: 860 } });
test.setTimeout(240_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/issue112-${name}.png` });
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
const later = async (page: Page, ticks: number) => {
  const from = await tick(page);
  await page.waitForFunction((to) => window.sandtable.store.tick >= to, from + ticks);
};
const fog = (page: Page) => page.evaluate(() => {
  const { store } = window.sandtable;
  return { whole: store.whole, hidden: store.provinces.filter((p) => !p.visible).length > 0, nations: new Set(store.divisions.map((d) => d.faction)).size };
});
const surrender = async (page: Page) => {
  await page.locator(".surrender").click();
  await page.getByRole("button", { name: "항복합니다" }).click();
};
/** Sends the first corps against the nation next door. */
const attack = (page: Page) => page.evaluate(() => {
  const { store, session } = window.sandtable;
  const { neighbours } = store.static!;
  const ours = (at: number) => store.provinces[at]?.controller === store.factionId;
  const foe = store.provinces.findIndex((p, at) => p?.controller && !ours(at) && neighbours[at].some(ours));
  const armyId = store.armies[0].id;
  session.order({ case: "queueOrder", value: { armyId, orderId: 1n, task: { kind: 2, provinces: [foe] } } });
  session.order({ case: "startOperations", value: { armyId } });
});
/** What the page says to the server, by the kind of message. */
function listen(page: Page): string[] {
  const sent: string[] = [];
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => {
    if (typeof payload !== "string") sent.push(fromBinary(ClientMessageSchema, payload).msg.case ?? "");
  }));
  return sent;
}

test("a match that only opponents are left in is watched on the whole map, and the host ends it", async ({ context }) => {
  const [a, b] = [await context.newPage(), await context.newPage()];
  const [saidA, saidB] = [listen(a), listen(b)];
  await join(a, "alice", "germany");
  await join(b, "bob", "poland");
  await a.locator(".lobby button.primary").click();
  for (const page of [a, b]) await expect(page.locator(".lobby")).toBeHidden();
  await a.locator(".speed", { hasText: "5" }).click();
  // Each has a corps at war: its orders and the plans to keep go out all the time, so that none later means something.
  for (const [page, said] of [[a, saidA], [b, saidB]] as const) {
    await attack(page);
    await expect.poll(() => said).toEqual(expect.arrayContaining(["command", "keepPlans"]));
  }

  await test.step("who is out first sees no more than before", async () => {
    await surrender(a);
    await expect(a.locator(".result h2")).toHaveText("패배");
    await expect(a.locator(".result-body")).toBeVisible();
    await later(a, 20);
    expect(await fog(a)).toMatchObject({ whole: false, hidden: true });
    for (const page of [a, b]) await expect(page.locator(".watch-bar")).toBeHidden();
    await shot(a, "1-first-out");
  });

  await test.step("when the last person is out both see everything, and the match goes on", async () => {
    // In hand when it happens: all of it goes.
    await b.locator('.mapmodes button[data-mode="economy"]').click();
    await b.locator(".army").first().click();
    await surrender(b);
    for (const page of [a, b]) {
      await page.waitForFunction(() => window.sandtable.store.whole);
      await expect(page.locator(".toast", { hasText: "이제 전체 지도가 보입니다" })).toBeVisible();
      await expect(page.locator(".result-body")).toBeHidden();
      // The news can be read: nothing lies over it.
      const [news, nations] = await Promise.all([page.locator(".toast", { hasText: "전체 지도" }).boundingBox(), page.locator(".replay-nations").boundingBox()]);
      expect(news!.y + news!.height).toBeLessThan(nations!.y);
      await expect(page.locator(".watch-bar")).toContainText("상대(컴퓨터)만 남았습니다");
      await expect(page.locator(".armybar, .topbar .economy, .works, .surrender").filter({ visible: true })).toHaveCount(0);
      await expect(page.locator(".mapmodes button").filter({ visible: true })).toHaveText(["정치", "지형"]);
    }
    await expect(a.locator(".end-here")).toBeVisible();
    await expect(b.locator(".end-here")).toBeHidden();
    await shot(a, "2-whole-host");
    await shot(b, "2-whole-guest");
    const seen = await fog(a);
    expect([seen.whole, seen.hidden]).toEqual([true, false]);
    expect(seen.nations).toBeGreaterThan(5);
    await later(a, 20);
  });

  await test.step("a province tells who stands there, and no key or button gives an order", async () => {
    const [saysA, saysB] = [saidA.length, saidB.length];
    const at = await a.evaluate(() => {
      const g = window.sandtable;
      // On land, where nothing lies over the map, and as many as there are: one alone may have left by the time of the click.
      const free = g.store.divisions.map((d) => d.province).filter((p) => {
        const { x, y } = g.screenOf(p)!;
        return g.store.static!.passable(p) && x > 500 && x < 900 && document.elementFromPoint(x, y) instanceof HTMLCanvasElement;
      });
      const most = free.reduce((a, b) => (g.store.divisionsIn(b).length > g.store.divisionsIn(a).length ? b : a));
      return g.screenOf(most)!;
    });
    await a.mouse.click(at.x, at.y);
    await expect(a.locator(".replay-panel h3").first()).toContainText("사단");
    await shot(a, "3-province");
    // It stays while the match runs on, and the map is still moved by hand.
    await later(a, 10);
    await expect(a.locator(".replay-panel")).toBeVisible();
    const x = () => a.evaluate(() => window.sandtable.cam.x);
    const before = await x();
    await a.mouse.move(300, 400);
    await a.mouse.down();
    await a.mouse.move(380, 440, { steps: 4 });
    await a.mouse.up();
    expect(await x()).not.toBe(before);
    await expect(a.locator(".marquee")).toBeHidden();
    for (const page of [a, b]) {
      await page.mouse.click(700, 400, { button: "right" });
      for (const key of ["1", "Control+1", "f", "g", "r", "v", "c", "x", "Shift+x"]) await page.keyboard.press(key);
    }
    await a.keyboard.press("Escape");
    await expect(a.locator(".replay-panel")).toBeHidden();
    // Long enough for the plans that a page has the server keep once a second.
    await later(a, 120);
    expect([saidA.slice(saysA), saidB.slice(saysB)]).toEqual([[], []]);
    await a.keyboard.press("Space");
    await a.waitForFunction(() => window.sandtable.store.status?.paused);
    // The banner of a match that the server stopped, and the buttons of the map, stay clear of the card, on a phone as well.
    for (const width of [1440, 400]) {
      await a.setViewportSize({ width, height: 860 });
      const over = await a.evaluate(() => {
        const box = (of: string) => [...document.querySelectorAll<HTMLElement>(of)].find((e) => e.offsetParent)!.getBoundingClientRect();
        const banner = document.querySelector<HTMLElement>(".banner.unattended")!;
        banner.hidden = false;
        const card = box(".result");
        const under = [banner.getBoundingClientRect(), box(".mapbar")];
        banner.hidden = true;
        return under.map((r) => r.left < card.right && card.left < r.right && r.top < card.bottom && card.top < r.bottom);
      });
      expect(over).toEqual([false, false]);
      await shot(a, `3-${width}`);
    }
    // Nor does it cover what the player opens, the divisions of a province and the old news, however narrow the window is.
    const covered = (of: string) => a.evaluate((of) => {
      const panel = document.querySelector<HTMLElement>(of)!;
      const { left, right, top, bottom } = panel.getBoundingClientRect();
      for (let x = left + 10; x < right; x += 10)
        for (let y = top + 10; y < bottom; y += 10) if (!panel.contains(document.elementFromPoint(x, y))) return [x, y];
      return null;
    }, of);
    for (const width of [380, 820]) {
      await a.setViewportSize({ width, height: 860 });
      await a.evaluate(() => {
        const g = window.sandtable as unknown as { store: { divisions: { province: number }[] }; look(cells: number[]): void };
        g.look([g.store.divisions[0].province]);
      });
      await expect(a.locator(".replay-panel")).toBeVisible();
      expect(await covered(".game > * .replay-panel")).toBeNull();
      await shot(a, `3-${width}-province`);
      await a.locator(".replay-panel .close").click();
      await a.locator(".log-button").click();
      await expect(a.locator(".notice-log")).toBeVisible();
      expect(await covered(".notice-log")).toBeNull();
      await shot(a, `3-${width}-news`);
      await a.locator(".log-button").click();
      await expect(a.locator(".notice-log")).toBeHidden();
    }
    await a.setViewportSize({ width: 1440, height: 860 });
    await a.keyboard.press("Space");
    await a.waitForFunction(() => !window.sandtable.store.status?.paused);
    expect(saidA.slice(saysA)).toEqual(["setPause", "setPause"]);
  });

  await test.step("a reload comes back to the whole map, without the news of it", async () => {
    const saysB = saidB.length;
    await b.reload();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    expect(await fog(b)).toMatchObject({ whole: true, hidden: false });
    await expect(b.locator(".watch-bar")).toBeVisible();
    await later(b, 60);
    await expect(b.locator(".toast", { hasText: "전체 지도" })).toHaveCount(0);
    expect(saidB.slice(saysB)).toEqual(["hello"]);
  });

  let end = 0;
  await test.step("the host is asked, and ends it", async () => {
    await a.locator(".end-here").click();
    await expect(a.locator(".confirm")).toContainText("여기서 끝내시겠습니까?");
    await shot(a, "4-ask");
    await later(a, 10); // the question stays while the match runs
    await a.getByRole("button", { name: "더 지켜봅니다" }).click();
    await expect(a.locator(".confirm")).toBeHidden();
    await later(a, 5);
    await a.locator(".end-here").click();
    await a.getByRole("button", { name: "끝냅니다" }).click();
    for (const page of [a, b]) {
      await page.waitForFunction((phase) => window.sandtable.store.status?.phase === phase, MatchPhase.ENDED);
      await expect(page.locator(".result-body")).toBeVisible();
      await expect(page.locator(".result .why").first()).toContainText("호스트가 판을 끝냈습니다");
      await expect(page.locator(".result tr.winner")).toHaveCount(1);
      await expect(page.locator(".watch-bar")).toBeHidden();
      expect(await fog(page)).toMatchObject({ whole: true, hidden: false });
    }
    await expect(a.locator(".topbar .remaining")).toContainText("호스트가 끝냄");
    end = await tick(a);
    await shot(a, "5-result");
  });

  await test.step("it is watched again from the beginning to that tick", async () => {
    await a.locator(".result .watch").click();
    await a.waitForFunction(() => window.sandtable.replay?.drawn && window.sandtable.replay.store.tick === 0);
    // Who comes by Tab moves the bar.
    await a.locator(".replay .first").focus();
    await a.keyboard.press("Tab");
    await a.keyboard.press("Tab");
    await a.keyboard.press("End");
    await a.waitForFunction((end) => window.sandtable.replay!.drawn && window.sandtable.replay!.store.tick === end, end);
    const map = (of: "game" | "replay") => a.evaluate((of) => {
      const { store } = of === "game" ? window.sandtable : window.sandtable.replay!;
      return { owners: store.provinces.map((p) => p.controller), divisions: store.divisions.map((d) => [d.id, d.province, d.strength, d.org]) };
    }, of);
    expect(await map("replay")).toEqual(await map("game"));
    await a.getByRole("button", { name: "그만 보기" }).click();
  });

  await test.step("the next match has its fog again", async () => {
    // The staff of this player failed meanwhile: that has to be told as long as it is so, once there is something to command.
    await b.evaluate(() => ((window.sandtable as unknown as { staffless: HTMLElement }).staffless.hidden = false));
    await expect(b.locator(".staffless")).toBeHidden();
    await a.locator(".result button.primary").click();
    for (const page of [a, b]) {
      await page.waitForFunction((phase) => window.sandtable.store.status?.phase === phase, MatchPhase.LOBBY);
      expect(await fog(page)).toMatchObject({ whole: false, hidden: true });
      await expect(page.locator(".watch-bar")).toBeHidden();
      await expect(page.locator(".replay-nations")).toBeHidden();
    }
    await expect(b.locator(".staffless")).toBeVisible();
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await a.locator(".speed", { hasText: "5" }).click();
    await later(a, 10);
    await expect(a.locator(".armybar")).toBeVisible();
    await expect(a.locator(".mapmodes button").filter({ visible: true })).toHaveCount(3);
    await shot(a, "6-next");
  });
});
