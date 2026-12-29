// What a page kept to send later is let go when it joins again, on the map of Europe: divisions for a
// corps that was still to be founded, whatever another browser of the same player did meanwhile. An
// open question goes too. While the connection holds they are sent as ever.

import { fromBinary } from "@bufbuild/protobuf";
import { expect, type Page, test } from "@playwright/test";
import { ClientMessageSchema } from "../src/gen/sandtable/v1/sandtable_pb";
import { join, pause, resume } from "./army-match";
import { url } from "./ports";
import { elsewhere, rejoin, sendTo } from "./two-browsers";

test.use({ baseURL: url(8134), viewport: { width: 1440, height: 860 } });

/** The corps of a division, as the server has it. */
const corpsOf = (page: Page, division: number) => page.evaluate((id) => window.sandtable.store.division(id)!.army, division);
/** The corps of a division, as the screen shows it: a new one that is still to come is minus its number. */
const shown = (page: Page, division: number) => page.evaluate((id) => {
  const { store } = window.sandtable;
  return store.plans.corpsOf(store.division(id)!);
}, division);
/** The corps with a number: its ID and when it was founded. */
const numbered = (page: Page, number: number) => page.evaluate((n) => {
  const a = window.sandtable.store.corps().find((c) => c.place === n);
  return a ? { id: a.id, founded: a.founded } : null;
}, number);
const told = (page: Page, n: number) => page.locator(".toast", { hasText: `넣으려던 사단 ${n}개를 넣지 않았습니다` });
const ticks = async (page: Page, n: number) => {
  const at = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
};

test("what waited to be sent is let go when the page joins again", async ({ page, browser }) => {
  test.setTimeout(120_000);
  page.setDefaultTimeout(15_000);
  /** The divisions this page sent somewhere. */
  const moved: number[][] = [];
  /** What it sent to the match itself. */
  const steered: string[] = [];
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => {
    const { msg } = fromBinary(ClientMessageSchema, payload as Buffer);
    if (msg.case === "command" && msg.value.cmd.case === "assignDivisions") moved.push([...msg.value.cmd.value.divisionIds]);
    if (msg.case === "setPause" || msg.case === "setSpeed") steered.push(msg.case);
  }));
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  const [first] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
  const troops = await page.evaluate(() => window.sandtable.store.divisions.filter((d) => d.own).map((d) => d.id));
  const next = () => troops.shift()!;

  await test.step("another browser dissolves the new corps and founds one in its place: nothing goes to that one", async () => {
    const [a, b, c] = [next(), next(), next()];
    const home = await corpsOf(page, b);
    await sendTo(page, [a], 4);
    await sendTo(page, [b], 4);
    expect([await shown(page, a), await shown(page, b)]).toEqual([-4, -4]);
    let was: { id: number; founded: number } | null = null;
    await elsewhere(page, browser, async (other) => {
      await resume(other);
      await expect.poll(() => numbered(other, 4)).not.toBeNull();
      was = await numbered(other, 4);
      await other.locator(`.army-cards .army[data-army="${was!.id}"]`).click();
      await other.locator(".corps-tools .dissolve").click();
      await other.locator("dialog.confirm").getByRole("button", { name: "군단 해체" }).click();
      await expect.poll(() => numbered(other, 4)).toBeNull();
      await sendTo(other, [c], 4);
      await expect.poll(async () => (await numbered(other, 4))?.founded ?? 0).toBeGreaterThan(was!.founded);
      await pause(other);
    });
    await expect(told(page, 1)).toBeVisible();
    const before = moved.length;
    expect(before, "what this page sends is seen here").toBeGreaterThan(0);
    await resume(page);
    await ticks(page, 5);
    await pause(page);
    expect((await numbered(page, 4))!.id).toBe(was!.id);
    expect([await corpsOf(page, b), await corpsOf(page, c)]).toEqual([home, was!.id]);
    expect(moved.slice(before)).toEqual([]);
  });

  await test.step("another browser only lets the match go on: the corps is there, and they are not sent to it", async () => {
    const [a, ...rest] = [next(), next(), next()];
    const home = await Promise.all(rest.map((d) => corpsOf(page, d)));
    await sendTo(page, [a], 5);
    await sendTo(page, rest, 5);
    await elsewhere(page, browser, async (other) => {
      await resume(other);
      await expect.poll(() => numbered(other, 5)).not.toBeNull();
      await pause(other);
    });
    await expect(told(page, 2)).toBeVisible();
    await resume(page);
    await ticks(page, 5);
    await pause(page);
    expect(await corpsOf(page, a)).toBe((await numbered(page, 5))!.id);
    expect(await Promise.all(rest.map((d) => corpsOf(page, d)))).toEqual(home);
  });

  await test.step("only the connection went, and the match stood still: the corps comes with those it was founded with", async () => {
    const [a, ...rest] = [next(), next(), next(), next()];
    const home = await Promise.all(rest.map((d) => corpsOf(page, d)));
    await sendTo(page, [a], 6);
    await sendTo(page, rest, 6);
    await rejoin(page);
    await expect(told(page, 3)).toBeVisible();
    expect(await shown(page, a)).toBe(-6);
    expect(await Promise.all(rest.map((d) => shown(page, d)))).toEqual(home);
    await expect(page.locator(".army.founding")).toContainText("사단 1");
    await resume(page);
    await expect.poll(() => numbered(page, 6)).not.toBeNull();
    await ticks(page, 5);
    await pause(page);
    expect(await corpsOf(page, a)).toBe((await numbered(page, 6))!.id);
    expect(await Promise.all(rest.map((d) => corpsOf(page, d)))).toEqual(home);
  });

  await test.step("while the connection holds they are sent once the corps is founded", async () => {
    const [a, b] = [next(), next()];
    await sendTo(page, [a], 7);
    await sendTo(page, [b], 7);
    await resume(page);
    await expect.poll(() => numbered(page, 7)).not.toBeNull();
    const { id } = (await numbered(page, 7))!;
    await expect.poll(async () => [await corpsOf(page, a), await corpsOf(page, b)]).toEqual([id, id]);
    await pause(page);
  });

  await test.step("corps that waited for a field army are let go too", async () => {
    // The staff answers within milliseconds: held here as they are in between.
    await page.evaluate(() => {
      const { store } = window.sandtable;
      const [one, two, three] = store.corps().map((c) => c.id);
      store.plans.groupLater(one, [two, three]);
    });
    await rejoin(page);
    await expect(page.locator(".toast", { hasText: "넣으려던 군단 2개를 넣지 않았습니다" })).toBeVisible();
    expect(await page.evaluate(() => window.sandtable.store.armies.filter((c) => c.field || c.parent).length)).toBe(0);
  });

  await test.step("a question goes, though the corps it was about is as it was", async () => {
    await page.locator(`.army-cards .army[data-army="${first}"]`).click();
    await page.locator(".corps-tools .dissolve").click();
    const question = page.locator("dialog.confirm");
    await expect(question).toContainText("해체하시겠습니까?");
    await rejoin(page);
    await expect(question).toBeHidden();
    expect(await page.evaluate(() => window.sandtable.army), "what was selected stays").toBe(first);
    await resume(page);
    await ticks(page, 3);
    expect(await page.evaluate((id) => window.sandtable.store.corps().some((a) => a.id === id), first)).toBe(true);
  });

  await test.step("a space bar between the welcome and its snapshot does not set the match going, nor does a speed", async () => {
    await pause(page);
    const controls = steered.length;
    const refused = page.locator(".toast", { hasText: "연결 끊김" });
    await expect(refused).toHaveCount(0);
    await page.evaluate(() => {
      const off = window.sandtable.store.subscribe((c) => {
        if (c !== "welcome") return;
        off();
        for (const key of [" ", "+"]) window.dispatchEvent(new KeyboardEvent("keydown", { key, code: key === " " ? "Space" : "", bubbles: true, cancelable: true }));
      });
    });
    const at = await page.evaluate(() => window.sandtable.store.tick);
    await rejoin(page);
    await expect(refused.first()).toBeVisible();
    await page.waitForTimeout(1000);
    expect(await page.evaluate(() => [window.sandtable.store.status!.paused, window.sandtable.store.tick])).toEqual([true, at]);
    expect(steered.slice(controls)).toEqual([]);
    // With the snapshot there they go as ever.
    await resume(page);
    await ticks(page, 1);
    expect(steered.slice(controls)).toEqual(["setPause"]);
  });

  await test.step("nothing is taken between the welcome and its snapshot, while the old view is drawn", async () => {
    await pause(page);
    const [a, b] = [next(), next()];
    const home = await corpsOf(page, b);
    await sendTo(page, [a], 8);
    await expect.poll(() => shown(page, a)).toBe(-8);
    const before = moved.length;
    // In that very moment: the question is asked, once left open and once answered, and a division is sent to the new corps.
    for (const yes of [false, true]) {
      await page.evaluate(({ corps, division, yes }) => {
        const g = window.sandtable as unknown as { store: typeof window.sandtable.store; selectArmy(id: number): void; selected: Set<number>; assignByNumber(n: number): void };
        g.selectArmy(corps);
        const off = g.store.subscribe((c) => {
          if (c !== "welcome") return;
          off();
          document.querySelector<HTMLElement>(".corps-tools .dissolve")!.click();
          (window as unknown as { asked: boolean }).asked = document.querySelector<HTMLDialogElement>("dialog.confirm")!.open;
          if (!yes) return;
          document.querySelector<HTMLElement>("dialog.confirm .danger")!.click();
          g.selectArmy(0);
          g.selected.add(division);
          g.assignByNumber(8);
        });
      }, { corps: first, division: b, yes });
      await rejoin(page);
      expect(await page.evaluate(() => (window as unknown as { asked: boolean }).asked)).toBe(true);
      await expect(page.locator("dialog.confirm")).toBeHidden();
    }
    // Refused at once, and not kept only to be let go with the snapshot.
    await expect(page.locator(".toast", { hasText: "연결 끊김" }).first()).toBeVisible();
    await expect(told(page, 1)).toHaveCount(0);
    expect([await shown(page, a), await shown(page, b)]).toEqual([-8, home]);
    await resume(page);
    await ticks(page, 5);
    expect(await page.evaluate((id) => window.sandtable.store.corps().some((c) => c.id === id), first)).toBe(true);
    expect([await corpsOf(page, a), await corpsOf(page, b)]).toEqual([(await numbered(page, 8))!.id, home]);
    expect(moved.slice(before)).toEqual([]);
  });

  await test.step("a question about a corps that was replaced asks no more", async () => {
    // The screen cannot get there: the question goes with the connection. The last look before what cannot be taken back.
    await page.locator(`.army-cards .army[data-army="${first}"]`).click();
    await page.locator(".corps-tools .dissolve").click();
    await expect(page.locator("dialog.confirm")).toBeVisible();
    await page.evaluate((id) => {
      const { corpsViews } = window.sandtable.store as unknown as { corpsViews: { id: number; founded: number }[] };
      corpsViews.find((a) => a.id === id)!.founded += 1;
    }, first);
    await expect(page.locator("dialog.confirm")).toBeHidden();
  });

  await test.step("a new match says nothing of what waited in the last one", async () => {
    await pause(page);
    await page.evaluate((division) => {
      const g = window.sandtable as unknown as { store: typeof window.sandtable.store; matchKey: string };
      g.store.plans.joinLater(9, [division, division + 1, division + 2, division + 3]);
      g.matchKey = "another"; // as if the last snapshot had been of another match
    }, troops[0]);
    await rejoin(page);
    await expect(page.locator(".toast", { hasText: "새 판" }).first()).toBeVisible();
    await expect(told(page, 4)).toHaveCount(0);
    expect(await page.evaluate((id) => window.sandtable.store.plans.corpsOf(window.sandtable.store.division(id)!) > 0, troops[0])).toBe(true);
  });
});
