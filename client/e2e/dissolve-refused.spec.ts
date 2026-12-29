// A corps that the server does not dissolve, on the map of Europe: it takes 256 commands of a nation in one tick, and what
// comes after them is refused (QUEUE_FULL). The corps keeps what it was to do and what was set for it, and divisions that wait
// for a corps the server did take still join it. A page that is cut off before it hears of the refusal finds the corps as it
// was, too: the network in between is relay.ts. Italy starts with three corps of eight divisions.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { advance, join, pause, run, settled } from "./army-match";
import { port } from "./ports";
import { Relay } from "./relay";
import { sendTo } from "./two-browsers";

const PORT = port(8149);

/** The first two corps get to both through Italy. HOME is a few provinces from where the first one starts, AWAY is further. */
const [HOME, AWAY] = [72, 1268];

/** What the server takes of one nation in a tick. */
const LIMIT = 256;

const card = (page: Page, corps: number) => page.locator(`.army-cards .army[data-army="${corps}"]`);
const corpsOf = (page: Page, divisions: number[]) =>
  page.evaluate((ids) => ids.map((id) => window.sandtable.store.division(id)!.army), divisions);
const refused = (page: Page) => page.locator(".toast", { hasText: "명령 거부" });
const stranded = (page: Page, n: number) => page.locator(".toast", { hasText: `거기에 넣으려던 사단 ${n}개를 넣지 않았습니다` });

/** What the corps is to do, and what is set for it, as the staff has it. */
const plan = (page: Page, corps: number) => page.evaluate((id) => {
  const { store } = window.sandtable;
  const { queue, running, destination } = store.army(id)!;
  return {
    queue: queue.map((o) => o.kind), running, destination,
    receives: store.production.receivers.some((r) => r.army === id), favored: store.supply.favored.includes(id),
    shown: store.corps().some((c) => c.id === id),
  };
}, corps);

/** How many provinces are ours. */
const holds = (page: Page) => page.evaluate(() => {
  const { store } = window.sandtable;
  return store.provinces.filter((p) => p.controller === store.factionId).length;
});

/** The provinces of others that the divisions of a corps are in or on their way to. */
const abroad = (page: Page, corps: number) => page.evaluate((id) => {
  const { store } = window.sandtable;
  const own = store.divisions.filter((d) => d.own && d.army === id);
  return own.flatMap((d) => [d.province, ...d.path]).filter((at) => store.provinces[at].controller !== store.factionId);
}, corps);

/** Fills the tick with commands that change nothing, of another corps. */
const fill = (page: Page, corps: number, n: number) => page.evaluate(({ corps, n }) => {
  const { session } = window.sandtable;
  for (let i = 0; i < n; i++) session.command({ case: "setCommander", value: { armyId: corps, commander: 0 } } as Parameters<typeof session.command>[0]);
}, { corps, n });

const gather = (page: Page, corps: number, destination: number) => page.evaluate(([armyId, destination]) => {
  const g = window.sandtable as unknown as { sendToArmy(cmd: unknown): void };
  g.sendToArmy({ case: "moveArmy", value: { armyId, destination } });
}, [corps, destination]);

async function dissolve(page: Page, corps: number) {
  await card(page, corps).click();
  await page.locator(".corps-tools .dissolve").click();
  await page.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
}

test("a corps that the server does not dissolve keeps its plans, and those who wait for another still join it", async ({ browser }) => {
  test.setTimeout(400_000);
  const relay = await Relay.open(PORT);
  const context = await browser.newContext({ baseURL: relay.url, viewport: { width: 1440, height: 860 } });
  const page = await context.newPage();
  page.setDefaultTimeout(15_000);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const [first, second, third] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
  const troops = await page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id).map((d) => d.id), third);

  // Told to gather and dissolved before it set out, a corps stands still. It is to go on through its own land, not a neighbour's.
  // (The third corps is overseas: there is no way to it but through others.)
  for (const [corps, how] of [[second, "cut off"], [first, "reloaded"]] as const) {
    await test.step(`${how} before it hears of the refusal, a corps that was to gather does so through its own land`, async () => {
      const held = await holds(page);
      await fill(page, third, LIMIT);
      await page.evaluate(() => new Promise((done) => setTimeout(done, 500)));
      relay.holdDown();
      const kept = relay.kept.length;
      await gather(page, corps, HOME);
      await dissolve(page, corps);
      await expect.poll(() => relay.kept.length).toBeGreaterThan(kept);
      await page.waitForTimeout(1500); // the plans with the dissolution in them are kept within a second
      const back = how === "cut off" ? page.evaluate(() => new Promise<void>((done) => {
        const off = window.sandtable.store.subscribe((c) => {
          if (c !== "snapshot") return;
          off();
          done();
        });
      })) : undefined;
      relay.cut();
      if (back) await back;
      else {
        await page.reload();
        await page.waitForFunction(() => window.sandtable?.store.joined);
      }
      await settled(page);
      await expect(card(page, corps)).toBeVisible();
      expect((await plan(page, corps)).destination).toBe(HOME);
      await advance(page, 5);
      expect(await abroad(page, corps)).toEqual([]);
      const gathered = `s.divisions.filter((d) => d.own && d.army === ${corps} && d.province === ${HOME}).length === 8`;
      expect((await run(page, 200, gathered)).ok).toBe(true);
      expect(await holds(page)).toBe(held); // nothing was taken on the way
    });
  }

  await test.step("where it goes and what is set for it stay, at once and in the next tick", async () => {
    await card(page, first).click();
    await page.locator(".corps-tools .receive").click();
    await gather(page, first, AWAY);
    await page.evaluate((id) => {
      const g = window.sandtable as unknown as { sendToArmy(cmd: unknown): void };
      g.sendToArmy({ case: "favorCorps", value: { armyId: id, on: true } });
    }, first);
    const before = { queue: [], running: false, destination: AWAY, receives: true, favored: true, shown: true };
    await expect.poll(() => plan(page, first)).toEqual(before);
    await fill(page, second, LIMIT);
    await dissolve(page, first);
    await expect(refused(page)).toBeVisible();
    expect(await plan(page, first)).toEqual(before);
    await expect(card(page, first)).toBeVisible();
    await page.screenshot({ path: "test-results/screens/dissolve-refused.png" });
    await advance(page);
    expect(await plan(page, first)).toEqual(before);
  });

  await test.step("the divisions sent to a new corps join it, though the dissolution after it is refused", async () => {
    await fill(page, second, LIMIT - 1);
    await sendTo(page, [troops[0]], 4);
    await sendTo(page, [troops[1]], 4);
    await dissolve(page, first);
    await expect(refused(page).last()).toBeVisible();
    await advance(page, 4);
    const [founder, joined] = await corpsOf(page, troops.slice(0, 2));
    expect(founder).not.toBe(third);
    expect(joined).toBe(founder);
    expect((await plan(page, first)).destination).toBe(AWAY);
  });

  await test.step("and once it is taken, the corps and its plans are gone", async () => {
    await dissolve(page, first);
    await advance(page);
    expect(await page.evaluate((id) => window.sandtable.store.army(id), first)).toBeUndefined();
    await sendTo(page, [troops[2]], 1);
    await advance(page);
    expect(await corpsOf(page, [troops[2]])).toEqual([first]);
    expect(await plan(page, first)).toEqual({ queue: [], running: false, destination: undefined, receives: false, favored: false, shown: true });
  });

  // By now the player's corps are the first four, and the fourth is the one founded above.
  await test.step("the player is told at once who does not join a corps that is refused", async () => {
    // Had the page heard of the refusal by the second order, it would found a corps with those two: nobody would wait for one.
    relay.holdDown();
    await fill(page, second, LIMIT);
    await sendTo(page, [troops[3]], 5);
    await sendTo(page, [troops[4], troops[5]], 5);
    await expect(stranded(page, 2)).toHaveCount(0);
    relay.release();
    await expect(stranded(page, 2)).toBeVisible(); // the match stands still: no view comes to tell it from
    await advance(page);
    expect(await corpsOf(page, troops.slice(3, 6))).toEqual([third, third, third]);
  });

  await test.step("and who does not join one that came in another place than the player was told", async () => {
    // Another corps goes first, and the page does not know when it founds the fifth: that one becomes the second.
    await page.evaluate(({ second, founder, waits }) => {
      const g = window.sandtable as unknown as {
        session: { command(cmd: unknown): void }; selected: Set<number>; selectArmy(id: number): void; assignByNumber(n: number): void;
      };
      g.session.command({ case: "dissolveCorps", value: { armyId: second } });
      for (const id of [founder, waits]) {
        g.selectArmy(0);
        g.selected.add(id);
        g.assignByNumber(5);
      }
    }, { second, founder: troops[3], waits: troops[4] });
    await expect(stranded(page, 1)).toHaveCount(0);
    await advance(page);
    await expect(stranded(page, 1)).toBeVisible();
    const [founder, waits] = await corpsOf(page, troops.slice(3, 5));
    expect(await page.evaluate((id) => window.sandtable.store.corps().find((c) => c.id === id)!.place, founder)).toBe(2);
    expect(waits).toBe(third);
  });

  await context.close();
  relay.close();
});
