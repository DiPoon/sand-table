// The staff holds a march back while the next steps are the same without it (docs/operations.md section 7). When the page goes the
// server gets those marches after all, so that the divisions do not go to their old places while nobody is here.

import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { goesOn, join, pause, resume } from "./army-match";
import { port } from "./ports";
import { Relay } from "./relay";

const PORT = port(8171);

const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
async function ticks(page: Page, n: number) {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
}

/** Sends divisions, each to its own place, as with a right click on each. */
const send = (page: Page, to: [division: number, province: number][]) => page.evaluate((to) => {
  const { session } = window.sandtable;
  for (const [divisionId, destination] of to) session.order({ case: "moveDivision", value: { divisionId, destination } });
}, to);

/** Where the divisions go: as the staff has it, and as the server has it. Only those that do not go to the same place. */
const heldBack = (page: Page) => page.evaluate(() =>
  window.sandtable.store.divisions
    .filter((d) => d.own && !d.retreating && d.path.length && d.path.at(-1) !== d.walk.path.at(-1))
    .map((d) => ({ id: d.id, to: d.path.at(-1)! })));

/** Sends every division to a place far off, and once they walk to a province before it that the server does not have as
 * the end of the way: that is held back. */
async function turn(page: Page, relay: Relay) {
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const far = await page.evaluate(() => {
    const { store } = window.sandtable;
    const { provinces } = store.static!;
    const home = store.provinces.flatMap((p, at) => (p?.controller === store.factionId ? [at] : []));
    const away = (a: number, b: number) => (provinces[a].x - provinces[b].x) ** 2 + (provinces[a].y - provinces[b].y) ** 2;
    return store.divisions.filter((d) => d.own && !store.isShip(d)).map((d): [number, number] =>
      [d.id, home.reduce((best, at) => (away(at, d.province) > away(best, d.province) ? at : best))]);
  });
  await send(page, far);
  await page.waitForFunction((far) => window.sandtable.store.divisions.filter((d) => far.some(([id, to]) => d.id === id && d.path.at(-1) === to)).length === far.length, far);
  // Each turn brings the divisions nearer to the middle of the country, so that their ways get shorter.
  const nearer = await page.evaluate(() => window.sandtable.store.divisions.filter((d) => d.own && d.path.length > 6)
    .map((d): [number, number] => [d.id, [d.path.at(-2)!, d.path.at(-3)!].find((p) => p !== d.walk.path.at(-1))!]));
  expect(nearer.length).toBeGreaterThan(30);
  await resume(page);
  await ticks(page, 5);
  await send(page, nearer);
  await ticks(page, 3);
  // A march that was given just now is not in the view yet, and looks the same on the page: the relay has seen it.
  const held = (await heldBack(page)).filter(({ id, to }) => relay.marches.get(id) !== to);
  expect(held.length, "marches held back").toBeGreaterThan(nearer.length / 2);
  return held;
}

test("the marches held back get to the server when the page goes", async ({ browser }) => {
  test.setTimeout(240_000);
  const relay = await Relay.open(PORT);
  const context: BrowserContext = await browser.newContext({ baseURL: relay.url, viewport: { width: 1280, height: 800 } });
  let page = await context.newPage();
  try {
    await join(page, "alice", "germany");
    await page.locator(".lobby button.primary").click();
    await expect(page.locator(".lobby")).toBeHidden();
    await page.locator(".speed", { hasText: "3" }).click(); // four ticks a second

    for (const how of ["a reload", "another page", "the button"]) {
      const held = await turn(page, relay);
      if (how === "a reload") await page.reload();
      else if (how === "the button") {
        // Not a page that goes, but a session that stops. The player comes back without the token, as anybody would.
        await page.getByRole("button", { name: "나가기", exact: true }).click();
        await expect.poll(() => held.filter(({ id, to }) => relay.marches.get(id) === to).length, how).toBe(held.length);
        await join(page, "alice", "germany");
      } else {
        await page.goto("about:blank");
        await page.goBack();
      }
      await page.waitForFunction(() => window.sandtable?.store.joined);
      const there = held.filter(({ id, to }) => relay.marches.get(id) === to);
      expect(there.length, how).toBe(held.length);
      // The server has them, and the staff that came back finds everybody on the way to where it was sent. The first view can
      // be from before the marches took effect. And a division that crossed into the next province while its march was under way
      // goes on to its old place, as the server refused the march (docs/operations.md section 7): the staff knows where to,
      // and holds the march back again while the next steps are the same. Counted: two of 48 at the most, and seven where the
      // server was heard 0.3 s late. None once the server takes a march without the provinces already behind the division
      // (issue #133).
      const ends = () => page.evaluate((held) => {
        const astray: object[] = [];
        let refused = 0;
        for (const { id, to } of held) {
          const d = window.sandtable.store.divisions.find((d) => d.id === id);
          const [way, walk] = [d?.path ?? [], d?.walk.path ?? []];
          if (way.at(-1) === to && walk.at(-1) === to) continue;
          if (way.at(-1) === to && way.length >= 3 && way.slice(0, 3).every((p, k) => p === walk[k])) refused++;
          else astray.push({ id, to, staff: way.at(-1), server: walk.at(-1) });
        }
        return { astray, refused };
      }, held);
      await expect.poll(async () => (await ends()).astray, `${how}: divisions that go elsewhere`).toEqual([]);
      await expect.poll(async () => (await ends()).refused, `${how}: marches refused, of ${held.length}`).toBeLessThanOrEqual(process.env.E2E_LATE ? held.length / 3 : 3);
      await expect(page.locator(".toast", { hasText: "닿지" })).toHaveCount(0);
      await goesOn(page);
    }

    // A closed tab takes its workers with it at once: without the wait in Game about one in five lost its marches. Only the
    // server is left to say.
    for (let i = 0; i < 3; i++) {
      const held = await turn(page, relay);
      const closed = page.waitForEvent("close");
      await page.close({ runBeforeUnload: true });
      await closed;
      await expect.poll(() => held.filter(({ id, to }) => relay.marches.get(id) === to).length, "after the tab was closed").toBe(held.length);
      page = await context.newPage();
      await join(page, "alice", "germany");
    }
  } finally {
    await context.close();
    relay.close();
  }
});
