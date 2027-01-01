// The plan lives in the player's browser (docs/operations.md section 8): nothing but basic
// commands leaves it, a reload goes on with it, an army without its browser walks the way it
// has and stands, and what is planned while the match is paused shows at once and starts with it.

import { fromBinary } from "@bufbuild/protobuf";
import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { ClientMessageSchema, type Command } from "../src/gen/sandtable/v1/sandtable_pb";
import { MissionKind } from "../src/gen/sandtable/v1/staff_pb";
import { advance, arrive, clickCell, join, largestFactory, pause, resume, settled } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8106), viewport: { width: 1280, height: 760 } });

/** Every command a page sends. */
function listen(page: Page): Command[] {
  const sent: Command[] = [];
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => {
    const { msg } = fromBinary(ClientMessageSchema, payload as Buffer);
    if (msg.case === "command") sent.push(msg.value);
  }));
  return sent;
}

/** What kinds of commands were sent, but for the sends of products: the staff supplies in any match. */
const kinds = (sent: Command[]) => [...new Set(sent.map((c) => c.cmd.case))].filter((k) => k !== "send" && k !== "cancelSends").sort();

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/staff-${name}.png` });
}

/** What the player planned: everything of the armies but the land, which the match changes. */
const plan = (page: Page) => page.evaluate(() => window.sandtable.store.armies.map((a) => ({
  id: a.id, name: a.name, field: a.field, parent: a.parent, running: a.running, commander: a.commander,
  kinds: a.queue.map((m) => m.kind), orderIds: a.orderIds.map(String), destination: a.destination,
})));

const own = (page: Page) => page.evaluate(() => {
  const s = window.sandtable.store;
  const own = s.divisions.filter((d) => d.own && !d.retreating);
  return {
    tick: s.tick,
    planned: own.filter((d) => d.path.length).length,
    served: own.filter((d) => d.walk.path.length).length,
    fighting: own.filter((d) => s.attacks(d)).map((d) => ({ id: d.id, at: d.province })),
  };
});

/** Waits until something is true of the page, with the match running. */
async function until(page: Page, what: string, cond: () => boolean) {
  await page.waitForFunction(cond, undefined, { timeout: 60_000 }).catch(() => { throw new Error(`never: ${what}`); });
}

async function enter(context: BrowserContext, name: string, faction: number) {
  const page = await context.newPage();
  const sent = listen(page);
  await arrive(page);
  const key = await page.locator(".faction").nth(faction).getAttribute("data-key");
  await join(page, name, key!);
  return { page, sent };
}

test("the plan stays in the browser and survives it, and the server gets marches", async ({ context }) => {
  const { page: a, sent } = await enter(context, "alice", 0);
  const b = await enter(context, "bob", 1);
  await a.locator(".lobby button.primary").click();
  await expect(a.locator(".lobby")).toBeHidden();
  await pause(a);
  await settled(b.page);

  await test.step("a paused plan shows at once, however often it changes, and starts when the match does", async () => {
    const goals = await a.evaluate(() => {
      const { static: st, provinces, factionId } = window.sandtable.store;
      const land = st!.provinces.filter((p) => provinces[p.id].controller === factionId && st!.passable(p.id));
      return Array.from({ length: 12 }, (_, i) => land[i * 30].id);
    });
    // Thirty divisions, sent twelve times over: more than the 256 commands the server takes in a tick.
    // The bar of the corps opens with the first one and the map makes room: only then is it clicked.
    await a.keyboard.press("1");
    await a.waitForFunction(() => {
      const g = window.sandtable as unknown as { cam: { x: number; y: number; scale: number }; drawn: boolean; last?: string };
      const now = `${g.cam.x},${g.cam.y},${g.cam.scale}`;
      const still = g.last === now && g.drawn;
      g.last = now;
      return still;
    }, undefined, { polling: 200 });
    for (const goal of goals) {
      for (const n of ["1", "2", "3"]) {
        await a.keyboard.press(n);
        await clickCell(a, goal, "right");
      }
      await a.waitForFunction((goal) => window.sandtable.store.corps().every((c) => c.destination === goal), goal);
    }
    const last = goals.at(-1)!;
    await a.waitForFunction((goal) => window.sandtable.store.divisions.every((d) => !d.own || window.sandtable.store.isShip(d) || d.province === goal || d.path.at(-1) === goal), last);
    expect(await own(a)).toMatchObject({ served: 0 });
    await shot(a, "1-planned-while-paused");
    await advance(a, 1);
    const walks = await a.evaluate(() => window.sandtable.store.divisions.filter((d) => d.own).map((d) => ({ path: d.path, given: d.walk.path })));
    // The server knows the next three provinces of each way. What changes further off is held back (operations.md section 7).
    for (const { path, given } of walks) expect(given.slice(0, 3)).toEqual(path.slice(0, 3));
    await expect(a.locator(".toast.error")).toHaveCount(0);
    expect(sent.length).toBeGreaterThan(256);
    for (const kind of kinds(sent)) expect(["haltDivision", "marchDivision"]).toContain(kind);
  });

  await test.step("operations of every kind become marches and halts", async () => {
    await a.keyboard.press("x"); // the third corps is selected
    for (const n of ["1", "2"]) {
      await a.keyboard.press(n);
      await a.keyboard.press("x");
    }
    const [theirs, mine] = [await largestFactory(a, 2), await largestFactory(a, 1)];
    await a.keyboard.press("1");
    await a.getByLabel("군단장", { exact: true }).selectOption({ label: "공격적인 멧돼지" });
    await a.keyboard.press("r");
    await clickCell(a, theirs);
    await a.locator(".attack").click();
    // The other two as a field army, for the mainland and then a piece of it to hold.
    await a.keyboard.press("2");
    await a.locator('.army[data-army]:not(.field-army)', { has: a.locator(".army-number", { hasText: /^3$/ }) }).click({ modifiers: ["Control"] });
    await a.locator(".create-field").click();
    await a.locator(".field-army").click();
    await a.keyboard.press("r");
    await clickCell(a, theirs);
    await a.keyboard.press("g");
    await clickCell(a, theirs);
    await a.locator(".attack").click();
    for (const n of ["1", "2", "3"]) {
      await b.page.keyboard.press(n);
      await b.page.keyboard.press("r");
      await clickCell(b.page, mine);
      await b.page.locator(".attack").click();
    }
    await a.locator(".speed", { hasText: "5" }).click();
    await resume(a);
    await until(a, "a division of ours in battle in their land", () => {
      const s = window.sandtable.store;
      return s.divisions.filter((d) => d.own && s.attacks(d) && s.provinces[d.province].inBattle).length >= 2;
    });
    await pause(a);
    // The commander is the one thing here that is the server's to know.
    const marches = ["haltDivision", "marchDivision"];
    for (const kind of kinds(sent)) expect([...marches, "setCommander"]).toContain(kind);
    for (const kind of kinds(b.sent)) expect(marches).toContain(kind);
  });

  await test.step("however slow the drawing, the army keeps its pace, the map the last view, and a click goes through", async () => {
    // What this keeps: the staff and its marches do not wait for the page, and the page does not drown in its drawings. Slower
    // than a big map without a GPU: each drawing keeps the page as long as six ticks. The ticks are 100 ms long and not 20, as
    // elsewhere here: in 20 ms a busy machine does not even get to the thread of the staff in time, whatever the page does, and
    // the limits below would say more about the machine than about the game.
    type Slowed = { renderer: { draw: (...args: unknown[]) => boolean; fast?: (...args: unknown[]) => boolean } };
    type Watched = { stands: Map<number, number>; longest: number; stopWatching: () => void };
    const counts = () => a.evaluate(() => ({ marches: window.sandtable.measured.marches, late: window.sandtable.measured.refused.INVALID_ROUTE ?? 0 }));
    await a.evaluate(() => {
      const { renderer, store: s } = window.sandtable as unknown as Slowed & { store: typeof window.sandtable.store };
      renderer.fast = renderer.draw.bind(renderer);
      renderer.draw = (...args) => {
        const end = performance.now() + 600;
        while (performance.now() < end);
        return renderer.fast!(...args);
      };
      // A division that stands: a way in the plan, none on the server, and neither breaking nor
      // resting until it may set out. Each view is looked at, drawn or not.
      const w = window as unknown as Watched;
      w.stands = new Map();
      w.longest = 0;
      w.stopWatching = s.subscribe((c) => {
        if (c !== "delta") return;
        for (const d of s.divisions) {
          if (!d.own) continue;
          const n = d.path.length && !d.walk.path.length && !d.retreating && d.halt !== 1 ? (w.stands.get(d.id) ?? 0) + 1 : 0;
          w.stands.set(d.id, n);
          w.longest = Math.max(w.longest, n);
        }
      });
      window.sandtable.measured.answers.length = 0;
      window.sandtable.measured.shown.length = 0;
    });
    await a.locator(".speed", { hasText: "4" }).click();
    const before = await counts();
    await resume(a);
    const at = await a.evaluate(() => window.sandtable.store.tick);
    await a.waitForFunction((t) => window.sandtable.store.tick >= t, at + 100, { timeout: 60_000 });
    // From when the button goes down to when the list shows the corps: a click of Playwright's first waits for some drawings
    // to pass, which takes seconds here. So the mouse alone, at no chosen moment: in a drawing or between two.
    const clicks: number[] = [];
    for (const n of [2, 3, 1]) {
      const card = (await a.locator(".army[data-army]", { has: a.locator(".army-number", { hasText: new RegExp(`^${n}$`) }) }).boundingBox())!;
      await a.evaluate((n) => {
        let down = 0;
        addEventListener("pointerdown", (e) => (down = e.timeStamp), { capture: true, once: true });
        const shown = new Promise<number>((done) => {
          const look = new MutationObserver(() => {
            if (!down || !document.querySelector(".roster-head strong")?.textContent?.startsWith(`${n} · `)) return;
            look.disconnect();
            done(performance.now() - down);
          });
          look.observe(document.body, { childList: true, subtree: true, characterData: true });
        });
        Object.assign(window, { shown });
      }, n);
      await a.waitForTimeout(n * 170);
      await a.mouse.click(card.x + card.width / 2, card.y + card.height / 2);
      await expect(a.locator(".roster-head strong")).toHaveText(new RegExp(`^${n} · `));
      clicks.push(await a.evaluate(() => (window as unknown as { shown: Promise<number> }).shown));
    }
    await pause(a);
    const after = await counts();
    const sorted = (of: "answers" | "shown") => a.evaluate((of) => [...window.sandtable.measured[of]].sort((x, y) => x - y), of);
    const [answers, shown] = [await sorted("answers"), await sorted("shown")];
    const longest = await a.evaluate(() => {
      const w = window as unknown as Watched;
      w.stopWatching();
      return w.longest;
    });
    // Then the last of it is on the map.
    await a.waitForFunction(() => window.sandtable.drawn);
    await a.evaluate(() => {
      const { renderer } = window.sandtable as unknown as Slowed;
      renderer.draw = renderer.fast!;
    });
    // The staff answers every view as if nothing were drawn, and what it gives is in time. Measured with every core busy: no
    // march in a hundred comes late, and a division stands one tick, seldom up to four. With the connection on the page
    // instead three to six in a hundred come late, and a division stands for six or seven ticks. The one limit is near to
    // that, so the other one keeps it too.
    expect(answers.length).toBeGreaterThan(90);
    expect(answers[Math.floor(answers.length / 2)]).toBeLessThan(20);
    const marches = after.marches - before.marches;
    expect(marches).toBeGreaterThan(0);
    // Both ask whether the marches are in time, which they cannot be where the server's words are held back on purpose.
    if (!process.env.E2E_LATE) {
      expect(after.late - before.late, "marches that came too late").toBeLessThanOrEqual(marches / 50);
      expect(longest, "ticks a division with a way stood").toBeLessThan(5);
    }
    // The page keeps up with the views: no backlog that grows, only the drawing at the most. When the page does not rest
    // between two drawings, half of the views wait for longer than this.
    expect(shown[Math.floor(shown.length / 2)]).toBeLessThan(300);
    expect(Math.max(...clicks)).toBeLessThan(1000);
    await a.locator(".speed", { hasText: "5" }).click();
  });

  await test.step("a reload goes on with the plan, and breaks off no attack", async () => {
    const before = { plan: await plan(a), own: await own(a) };
    expect(before.plan).toHaveLength(4);
    expect(before.plan[0]).toMatchObject({ commander: 1, kinds: [MissionKind.MAINLAND], running: true });
    expect(before.plan[3]).toMatchObject({ field: true, kinds: [MissionKind.MAINLAND, MissionKind.OCCUPY], running: true });
    await a.reload();
    await a.waitForFunction(() => window.sandtable?.store.joined);
    expect(await plan(a)).toEqual(before.plan);
    expect(await own(a)).toEqual(before.own);
    // It goes on as it was: whatever is sent before the match moves on is what was sent before.
    const told = sent.length;
    await a.waitForTimeout(1000);
    const fighting = new Set(before.own.fighting.map((d) => d.id));
    const moved = sent.slice(told).flatMap(({ cmd }) =>
      cmd.case === "marchDivision" || cmd.case === "haltDivision" ? [cmd.value.divisionId] : []);
    expect(moved.filter((id) => fighting.has(id))).toEqual([]);
    await advance(a, 1);
    await expect(a.locator(".toast.error")).toHaveCount(0);
    await shot(a, "2-reloaded");
  });

  await test.step("without its browser an army walks the way it has and stands, and the other one goes on", async () => {
    // Closed while the match stands still: what the staff gave up to then is all the army gets.
    await settled(b.page);
    const before = await plan(b.page);
    const ways = (page: Page, of: "path" | "walk") => page.evaluate((of) => Object.fromEntries(window.sandtable.store.divisions
      .filter((d) => d.own && !d.retreating).map((d) => [d.id, of === "path" ? d.path : d.walk.path])), of);
    const given = await ways(b.page, "path");
    await b.page.close({ runBeforeUnload: true }); // as a player closes a tab: the page may save
    await expect(a.locator(".players .absent"), "the match waits for them").toHaveText("끊김");
    await resume(a);
    const held = () => a.evaluate(() => {
      const s = window.sandtable.store;
      return s.provinces.filter((p) => p.controller === s.factionId).length;
    });
    const [at, land] = [await a.evaluate(() => window.sandtable.store.tick), await held()];
    await a.waitForFunction((t) => window.sandtable.store.tick >= t, at + 150, { timeout: 60_000 });
    await pause(a);
    expect(await held()).toBeGreaterThan(land);

    // Back in the same browser, as anybody who joins. The army stands, and the plan is there.
    const again = await enter(context, "bob", 1);
    // Nobody gave them anything new: each walks a stretch of the way it had, if anything. (One that
    // rests before enemy land was given its way only up to there.)
    const left = await ways(again.page, "walk");
    expect(Object.keys(left).length).toBeGreaterThan(0);
    for (const [id, way] of Object.entries(left)) {
      const had = given[Number(id)] ?? [];
      expect(`,${had.join(",")},`, `division ${id}`).toContain(`,${way.join(",")},`.replace(",,", ","));
    }
    const now = await plan(again.page);
    expect(now.map(({ id, kinds, running }) => ({ id, kinds, running }))).toEqual(before.map(({ id, kinds, running }) => ({ id, kinds, running })));
    await advance(a, 5);
    await settled(again.page);
    const { served } = await own(again.page);
    expect(served).toBeGreaterThan(0);
    await shot(again.page, "3-back-in-command");
  });

  await test.step("who leaves finds the faction free at once, though the staff had work waiting", async () => {
    const first = a.waitForResponse((r) => r.url().includes("/api/match"));
    const left = Date.now();
    const mine = await a.evaluate(() => {
      const { store: s, session } = window.sandtable;
      const corps = s.corps()[0].id;
      const land = s.static!.provinces.filter((p) => s.provinces[p.id].controller === s.factionId && s.static!.passable(p.id));
      for (let i = 0; i < 200; i++) session.order({ case: "moveArmy", value: { armyId: corps, destination: land[(i * 37) % land.length].id } });
      document.querySelector<HTMLButtonElement>("button.leave")!.click();
      return s.static!.faction(s.factionId)!.key;
    });
    const answer = await first;
    // Asked because the connection was closed, not because the page gave up waiting for that (STOP_MS in net.ts).
    expect(Date.now() - left).toBeLessThan(5000);
    const { factions } = await answer.json() as { factions: { key: string; taken: boolean }[] };
    expect(factions.find((f) => f.key === mine)?.taken).toBe(false);
  });
});
