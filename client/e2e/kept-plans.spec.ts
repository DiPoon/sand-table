// The server keeps the plan of a player (docs/operations.md section 8): another browser and a reload go on from it, a paused match
// stays as it is, what never got to the server is told of, and a connection that goes without a word stops the match. Each browser
// has a network of its own (relay.ts).

import { type Browser, expect, type Page, test } from "@playwright/test";
import type { StaffCmd } from "../src/net";
import { join, pause, resume, settled } from "./army-match";
import { Relay } from "./relay";
import { elsewhere, rejoin } from "./two-browsers";

const EUROPE = 8142;
const DUEL = 8143;

test.use({ viewport: { width: 1440, height: 860 } });

/** What the player has decided, as the page has it from the staff. */
const plan = (page: Page) => page.evaluate(() => {
  const { store } = window.sandtable;
  return {
    armies: store.armies.map((a) => ({ id: a.id, field: a.field, parent: a.parent, stance: a.stance, running: a.running, orders: a.orderIds.map(String), queue: a.queue.map((m) => m.kind) })),
    lines: store.production.list,
    receivers: store.production.receivers.map((r) => r.army),
    rally: [...store.supply.rally],
  };
});
/** Where every division goes. */
const ways = (page: Page) => page.evaluate(() =>
  window.sandtable.store.divisions.filter((d) => d.own).map((d) => ({ id: d.id, path: [...d.path], waypoints: [...d.waypoints], post: d.post })));
const stance = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)!.stance, corps);
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
/** The tick of the match, asked of the server itself. */
const serverTick = async (port: number) => ((await (await fetch(`http://127.0.0.1:${port}/api/match?id=default`)).json()) as { tick: number }).tick;
const toast = (page: Page, text: string) => page.locator(".toast", { hasText: text });
const STALE = "명령 거부: 그사이 판이나 군단이 바뀌어 적용하지 않았습니다";
const UNDONE = "마지막에 정한 것이 서버에 닿지 않아 되돌아갔습니다";

/** Gives the staff orders, and waits for its answer to all of them. */
async function order(page: Page, ...orders: StaffCmd[]) {
  await page.evaluate((orders) => {
    const g = window.sandtable;
    const waiting = new Set<number>();
    const all = new Promise<void>((done) => {
      const events = (g.session as unknown as { events: { commandResult(r: { clientSeq: number; status: number }): void } }).events;
      const was = events.commandResult.bind(events);
      events.commandResult = (r) => {
        was(r);
        if (!waiting.delete(r.clientSeq) || waiting.size) return;
        events.commandResult = was;
        done();
      };
    });
    for (const o of orders) waiting.add(g.session.order(o));
    return all;
  }, orders);
}

async function begin(page: Page) {
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
}

test("the plan is the same after a reload and in another browser, and what never arrived is told of", async ({ browser, page }) => {
  test.setTimeout(240_000);
  page.setDefaultTimeout(20_000);
  const relay = await Relay.open(EUROPE);
  const context = await browser.newContext({ baseURL: relay.url, viewport: { width: 1440, height: 860 } });
  await page.close();
  const home = await context.newPage();
  home.setDefaultTimeout(20_000);
  try {
    await join(home, "alice", "italy");
    await begin(home);
    if (await home.locator(".pause").getAttribute("data-paused") === "false") await pause(home);
    await home.locator(".speed", { hasText: "4" }).click(); // ten ticks a second
    const [first, second, third] = await home.evaluate(() => window.sandtable.store.corps().map((a) => a.id));

    await test.step("a paused match, joined again, stays as it was", async () => {
      const land = await home.evaluate((corps) => {
        const { store } = window.sandtable;
        return store.divisions.find((d) => d.own && d.army === corps)!.province;
      }, second);
      const far = await home.evaluate(() => window.sandtable.store.divisions.filter((d) => d.own).at(-1)!.province);
      const { lines } = await plan(home);
      await order(home,
        { case: "setStance", value: { armyId: first, stance: 3 } },
        { case: "createField", value: { armyId: first } },
        { case: "queueOrder", value: { armyId: second, orderId: 1n, task: { kind: 1, provinces: [land] } } },
        { case: "queueOrder", value: { armyId: second, orderId: 2n, task: { kind: 2, provinces: [land] } } },
        { case: "startOperations", value: { armyId: second } },
        { case: "moveArmy", value: { armyId: third, destination: far } },
        { case: "receiveDivisions", value: { armyId: third, on: true } },
        { case: "rallyStock", value: { province: land, on: true } },
        { case: "setProduction", value: { list: { ...lines, stock: 700, works: 5, lines: lines.lines.map((l) => ({ ...l, on: true })) } } },
      );
      await resume(home);
      const at = await tick(home);
      await home.waitForFunction((t) => window.sandtable.store.tick >= t, at + 30);
      await pause(home);
      const [decided, going, stands] = [await plan(home), await ways(home), await tick(home)];
      expect(going.filter((d) => d.path.length).length, "some are on their way").toBeGreaterThan(3);
      expect(decided.armies.find((a) => a.id === second)).toMatchObject({ running: true, orders: [expect.anything(), expect.anything()] });
      expect(decided.armies.some((a) => a.field), "a field army").toBe(true);
      expect([decided.receivers, decided.rally.length, decided.lines.stock]).toEqual([[third], 1, 700]);
      for (const how of ["a reload", "a lost connection", "a reload"]) {
        if (how === "a reload") {
          await home.reload();
          await home.waitForFunction(() => window.sandtable?.store.joined);
          await settled(home);
        } else await rejoin(home);
        expect(await plan(home), how).toEqual(decided);
        expect(await ways(home), how).toEqual(going);
        expect(await tick(home)).toBe(stands);
      }
      await expect(toast(home, UNDONE)).toHaveCount(0);
    });

    await test.step("paused and joined again in one go, nobody is sent anywhere else", async () => {
      await home.locator(".speed", { hasText: "5" }).click(); // twenty ticks a second: the ground waits to be kept
      for (const how of ["a reload", "a lost connection", "a reload", "a lost connection"]) {
        await resume(home);
        const at = await tick(home);
        await home.waitForFunction((t) => window.sandtable.store.tick >= t, at + 9);
        await pause(home);
        const going = await ways(home);
        if (how === "a reload") {
          await home.reload();
          await home.waitForFunction(() => window.sandtable?.store.joined);
          await settled(home);
        } else await rejoin(home);
        expect(await ways(home), how).toEqual(going);
      }
      await home.locator(".speed", { hasText: "4" }).click();
    });

    await test.step("another browser goes on from it, and this one from what was done there", async () => {
      const before = await plan(home);
      let there = before;
      await elsewhere(home, browser, async (other) => {
        await settled(other);
        expect(await plan(other)).toEqual(before);
        await order(other, { case: "setStance", value: { armyId: second, stance: 1 } }, { case: "cancelOrders", value: { armyId: third } });
        there = await plan(other);
        expect(there).not.toEqual(before);
      }, relay.url);
      await expect.poll(() => plan(home)).toEqual(there);
      await expect(toast(home, UNDONE)).toHaveCount(0);
    });

    await test.step("a decision that never got to the server is told of, over a lost connection and over a reload", async () => {
      for (const reload of [false, true]) {
        await order(home, { case: "setStance", value: { armyId: first, stance: 2 } });
        relay.holdUp();
        await order(home, { case: "setStance", value: { armyId: first, stance: 3 } });
        expect(await stance(home, first)).toBe(3);
        if (reload) {
          relay.cut();
          await home.reload();
          await home.waitForFunction(() => window.sandtable?.store.joined);
        } else relay.cut();
        await expect(toast(home, UNDONE)).toBeVisible();
        await expect.poll(() => stance(home, first)).toBe(2);
        await home.reload(); // told once
        await home.waitForFunction(() => window.sandtable?.store.joined);
        await settled(home);
        await expect(toast(home, UNDONE)).toHaveCount(0);
      }
    });

    await test.step("when the network goes without a word the match stops, and says why", async () => {
      await resume(home);
      relay.hold();
      await expect(home.locator(".banner", { hasText: "서버와 연결이 끊겼습니다" })).toBeVisible({ timeout: 15_000 });
      await home.waitForTimeout(2000); // the server heard the last word a little later than the page
      const stopped = await serverTick(EUROPE);
      await home.waitForTimeout(500);
      expect(await serverTick(EUROPE)).toBe(stopped);
      relay.release();
      const why = home.locator(".banner.unattended");
      await expect(why).toContainText("연결이 끊겨 서버가 판을 멈췄습니다", { timeout: 15_000 });
      await expect.poll(() => tick(home)).toBe(stopped);
      await why.getByRole("button", { name: "재개" }).click();
      await expect(why).toBeHidden();
      await home.waitForFunction((t) => window.sandtable.store.tick > t, stopped);
      await pause(home);
      await expect(why).toBeHidden();
    });

    await test.step("what was done before a reload in a running match is not done again", async () => {
      const at = await home.evaluate((corps) => {
        const { store } = window.sandtable;
        const stands = store.divisions.find((d) => d.own && d.army === corps)!.province;
        const next = store.static!.edges.filter((e) => e.a === stands || e.b === stands).map((e) => (e.a === stands ? e.b : e.a));
        return next.find((p) => store.provinces[p].controller === store.factionId)!;
      }, third);
      await order(home, { case: "moveArmy", value: { armyId: third, destination: at } });
      const gathering = () => home.evaluate((corps) => {
        const { destination, gathered } = window.sandtable.store.army(corps)!;
        return [destination, gathered];
      }, third);
      expect(await gathering()).toEqual([at, false]);
      await home.locator(".speed", { hasText: "5" }).click();
      await resume(home);
      await expect.poll(gathering, { timeout: 60_000 }).toEqual([undefined, true]);
      await home.reload();
      await home.waitForFunction(() => window.sandtable?.store.joined);
      await settled(home);
      expect(await gathering()).toEqual([undefined, true]);
      const back = await tick(home);
      await resume(home);
      await home.waitForFunction((t) => window.sandtable.store.tick >= t, back + 10);
      await pause(home);
      expect(await gathering()).toEqual([undefined, true]);
    });
  } finally {
    await context.close();
    relay.close();
  }
});

test("an order to the last match does nothing in the next one, however late it comes", async ({ browser }) => {
  const relay = await Relay.open(DUEL);
  const open = async (browser: Browser, baseURL: string) => (await browser.newContext({ baseURL, viewport: { width: 1440, height: 860 } })).newPage();
  const host = await open(browser, `http://127.0.0.1:${DUEL}`);
  const guest = await open(browser, relay.url);
  try {
    await join(host, "alice", "fuzaldhas");
    await join(guest, "bob", "madrost");
    await begin(host);
    await expect(guest.locator(".lobby")).toBeHidden();
    const corps = await guest.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
    const { key } = await guest.evaluate(() => ({ key: window.sandtable.store.matchKey }));
    // Every refusal that is shown, also those gone again by the time they are counted.
    await guest.evaluate(() => {
      const told: string[] = ((window as unknown as { told: string[] }).told = []);
      new MutationObserver((changes) => {
        for (const node of changes.flatMap((c) => [...c.addedNodes])) {
          const text = node instanceof HTMLElement && node.classList.contains("toast") ? node.textContent ?? "" : "";
          if (text.startsWith("명령 거부")) told.push(text);
        }
      }).observe(document.body, { childList: true, subtree: true });
    });
    relay.delayUp(8000);
    // Fast enough for the staff to give orders of its own meanwhile.
    await host.locator(".speed", { hasText: "5" }).click();
    await guest.waitForFunction((t) => window.sandtable.store.tick > t, (await tick(guest)) + 60);
    await guest.locator(`.army-cards .army[data-army="${corps[0]}"]`).click();
    await guest.locator(".corps-tools .dissolve").click();
    await guest.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
    await host.locator(".surrender").click();
    await host.getByRole("button", { name: "항복합니다" }).click();
    await host.locator(".result .primary").click();
    await begin(host);
    await guest.waitForFunction((was) => window.sandtable.store.matchKey !== was && window.sandtable.store.tick > 0, key);
    await expect(toast(guest, STALE).first()).toBeVisible({ timeout: 20_000 });
    // What the staff gave for the last match comes late as well. Until the last of it is here:
    await guest.waitForTimeout(8000);
    expect(await guest.evaluate(() => (window as unknown as { told: string[] }).told), "one for the click, none for the staff").toEqual([STALE]);
    expect(await guest.evaluate(() => window.sandtable.store.corps().map((a) => a.id))).toEqual(corps);
  } finally {
    await host.context().close();
    await guest.context().close();
    relay.close();
  }
});
