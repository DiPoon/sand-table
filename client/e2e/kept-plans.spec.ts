// The server keeps the plan of a player (docs/operations.md section 8): another browser and a reload go on from it, a paused match
// stays as it is, what never got to the server is told of, and a connection that goes without a word stops the match. Each browser
// has a network of its own (relay.ts).

import { type Browser, expect, type Page, test } from "@playwright/test";
import type { StaffCmd } from "../src/net";
import { join, pause, resume, settled } from "./army-match";
import { address, port } from "./ports";
import { Relay } from "./relay";
import { elsewhere, rejoin } from "./two-browsers";

const EUROPE = port(8142);
const DUEL = port(8143);

test.use({ viewport: { width: 1440, height: 860 } });

/** What the player has decided, as the page has it from the staff. */
const plan = (page: Page) => page.evaluate(() => {
  const { store } = window.sandtable;
  return {
    armies: store.armies.map((a) => ({ id: a.id, field: a.field, parent: a.parent, commander: a.commander, running: a.running, orders: a.orderIds.map(String), queue: a.queue.map((m) => m.kind) })),
    lines: store.production.list,
    favored: [...store.supply.favored],
    receivers: store.production.receivers.map((r) => r.army),
    rally: [...store.supply.rally],
  };
});
/**
 * Where every division goes: its next three steps and the end of its way. Not what lies between: a march that turns off further on
 * is not at the server yet, and the staff that comes back looks for the rest of that way anew, on the ground of now.
 */
const ways = (page: Page) => page.evaluate(() =>
  window.sandtable.store.divisions.filter((d) => d.own).map((d) => ({
    id: d.id, steps: d.path.slice(0, 3), end: d.path.at(-1), waypoints: [...d.waypoints], post: d.post,
  })));
const favored = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.supply.favored.includes(id), corps);
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
/** The tick of the match, asked of the server itself. */
const serverTick = async (port: number) => ((await (await fetch(`${address(port)}/api/match?id=default`)).json()) as { tick: number }).tick;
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

/** Sends this corps against the nation next door, whatever it was at. */
const attack = async (page: Page, corps: number) => order(page, ...await page.evaluate((id): StaffCmd[] => {
  const { store } = window.sandtable;
  const { neighbours } = store.static!;
  const ours = (at: number) => store.provinces[at]?.controller === store.factionId;
  const foe = store.provinces.findIndex((p, at) => p?.controller && !ours(at) && neighbours[at].some(ours));
  return [
    { case: "cancelOrders", value: { armyId: id } },
    { case: "queueOrder", value: { armyId: id, orderId: 1n, task: { kind: 2, provinces: [foe] } } },
    { case: "startOperations", value: { armyId: id } },
  ];
}, corps));

/**
 * Does `act` in the page while a change of the ground waits to be kept, and says whether the server got it before its time,
 * a second after the plans before it. False as well when there was no such moment, or the machine was too slow for it.
 */
async function goesEarly(page: Page, relay: Relay, act: () => void): Promise<boolean> {
  const before = relay.kept.length;
  while (relay.kept.length === before) await page.waitForTimeout(10);
  const [count, last] = [relay.kept.length, relay.kept.at(-1)!];
  // The page may still be at the view before the one that was kept.
  await page.evaluate(() => new Promise<void>((done) => {
    const { store } = window.sandtable;
    const owners = () => store.provinces.map((p) => p?.controller).join();
    const from = store.tick + 2;
    let was = "";
    const off = store.subscribe(() => {
      if (store.tick < from) return;
      was ||= owners();
      if (owners() === was) return;
      off();
      done();
    });
  }));
  await page.evaluate(act);
  while (relay.kept.length === count) await page.waitForTimeout(10);
  return relay.kept[count] - last < 900;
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
      const far = await home.evaluate(() => {
        const { store } = window.sandtable;
        return store.divisions.filter((d) => d.own && !store.isShip(d)).at(-1)!.province;
      });
      const { lines } = await plan(home);
      await order(home,
        { case: "favorCorps", value: { armyId: first, on: true } },
        { case: "createField", value: { armyId: first } },
        { case: "queueOrder", value: { armyId: second, orderId: 1n, task: { kind: 1, provinces: [land] } } },
        { case: "queueOrder", value: { armyId: second, orderId: 2n, task: { kind: 2, provinces: [land] } } },
        { case: "startOperations", value: { armyId: second } },
        { case: "moveArmy", value: { armyId: third, destination: far } },
        { case: "receiveDivisions", value: { armyId: third, on: true } },
        { case: "rallyStock", value: { province: land, on: true } },
        { case: "setProduction", value: { list: { ...lines, stock: 700, works: 5, lines: lines.lines.map((l) => ({ ...l, on: true })) } } },
      );
      const cautious = await home.evaluate((armyId) => {
        const { session, store } = window.sandtable;
        const { id } = store.static!.commanders.find((c) => c.key === "careful_1")!;
        session.command({ case: "setCommander", value: { armyId, commander: id } });
        return id;
      }, second);
      await resume(home);
      const at = await tick(home);
      await home.waitForFunction((t) => window.sandtable.store.tick >= t, at + 30);
      await pause(home);
      const [decided, going, stands] = [await plan(home), await ways(home), await tick(home)];
      expect(decided.armies.find((a) => a.id === second)!.commander).toBe(cautious);
      expect(going.filter((d) => d.steps.length).length, "some are on their way").toBeGreaterThan(3);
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

    // The ground that the operations follow changes all the time in an offensive, and goes to the server once a second. When
    // the match stops or the page goes, what waits must not wait any longer.
    await test.step("what waits to be kept goes when the page does, and when the match is paused, which then stays as it is", async () => {
      await attack(home, third);
      await home.locator(".speed", { hasText: "5" }).click(); // twenty ticks a second
      await resume(home);
      await expect.poll(() => goesEarly(home, relay, () => dispatchEvent(new Event("pagehide"))), { timeout: 30_000 }).toBe(true);
      await pause(home);
      for (const how of ["a reload", "a lost connection"]) {
        await expect.poll(async () => {
          await resume(home);
          const early = await goesEarly(home, relay, () => document.querySelector<HTMLElement>(".pause")!.click());
          await expect(home.locator(".pause")).toHaveAttribute("data-paused", "true");
          await settled(home);
          return early;
        }, { timeout: 30_000 }).toBe(true);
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
        await order(other, { case: "favorCorps", value: { armyId: second, on: true } }, { case: "cancelOrders", value: { armyId: third } });
        there = await plan(other);
        expect(there).not.toEqual(before);
      }, relay.url);
      await expect.poll(() => plan(home)).toEqual(there);
      await expect(toast(home, UNDONE)).toHaveCount(0);
    });

    await test.step("a decision that never got to the server is told of, over a lost connection and over a reload", async () => {
      const kept = relay.kept.length;
      await order(home, { case: "favorCorps", value: { armyId: first, on: false } });
      await expect.poll(() => relay.kept.length).toBeGreaterThan(kept); // the server gets this one: what is held back is only what comes after
      for (const reload of [false, true]) {
        relay.holdUp();
        await order(home, { case: "favorCorps", value: { armyId: first, on: true } });
        expect(await favored(home, first)).toBe(true);
        if (reload) {
          relay.cut();
          await home.reload();
          await home.waitForFunction(() => window.sandtable?.store.joined);
        } else relay.cut();
        await expect(toast(home, UNDONE)).toBeVisible();
        await expect.poll(() => favored(home, first)).toBe(false);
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
      const why = home.locator(".banner.stopped");
      await expect(why).toContainText("자리를 비운 동안 판을 멈췄습니다", { timeout: 15_000 });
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
      expect(await gathering()).toEqual([undefined, true]);
      // The server waits a moment for the only player: the match was never stopped.
      await expect(home.locator(".pause")).toHaveAttribute("data-paused", "false");
      await expect(home.locator(".banner.stopped")).toBeHidden();
      const back = await tick(home);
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
  const host = await open(browser, address(DUEL));
  const guest = await open(browser, relay.url);
  await guest.addInitScript(() => localStorage.setItem("sandtable.guide", "off")); // as the others have it, but at an address of its own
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
    // Nothing comes of the guest for that long, and the match stops for them, once.
    await expect(host.locator(".standstill")).toContainText("bob(Madrost Compact)의 응답이 없어 판을 멈췄습니다.", { timeout: 10_000 });
    await resume(host);
    // Fast enough for the staff to give orders of its own meanwhile.
    await host.locator(".speed", { hasText: "5" }).click();
    await guest.waitForFunction((t) => window.sandtable.store.tick > t, (await tick(guest)) + 60);
    await guest.locator(`.army-cards .army[data-army="${corps[0]}"]`).click();
    await guest.locator(".corps-tools .dissolve").click();
    await guest.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
    await host.locator(".surrender").click();
    await host.getByRole("button", { name: "항복합니다" }).click();
    await host.locator(".result .primary").click();
    await expect(host.locator(".players .absent"), "the match does not begin paused for the guest").toHaveCount(0, { timeout: 10_000 });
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
