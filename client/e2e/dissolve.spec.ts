// Dissolving a corps, on the map of Europe while the match runs: an empty one goes at once, one with
// divisions after a question. Its divisions go on with what they do, in no corps, and the next new
// corps takes its place. Italy starts with three corps of eight divisions.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { goesOn, join, pause, resume } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8132), viewport: { width: 1440, height: 860 } });

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/dissolve-${name}.png` });
const card = (page: Page, corps: number) => page.locator(`.army-cards .army[data-army="${corps}"]`);
const dissolve = (page: Page) => page.locator(".corps-tools .dissolve");
const question = (page: Page) => page.locator("dialog.confirm");
const ids = (page: Page) => page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
/** The own divisions of a corps, or of none, as the server has them. */
const troops = (page: Page, corps: number) =>
  page.evaluate((id) => window.sandtable.store.divisions.filter((d) => d.own && d.army === id && !window.sandtable.store.isShip(d)).map((d) => d.id), corps);
const nextTo = (all: number[], id: number) => all[all.indexOf(id) + 1];
/** The numbers on the cards, in the order they stand. */
const numbers = (page: Page) => page.locator(".army-cards .army[data-army]:not(.fleet) .army-number").allTextContents();
const pick = (page: Page, divisions: number[]) => page.evaluate((list) => {
  const g = window.sandtable as unknown as { selectArmy(id: number): void; selected: Set<number>; updatePanel(): void };
  g.selectArmy(0);
  for (const id of list) g.selected.add(id);
  g.updatePanel();
}, divisions);

test("a corps is dissolved, and the next new one takes its place", async ({ page }) => {
  test.setTimeout(120_000);
  page.setDefaultTimeout(10_000);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "3" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
  const [first, second, third] = await ids(page);
  const away = await troops(page, second);

  await test.step("an empty corps goes at once", async () => {
    await pick(page, (await troops(page, third)).slice(0, 1));
    await page.keyboard.press("Control+4");
    await expect.poll(() => ids(page)).toHaveLength(4);
    const fourth = (await ids(page))[3];
    await pick(page, await troops(page, fourth));
    await page.keyboard.press("Control+3");
    await expect.poll(async () => (await troops(page, third)).length).toBe(8);
    await card(page, fourth).click();
    await dissolve(page).click();
    await expect(card(page, fourth)).toHaveCount(0);
    await expect(question(page)).toBeHidden();
    await expect.poll(() => ids(page)).toEqual([first, second, third]);
    expect(await page.evaluate(() => window.sandtable.army)).toBe(0);
  });

  await test.step("one with divisions, in a field army and on the march, asks first", async () => {
    await card(page, first).click();
    await card(page, second).click({ modifiers: ["Control"] });
    await page.locator(".formation .create-field").click();
    await expect(page.locator(".field-frame .army[data-army]")).toHaveCount(3);
    await page.keyboard.press("Escape");
    await card(page, second).click();
    await page.locator(".corps-tools .receive").click();
    // All of it walks to a province far away.
    await page.evaluate((id) => {
      const g = window.sandtable, s = g.store;
      const from = s.divisions.find((d) => d.own && d.army === id)!.province;
      const seen = new Map([[from, 0]]);
      for (const [at, n] of seen) for (const next of s.static!.neighbours[at]) {
        if (!seen.has(next) && s.provinces[next].own && s.static!.passable(next)) seen.set(next, n + 1);
      }
      const far = [...seen].at(-1)![0];
      (g as unknown as { sendToArmy(cmd: unknown): void }).sendToArmy({ case: "moveArmy", value: { armyId: id, destination: far } });
    }, second);
    const walking = () => page.evaluate((list) => window.sandtable.store.divisions.filter((d) => list.includes(d.id) && d.path.length > 0).length, away);
    await expect.poll(walking).toBeGreaterThan(5);

    await dissolve(page).click();
    await expect(question(page)).toContainText("해체하시겠습니까?");
    await expect(question(page)).toContainText("사단 8개가 군단 없음이 됩니다");
    await shot(page, "1-question");
    await question(page).getByRole("button", { name: "그대로 둡니다" }).click();
    await expect(card(page, second)).toBeVisible();
    await dissolve(page).click();
    await question(page).getByRole("button", { name: "군단 해체" }).click();
    await expect(card(page, second)).toHaveCount(0);
    await expect.poll(() => ids(page)).toEqual([first, third]);
    await expect.poll(() => troops(page, 0)).toEqual(away);
    expect(await walking()).toBeGreaterThan(5); // and goes on
    await expect(page.locator(".army-cards .loose")).toContainText("사단 8");
    // The others keep their numbers, as on the keys and in their names.
    expect(await numbers(page)).toEqual(["1", "3"]);
    await expect(page.locator(".field-frame .army[data-army]")).toHaveCount(2);
    expect(await page.evaluate(() => window.sandtable.store.production.receivers.length)).toBe(0);
    await shot(page, "2-loose");
    await page.keyboard.press("2");
    await expect(page.locator(".toast", { hasText: "2번 군단이 없습니다" })).toBeVisible();
    await page.keyboard.press("3");
    await expect(card(page, third)).toHaveAttribute("aria-pressed", "true");
  });

  await test.step("nothing of it is back after a reload", async () => {
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    expect(await ids(page)).toEqual([first, third]);
    expect(await troops(page, 0)).toEqual(away);
    await expect(page.locator(".field-frame .army[data-army]")).toHaveCount(2);
    await goesOn(page);
  });

  await test.step("the next new corps takes its place, also when there are nine and the match stands still", async () => {
    await page.locator(".army-cards .loose").click();
    await expect(page.locator(".roster")).toBeVisible();
    await pick(page, away.slice(0, 2));
    await page.keyboard.press("Control+9");
    await expect(page.locator(".toast", { hasText: "새 군단은 2번입니다" })).toBeVisible();
    await expect.poll(() => ids(page)).toEqual([first, second, third]);
    expect(await troops(page, second)).toEqual(away.slice(0, 2));
    expect(await numbers(page)).toEqual(["1", "2", "3"]);

    await pause(page);
    for (const id of away.slice(2)) {
      await pick(page, [id]);
      await page.keyboard.press("Control+9");
    }
    await resume(page);
    await expect.poll(() => ids(page)).toHaveLength(9);
    await pause(page);
    const nine = await ids(page);
    await pick(page, away.slice(0, 1));
    await expect(page.locator(".panel select.corps option[value=new]")).toHaveCount(0);
    await card(page, nine[4]).click();
    await dissolve(page).click();
    await question(page).getByRole("button", { name: "군단 해체" }).click();
    await expect(card(page, nine[4])).toHaveCount(0);
    await pick(page, away.slice(0, 1));
    await page.keyboard.press("Control+5");
    // It stands in the gap before the server has it, and the others keep their numbers.
    await expect(page.locator(".army.founding .army-number")).toHaveText("5");
    expect(await numbers(page)).toEqual(["1", "2", "3", "4", "6", "7", "8", "9"]);
    await shot(page, "3-nine");
    await resume(page);
    await expect.poll(() => troops(page, nine[4])).toEqual(away.slice(0, 1));
    expect(await ids(page)).toEqual(nine);
  });

  await test.step("once the corps that a hub raises for by hand is gone, it raises for none", async () => {
    const [one, , , last] = await ids(page);
    const hub = () => page.evaluate(() => {
      const g = window.sandtable as unknown as { store: typeof window.sandtable.store; showProvince(p: number): void; hl: { province: number }; updatePanel(): void };
      const at = g.store.provinces.findIndex((p) => p.own && p.hub > 0 && !p.inBattle);
      g.showProvince(at);
      g.hl.province = at;
      g.updatePanel();
    });
    await hub();
    const into = page.getByLabel("들어갈 군단");
    await expect(into).toHaveValue(String(one));
    await into.selectOption(String(last));
    await page.keyboard.press("Escape");
    await card(page, last).click();
    await dissolve(page).click();
    await question(page).getByRole("button", { name: "군단 해체" }).click();
    await hub();
    await expect(into).toHaveValue("0");
    await expect.poll(() => ids(page)).toHaveLength(8);
    await expect(into).toHaveValue("0");
    // The player chooses again, and it is as ever.
    await into.selectOption(String(nextTo(await ids(page), one)));
    await page.keyboard.press("Escape");
    await hub();
    await expect(into).toHaveValue(String(one));
  });

  await test.step("in a narrow window the bar is no higher for the two buttons, the brush in hand or not", async () => {
    // As many cards as leave the buttons their least room.
    for (const id of (await ids(page)).slice(5)) await page.evaluate((id) => {
      (window.sandtable as unknown as { sendToArmy(cmd: unknown): void }).sendToArmy({ case: "dissolveCorps", value: { armyId: id } });
    }, id);
    await expect.poll(() => ids(page)).toHaveLength(5);
    await page.keyboard.press("Escape");
    await card(page, third).click();
    await expect(dissolve(page)).toBeVisible();
    /** The height of the bar, and what it would be without the two buttons. */
    const heights = () => page.evaluate(() => {
      const bar = document.querySelector<HTMLElement>(".armybar")!;
      const two = [...bar.querySelectorAll<HTMLElement>(".receive, .dissolve")];
      const now = bar.offsetHeight;
      for (const b of two) b.style.display = "none";
      const without = bar.offsetHeight;
      for (const b of two) b.style.display = "";
      return { now, without, buttons: two.length };
    });
    // The brush just fits beside the tools in the second, and not with the two.
    for (const width of [1100, 1240]) {
      await page.setViewportSize({ width, height: 760 });
      for (const brush of [false, true]) {
        if (brush) await page.keyboard.press("g");
        await expect(page.locator(".tools .brush")).toBeVisible({ visible: brush });
        const { now, without, buttons } = await heights();
        expect([now, buttons], `${width} ${brush}`).toEqual([without, 2]);
        if (brush) await page.keyboard.press("g");
      }
    }
  });

  await test.step("what is raised for a corps is for none as soon as it is told to dissolve, also while the match stands still", async () => {
    await page.setViewportSize({ width: 1440, height: 860 });
    await page.keyboard.press("Escape");
    await pause(page);
    const last = (await ids(page)).at(-1)!;
    const name = await page.evaluate((id) => {
      const g = window.sandtable as unknown as { store: typeof window.sandtable.store; sendWorks(cmds: unknown[]): void };
      const province = g.store.provinces.findIndex((p) => p.own && p.hub > 0 && !p.inBattle);
      g.sendWorks([{ case: "raise", value: { province, unitType: 0, armyId: id, count: 1 } }]);
      return g.store.army(id)!.name;
    }, last);
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    const raised = (whom: string) => page.locator(".job-name", { hasText: `· ${whom}` });
    await expect(raised(name)).toHaveCount(1);
    await page.evaluate((id) => {
      (window.sandtable as unknown as { sendToArmy(cmd: unknown): void }).sendToArmy({ case: "dissolveCorps", value: { armyId: id } });
    }, last);
    await expect(raised("군단 없음")).toHaveCount(1);
    await expect(raised(name)).toHaveCount(0);
    expect(await page.evaluate(() => window.sandtable.store.status!.paused)).toBe(true);
    await page.locator('.mapmodes button[data-mode="political"]').click();
    await resume(page);
    await expect.poll(() => ids(page)).toHaveLength(4);
  });

  await test.step("an old notice of a corps that is gone does not lead to the new one that has its ID", async () => {
    const chosen = () => page.evaluate(() => window.sandtable.army);
    /** Founds the next corps with this one division. */
    const found = async (division: number) => {
      await pick(page, [division]);
      await page.keyboard.press("Control+9");
      await expect.poll(() => ids(page)).toHaveLength(5);
      const id = await page.evaluate((d) => window.sandtable.store.division(d)!.army, division);
      return page.evaluate((id) => {
        const { founded, name } = window.sandtable.store.army(id)!;
        return { id, founded, name };
      }, id);
    };
    const old = await found(away[0]);
    await page.evaluate((id) => {
      const g = window.sandtable, s = g.store;
      const { province } = s.divisions.find((d) => d.own && d.army === id)!;
      const next = s.static!.neighbours[province].find((p) => s.provinces[p].own && s.static!.passable(p))!;
      (g as unknown as { sendToArmy(cmd: unknown): void }).sendToArmy({ case: "moveArmy", value: { armyId: id, destination: next } });
    }, old.id);
    // Its division may still be on a march of its own, from before: then there is nobody to gather, which is told as well.
    const notice = page.locator(".notice-log button", { hasText: new RegExp(`^${old.name} · (모두 모였습니다|모을 사단이 없습니다)`) });
    await page.locator(".log-button").click();
    await expect(notice).toHaveCount(1, { timeout: 60_000 });
    await page.keyboard.press("Escape");
    await notice.click();
    expect(await chosen()).toBe(old.id);
    await dissolve(page).click();
    await question(page).getByRole("button", { name: "군단 해체" }).click();
    await expect.poll(() => ids(page)).toHaveLength(4);
    const later = await found(away[1]);
    expect(later.id).toBe(old.id);
    expect(later.founded).toBeGreaterThan(old.founded);
    await page.keyboard.press("Escape");
    await notice.click();
    expect(await chosen()).toBe(0);
  });
});
