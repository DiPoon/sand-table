// Fronts in pieces and the painting tools, on the map of Europe while the match
// runs (issues #66, #67, #70). Lakes cut the Nordic border with the Soviets in
// four; one click on Soviet land takes it all, and so does one on our own;
// the German border is over the sea. The brush adds to the occupation that stands last, and Shift, E, [ and ]
// change what is in hand in the middle of a stroke.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { applied, clickCell, focus, goesOn, join, pause, planned, pointAt, redrawn, resume, stroke } from "./army-match";

test.use({ baseURL: process.env.SANDTABLE_URL ?? "http://127.0.0.1:8112", viewport: { width: 1280, height: 760 } });

async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/fronts-${name}.png` });
}

type Border = { friendly: number; hostile: number };
type Drawn = { hl: { stroke?: { mission: { borders: Border[]; targets: number[] } | null } } };

/** The preview the pointer draws now. */
const preview = (page: Page) => page.evaluate(() => (window.sandtable as unknown as Drawn).hl.stroke?.mission ?? null);

/** Waits until the painted provinces are these. */
async function painted(page: Page, cells: number[]) {
  const sorted = [...cells].sort((a, b) => a - b);
  await expect.poll(async () => (await preview(page))?.targets).toEqual(sorted);
}

/** Some ticks later: what the player holds down has to live through them. */
async function ticks(page: Page, n = 3) {
  const at = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
}

test("a front takes every piece of the border, and painting changes tools on the way", async ({ page }) => {
  test.setTimeout(300_000);
  await join(page, "alice", "nordic");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);

  const { soviet, moscow, stockholm, kolding, west, armies } = await page.evaluate(() => {
    const s = window.sandtable.store;
    const st = s.static!;
    const named = (name: string) => st.provinces.find((p) => p.name === name)!.id;
    const of = (key: string) => st.factions.find((f) => f.key === key)!.id;
    // Five provinces of ours in a row, away from any border. A straight stroke from one to the
    // next crosses no other.
    const geo = window.sandtable.geometry!;
    const straight = (p: number, q: number) => geo.crossed(geo.sites[p], geo.sites[q]).every((c) => c === p || c === q);
    const own = (p: number) => st.passable(p) && s.provinces[p].controller === s.factionId;
    const inland = (p: number) => own(p) && st.neighbours[p].every(own);
    const row = (from: number) => {
      const line = [from];
      while (line.length < 5) {
        const next = st.neighbours[line.at(-1)!].find((q) => inland(q) && straight(line.at(-1)!, q) && !line.some((p) => p === q) &&
          line.slice(0, -1).every((p) => !st.neighbours[p].includes(q)));
        if (next === undefined) return null;
        line.push(next);
      }
      return line;
    };
    const west = st.provinces.map((p) => (inland(p.id) ? row(p.id) : null)).find((line) => line !== null)!;
    return {
      soviet: of("soviet"), moscow: named("모스크바"), stockholm: named("스톡홀름"), kolding: named("콜링"), west,
      armies: s.corps().map((a) => a.id),
    };
  });
  const [first, second] = armies;
  const owners = (cells: number[]) =>
    page.evaluate((cells) => [...new Set(cells.map((p) => window.sandtable.store.provinces[p].controller))], cells);

  await test.step("one click on Soviet land, far from the border, takes all four sections", async () => {
    await page.keyboard.press("1");
    await page.keyboard.press("f");
    await focus(page, moscow);
    await pointAt(page, moscow);
    await expect(page.locator(".hint")).toContainText("소련 전선 · 국경 ");
    const seen = (await preview(page))!;
    expect(seen.borders).toHaveLength(26);
    expect(await owners(seen.borders.map((b) => b.hostile))).toEqual([soviet]);
    await clickCell(page, moscow);
    const army = await applied(page, first);
    // What the pointer showed is what was ordered.
    expect(army.queue[0].borders).toEqual(seen.borders);
    expect(army.queue[0]).toMatchObject({ nations: [soviet], everyone: false });
    await expect(page.locator(".queue .task-name").first()).toContainText("소련 전선 · 국경 ");
    await page.locator(".attack").click();
    await focus(page, seen.borders[0].friendly);
    await shot(page, "66-soviet");
  });

  await test.step("one on our own land takes all of its borders, and not those of our land over the sea", async () => {
    await page.keyboard.press("2");
    await page.keyboard.press("f");
    await focus(page, kolding);
    await pointAt(page, kolding);
    await expect(page.locator(".hint")).toContainText("국경과 해안 전선 · 국경 ");
    await focus(page, stockholm);
    await pointAt(page, stockholm);
    await expect(page.locator(".hint")).toContainText("국경과 해안 전선 · 국경 ");
    await shot(page, "66-whole-preview");
    await clickCell(page, stockholm);
    const army = await applied(page, second);
    expect(army.queue[0].everyone).toBe(true);
    expect(army.queue[0].borders).toHaveLength(26);
    expect(await owners(army.queue[0].borders.map((b) => b.hostile))).toEqual([soviet]);
    // Editing it takes the other kind by the same rule, and back.
    await page.locator(".queue .edit").first().click();
    await focus(page, moscow);
    await clickCell(page, moscow);
    expect((await applied(page, second)).queue[0]).toMatchObject({ nations: [soviet], everyone: false });
    await page.locator("button.cancel").click();
    await expect.poll(async () => (await applied(page, second)).queue.length).toBe(0);
  });

  await test.step("the corps has a post in every section, and keeps the front over a reload", async () => {
    await ticks(page, 3);
    const uncovered = () => page.evaluate((id) => {
      const s = window.sandtable.store;
      const cells = new Set(s.army(id)!.queue[0].borders.map((b) => b.friendly));
      const posts = new Set(s.divisions.filter((d) => d.own && d.army === id).map((d) => d.post));
      let empty = 0;
      while (cells.size) {
        const section = [[...cells][0]];
        cells.delete(section[0]);
        for (const p of section) for (const q of s.static!.neighbours[p]) if (cells.delete(q)) section.push(q);
        if (!section.some((p) => posts.has(p))) empty++;
      }
      return empty;
    }, first);
    await expect.poll(uncovered).toBe(0);
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await goesOn(page);
    expect((await applied(page, first)).queue[0]).toMatchObject({ nations: [soviet], everyone: false });
    await expect.poll(uncovered).toBe(0);
  });

  // The second corps stands in Jutland, and no road leads from there to the Soviets: half of the first makes one that does.
  const third = await test.step("half of the corps makes another one", async () => {
    await page.evaluate((id) => {
      const g = window.sandtable;
      const half = g.store.divisions.filter((d) => d.own && d.army === id).slice(0, 4);
      g.selected.clear();
      for (const d of half) g.selected.add(d.id);
      (g as unknown as { updatePanel(): void }).updatePanel();
    }, first);
    await page.keyboard.press("Control+3");
    await page.waitForFunction(() => window.sandtable.store.corps().length === 3);
    await page.keyboard.press("Escape");
    return page.evaluate(() => window.sandtable.store.corps()[2].id);
  });

  await test.step("a field army shares the pieces among its corps", async () => {
    await page.keyboard.press("1");
    await page.locator("button.cancel").click();
    await page.locator(`.army[data-army="${third}"]`).click({ modifiers: ["Control"] });
    await page.locator("button.create-field").click();
    const field = await page.waitForFunction(() => window.sandtable.store.armies.find((a) => a.field)?.id).then((h) => h.jsonValue());
    await page.waitForFunction((f) => window.sandtable.store.corps().filter((c) => c.parent === f).length === 2, field);
    await page.locator(".army.field-army").click();
    await page.keyboard.press("f");
    await focus(page, moscow);
    await clickCell(page, moscow);
    await applied(page, field!);
    await page.locator(".attack").click();
    await page.waitForFunction((f) => window.sandtable.store.army(f!)!.sectors.length > 0, field);
    const army = (await applied(page, field!))!;
    expect(army.sectors).toHaveLength(14);
    expect(new Set(army.sectors.map((s) => s.corps))).toEqual(new Set([first, third]));
    await focus(page, army.sectors[0].province);
    await shot(page, "66-field");
    await page.locator("button.disband-field").click();
    await page.waitForFunction(() => !window.sandtable.store.armies.some((a) => a.field));
  });

  await test.step("two corps told the whole border each spread over it as if alone", async () => {
    for (const key of ["1", "3"]) {
      await page.keyboard.press(key);
      await page.keyboard.press("f");
      await focus(page, stockholm);
      await clickCell(page, stockholm);
      await applied(page, key === "1" ? first : third);
      await page.locator(".attack").click();
      await page.keyboard.press("Escape");
    }
    // Fourteen provinces, and four divisions in each corps: no two of the same corps on one province.
    // Which of them they are goes by where its divisions come from, not by where the other corps stands.
    const posts = () => page.evaluate((corps) => {
      const s = window.sandtable.store;
      return corps.map((id) => {
        const cells = new Set(s.army(id)!.queue[0].borders.map((b) => b.friendly));
        const posts = s.divisions.filter((d) => d.own && d.army === id).map((d) => d.post);
        return { cells: cells.size, divisions: posts.length, held: new Set(posts.filter((p) => cells.has(p))).size };
      });
    }, [first, third]);
    const spread = { cells: 14, divisions: 4, held: 4 };
    await expect.poll(posts).toEqual([spread, spread]);
    const gaps = async (key: string) => {
      await page.keyboard.press(key);
      return page.locator(".task-status").first().textContent();
    };
    await pause(page);
    expect(await gaps("3")).toBe(await gaps("1"));
    await focus(page, west[2]);
    await shot(page, "66-two-corps");
    for (const key of ["1", "3"]) {
      await page.keyboard.press(key);
      await page.locator("button.cancel").click();
    }
    await expect.poll(async () => (await applied(page, third)).queue.length).toBe(0);
    await resume(page);
  });

  const held = page.locator(".held-tool");
  const pressed = (name: "brush" | "erase") => expect(page.locator(`button.${name}`)).toHaveAttribute("aria-pressed", "true");

  await test.step("painting after an occupation adds to it, while anything else is refused", async () => {
    await page.keyboard.press("1");
    await page.keyboard.press("g");
    await focus(page, west[2]);
    await stroke(page, west[0], west[1]);
    await page.mouse.up();
    expect((await applied(page, first)).queue[0].targets).toEqual([west[0], west[1]].sort((a, b) => a - b));
    await page.keyboard.press("Escape");
    await page.locator("button.append").click();
    await expect(page.locator(".toast", { hasText: "지금의 지역 점령에 칸을 더합니다" })).toBeVisible();
    await page.keyboard.press("g");
    await expect(page.locator(".slot")).toHaveText("1번 수정");
    await stroke(page, west[3]);
    await page.mouse.up();
    const army = await applied(page, first);
    expect(army.queue).toHaveLength(1);
    expect(army.queue[0].targets).toEqual([west[0], west[1], west[3]].sort((a, b) => a - b));
    // The front tool does not take the occupation for the one being edited.
    await page.keyboard.press("f");
    await clickCell(page, west[0]);
    await expect(page.locator(".toast", { hasText: "지역 점령은 자동으로 종료되지 않는 지속 임무" })).toBeVisible();
    expect((await applied(page, first)).queue[0].targets).toEqual(army.queue[0].targets);
    await page.locator("button.cancel").click();
    await expect.poll(async () => (await applied(page, first)).queue.length).toBe(0);
  });

  await test.step("Shift erases for as long as it is held, in the middle of a stroke of a running match", async () => {
    await page.keyboard.press("1");
    await page.keyboard.press("g");
    await pointAt(page, west[0]);
    await expect(held).toHaveText("브러시 · 한 칸");
    await page.mouse.down();
    for (const p of west.slice(1, 4)) await pointAt(page, p);
    await painted(page, west.slice(0, 4));
    await ticks(page);
    await page.keyboard.down("Shift");
    await expect(held).toHaveText("지우개 · 한 칸");
    await pressed("erase");
    // What is under the pointer stays until the pointer comes back to it.
    await painted(page, west.slice(0, 4));
    await pointAt(page, west[2]);
    await painted(page, [west[0], west[1], west[3]]);
    await shot(page, "70-shift");
    await ticks(page);
    await page.keyboard.up("Shift");
    await expect(held).toHaveText("브러시 · 한 칸");
    await pressed("brush");
    for (const p of west.slice(3)) await pointAt(page, p);
    await painted(page, [west[0], west[1], west[3], west[4]]);
    await page.mouse.up();
    expect((await applied(page, first)).queue[0].targets).toEqual([west[0], west[1], west[3], west[4]].sort((a, b) => a - b));
  });

  await test.step("E swaps brush and eraser, and [ and ] change the size", async () => {
    await page.keyboard.press("e");
    await pressed("erase");
    await expect(held).toHaveText("지우개 · 한 칸");
    await stroke(page, west[4]);
    await page.mouse.up();
    expect((await applied(page, first)).queue[0].targets).toEqual([west[0], west[1], west[3]].sort((a, b) => a - b));
    await page.keyboard.press("]");
    await expect(held).toHaveText("지우개 · 인접 1칸까지");
    await expect(page.locator("select.size")).toHaveValue("2");
    await page.keyboard.press("]");
    await page.keyboard.press("]");
    await expect(held).toHaveText("지우개 · 인접 2칸까지");
    await page.keyboard.press("e");
    await expect(held).toHaveText("브러시 · 인접 2칸까지");
    await pointAt(page, west[2]);
    await shot(page, "70-size");
    await page.keyboard.press("[");
    await page.keyboard.press("[");
    await page.keyboard.press("[");
    await expect(held).toHaveText("브러시 · 한 칸");
    // E under Shift does not outlast it.
    await page.keyboard.down("Shift");
    await page.keyboard.press("e");
    await pressed("erase");
    await page.keyboard.up("Shift");
    await pressed("brush");
    // The speed stays with + and -.
    expect(await page.evaluate(() => window.sandtable.store.status!.speed)).toBe(5);
  });

  await test.step("the brush is still in hand after the last province was erased", async () => {
    await page.keyboard.down("Shift");
    await stroke(page, west[0], west[1], west[2], west[3]);
    await page.mouse.up();
    await page.keyboard.up("Shift");
    await expect.poll(async () => (await applied(page, first)).queue.length).toBe(0);
    await expect(held).toHaveText("브러시 · 한 칸");
    await stroke(page, west[4]);
    await page.mouse.up();
    expect((await applied(page, first)).queue).toMatchObject([{ targets: [west[4]] }]);
  });

  await test.step("the eraser has nothing to do without an occupation, and says so", async () => {
    await page.locator("button.cancel").click();
    await expect.poll(async () => (await planned(page, first)).queue.length).toBe(0);
    await page.keyboard.press("g");
    await page.keyboard.press("e");
    await expect(page.locator(".toast", { hasText: "지울 지역 점령이 없습니다" })).toBeVisible();
    await pressed("brush");
    await page.keyboard.down("Shift");
    await stroke(page, west[0], west[1]);
    await expect(page.locator(".hint")).toContainText("지울 지역 점령이 없습니다");
    await page.mouse.up();
    await page.keyboard.up("Shift");
    expect((await applied(page, first)).queue).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(held).toBeHidden();
  });

  await test.step("V starts, C stops, X takes back all; Shift+X does from the list of divisions", async () => {
    const now = () => applied(page, first);
    for (const [name, key] of [["attack", "V"], ["stop", "C"], ["cancel", "X"]]) {
      await expect(page.locator(`.run .${name} kbd`)).toHaveText(key);
    }
    const front = async () => {
      await page.keyboard.press("1");
      await page.keyboard.press("f");
      await focus(page, moscow);
      // A notice that has just gone from under a resting pointer keeps its place, and the click on it, for a while.
      const { x, y } = await page.evaluate((id) => window.sandtable.screenOf(id)!, moscow);
      await page.mouse.move(x, y - 120);
      await clickCell(page, moscow);
      await page.keyboard.press("Escape");
      expect((await now()).queue).toHaveLength(1);
      await page.keyboard.press("1");
    };
    await page.keyboard.press("v");
    await expect(page.locator(".toast", { hasText: "실행할 작전이 없습니다" })).toBeVisible();
    await front();
    await page.keyboard.press("v");
    await expect.poll(async () => (await now()).running).toBe(true);
    await page.keyboard.press("c");
    await expect.poll(async () => (await now()).running).toBe(false);
    expect((await now()).queue).toHaveLength(1);
    await page.keyboard.press("x");
    await expect.poll(async () => (await now()).queue.length).toBe(0);
    await front();
    await page.locator(".panel .roster [data-division]").first().click();
    await expect(page.locator(".hint")).toContainText("Shift+X");
    await page.keyboard.press("x"); // the division alone
    expect((await now()).queue).toHaveLength(1);
    await page.keyboard.press("Shift+X");
    await expect.poll(async () => (await now()).queue.length).toBe(0);
    await expect(page.locator(".toast", { hasText: "명령을 모두 취소했습니다" })).toBeVisible();
    await shot(page, "70-cancel-from-list");
    await pause(page);
  });
});
