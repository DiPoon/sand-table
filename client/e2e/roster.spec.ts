// The list of the divisions of a corps, on the map of Europe while the match
// runs at full speed: France puts most of its divisions in its first corps,
// and picks, moves and finds them from the list. Every tick redraws it, which
// must not scroll it, drop what is picked, or end a click or a drag.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import type { Told } from "../src/line";
import { clickCell, fitted, join, pause, redrawn, resume, settled } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8105), viewport: { width: 1280, height: 760 } });

async function ticks(page: Page, n: number) {
  const at = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
}

const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const row = (page: Page, id: number) => page.locator(`.roster-list li[data-division="${id}"]`);
const listed = (page: Page) =>
  page.locator(".roster-list li[data-division]").evaluateAll((rows) => rows.map((r) => Number((r as HTMLElement).dataset.division)));
const selected = (page: Page) => page.evaluate(() => [...window.sandtable.selected]);
/** The divisions the list shows as selected. */
const marked = (page: Page) =>
  page.locator('.roster-list li[aria-selected="true"]').evaluateAll((rows) => rows.map((r) => Number((r as HTMLElement).dataset.division)));
const armyOf = (page: Page, ids: number[]) =>
  page.evaluate((ids) => ids.map((id) => window.sandtable.store.division(id)!.army), ids);
const scrolled = (page: Page) => page.locator(".roster-list").evaluate((l) => l.scrollTop);

async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/roster-${name}.png` });
}

/** A point on a row that is in sight. */
async function on(page: Page, id: number) {
  const b = (await row(page, id).boundingBox())!;
  return { x: b.x + 60, y: b.y + b.height / 2 };
}

test("the divisions of a corps as a list, while the match runs", async ({ page }) => {
  test.setTimeout(360_000); // it waits for many ticks, on the largest map
  await join(page, "alice", "france");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
  const [first, second, third, ...others] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));

  await test.step("a corps lists its divisions by type and number, with a count of each type", async () => {
    await card(page, first).click();
    await expect(page.locator(".roster-head strong")).toHaveText("1 · 제1군단");
    await expect(page.locator(".roster-kinds button")).toHaveText(["보병 6", "돌파 1", "기갑 1"]);
    const names = page.locator(".roster-list .name");
    await expect(names.first()).toHaveText("제1보병사단");
    await expect(names.last()).toHaveText("제1기갑사단");
    const [at] = await listed(page);
    const place = await page.evaluate((id) => {
      const s = window.sandtable.store;
      return s.static!.provinces[s.division(id)!.province].name;
    }, at);
    await expect(row(page, at).locator(".place")).toHaveText(`보병 · ${place}`);
    await expect(row(page, at).locator(".doing")).toHaveText("정지");
    await expect(row(page, at).locator(".minibars")).toHaveAttribute("title", /^병력 .* \/ .* · 조직력 .* \/ /);
  });

  await test.step("picked by type and with Ctrl, they go to a corps by the number keys and leave the list", async () => {
    for (const corps of [...others, third, second]) {
      await card(page, corps).click();
      const [infantry, ...rest] = await page.locator(".roster-kinds button").all();
      await infantry.click();
      expect(await selected(page)).toHaveLength(6);
      if (corps !== second) for (const kind of rest) await kind.click({ modifiers: ["Control"] });
      const ids = await selected(page);
      await page.keyboard.press("Control+1");
      await expect.poll(() => listed(page)).toHaveLength(8 - ids.length);
      expect(await selected(page)).toEqual([]);
      await expect.poll(() => armyOf(page, ids)).toEqual(ids.map(() => first));
    }
    await card(page, first).click();
    expect((await listed(page)).length).toBe(46);
  });

  const view = () => page.evaluate(() => [window.sandtable.cam.x, window.sandtable.cam.y, window.sandtable.cam.scale]);

  await test.step("only the rows near those in sight are laid out; the others are as high, with any font", async () => {
    const list = page.locator(".roster-list");
    /** How the first and the last row are laid out, and how high the list is, with that of its rows laid out. */
    const laid = () => list.evaluate((l) => {
      const rows = [...l.querySelectorAll<HTMLElement>("li[data-division]")];
      const how = (li: HTMLElement) => getComputedStyle(li).contentVisibility;
      return { first: how(rows[0]), last: how(rows.at(-1)!), high: [...new Set(rows.map((r) => r.offsetHeight))] };
    });
    /** Lists the corps anew. */
    const height = async () => {
      await page.evaluate(() => window.sandtable.selectArmy(0));
      await expect(page.locator(".roster")).toBeHidden();
      await card(page, first).click();
      const ends = { first: "visible", last: "hidden" };
      await expect.poll(laid).toMatchObject(ends); // from the first frame that shows the list
      const { high } = await laid();
      expect(high).toHaveLength(1);
      await list.evaluate((l) => (l.scrollTop = l.scrollHeight));
      await expect.poll(laid).toEqual({ first: "hidden", last: "visible", high });
      await list.evaluate((l) => (l.scrollTop = 0));
      await expect.poll(laid).toEqual({ ...ends, high });
      return high[0];
    };
    const usual = await height();
    const style = await page.addStyleTag({ content: ".roster-list .name { line-height: 40px; }" });
    expect(await height()).toBeGreaterThan(usual);
    await style.evaluate((s) => (s as HTMLElement).remove());
    expect(await height()).toBe(usual);
  });

  await test.step("no row in sight is empty: not one that the keyboard went to, nor after changes while the list was off the screen", async () => {
    /**
     * The rows in sight that are not laid out, once the browser has drawn: the list hears that it was scrolled, or has
     * another size, only in the next frame, before that is on the screen. `redrawn` waits for the map, which may be done already.
     */
    const empty = () => page.locator(".roster-list").evaluate(async (l) => {
      for (let n = 0; n < 2; n++) await new Promise((drawn) => requestAnimationFrame(drawn));
      const { top, bottom } = l.getBoundingClientRect();
      const inSight = [...l.querySelectorAll("li[data-division]")].filter((li) => li.getBoundingClientRect().bottom > top && li.getBoundingClientRect().top < bottom);
      return inSight.length ? inSight.filter((li) => getComputedStyle(li).contentVisibility !== "visible").length : -1;
    });
    const ids = await listed(page);
    await row(page, ids.at(-1)!).focus();
    expect(await scrolled(page)).toBeGreaterThan(0);
    expect(await empty()).toBe(0);
    // Put away and listed again before the browser draws: to it the list was never off the screen, nor scrolled.
    await page.locator(".roster-list").evaluate((l) => (l.scrollTop = 0));
    expect(await empty()).toBe(0);
    await page.evaluate((id) => (window.sandtable.selectArmy(0), window.sandtable.selectArmy(id)), first);
    await redrawn(page);
    expect(await empty()).toBe(0);
    // Higher by more than is laid out ahead, and not scrolled by that.
    const wide = page.viewportSize()!;
    await page.setViewportSize({ ...wide, height: wide.height + 800 });
    await expect.poll(() => page.locator(".roster-list").evaluate((l) => l.clientHeight)).toBeGreaterThan(1000);
    expect(await empty()).toBe(0);
    await page.setViewportSize(wide);
    expect(await empty()).toBe(0);

    const style = await page.addStyleTag({ content: ".panel.listing { display: none; }" });
    const move = (to: number) => page.evaluate(([id, to]) => window.sandtable.session.command({ case: "assignDivisions", value: { divisionIds: [id], armyId: to, newCorps: false } }), [ids[0], to]);
    await move(third);
    await expect.poll(() => listed(page)).toEqual(ids.slice(1));
    await ticks(page, 3);
    await style.evaluate((s) => (s as HTMLElement).remove());
    await expect.poll(empty).toBe(0);
    await move(first);
    await expect.poll(() => listed(page)).toEqual(ids);
    expect(await empty()).toBe(0);
  });

  await test.step("no frame shows only empty rows while the keyboard scrolls", async () => {
    // Rows so far apart that it is a long way, as in a corps of hundreds.
    const style = await page.addStyleTag({ content: ".roster-list li[data-division] { margin-bottom: 300px; }" });
    const list = page.locator(".roster-list");
    const { x, y, width, height } = (await list.boundingBox())!;
    const cdp = await page.context().newCDPSession(page);
    const reader = await page.context().newPage(); // reads the pictures, so that the game does not wait for it
    await page.bringToFront();
    const frames: string[] = [];
    cdp.on("Page.screencastFrame", ({ data, sessionId }) => {
      frames.push(data);
      void cdp.send("Page.screencastFrameAck", { sessionId }).catch(() => {}); // the last one may come after the end
    });
    const at = () => list.evaluate((l) => Math.round((100 * l.scrollTop) / (l.scrollHeight - l.clientHeight)));
    const ids = await listed(page);
    await row(page, ids[0]).focus();
    await cdp.send("Page.startScreencast", { format: "jpeg", quality: 80 });
    for (const [key, times, there] of [["End", 1, 100], ["Home", 1, 0], ["PageDown", 80, 100], ["PageUp", 80, 0]] as const) {
      for (let n = 0; n < times; n++) {
        await page.keyboard.down(key); // again and again, as while it is held
        await page.waitForTimeout(20);
      }
      await page.keyboard.up(key);
      await expect.poll(at, key).toBe(there);
      await redrawn(page);
    }
    await cdp.send("Page.stopScreencast");
    const box = { x: Math.round(x), y: Math.round(y), width: Math.round(width), height: Math.round(height) };
    const written: boolean[] = [];
    for (const data of frames) {
      written.push(await reader.evaluate(async ({ data, x, y, width, height }) => {
        const c = new OffscreenCanvas(width, height).getContext("2d")!;
        c.drawImage(await createImageBitmap(await (await fetch(`data:image/jpeg;base64,${data}`)).blob()), -x, -y);
        return c.getImageData(0, 0, width - 20, height).data.some((v, i) => i % 4 === 0 && v > 130); // not the bar at the right
      }, { data, ...box }));
    }
    await reader.close();
    expect(written.length).toBeGreaterThan(20);
    expect(written.filter((w) => !w)).toHaveLength(0);
    // However many keys come before the browser draws, the list is laid out once for them.
    const moved = await list.evaluate(async (l) => {
      l.scrollTop = 0;
      for (let n = 0; n < 5; n++) l.firstElementChild!.dispatchEvent(new KeyboardEvent("keydown", { key: "PageDown", repeat: true, bubbles: true, cancelable: true }));
      const before = l.scrollTop;
      await new Promise((drawn) => requestAnimationFrame(drawn));
      return [before, Math.round(l.scrollTop / (l.clientHeight * 0.875))];
    });
    expect(moved).toEqual([0, 5]);
    await style.evaluate((s) => (s as HTMLElement).remove());
    await list.evaluate((l) => (l.scrollTop = 0));
  });

  await test.step("after a move the same spot, clicked again at once, picks the row that came up; the map stays", async () => {
    // Also where it stays in the list, in the section of the corps it went to.
    for (const together of [false, true]) {
      await card(page, first).click();
      if (together) await card(page, second).click({ modifiers: ["Control"] });
      const [moved, next] = await listed(page);
      const spot = await on(page, moved);
      await page.mouse.move(spot.x, spot.y);
      await page.mouse.down({ clickCount: 1 });
      await page.mouse.up({ clickCount: 1 });
      expect(await selected(page)).toEqual([moved]);
      await fitted(page);
      const at = await view();
      await page.keyboard.press("Control+2");
      await expect.poll(async () => (await listed(page))[0]).toBe(next);
      // Within the time of a double click: the browser counts it as the second.
      await page.mouse.down({ clickCount: 2 });
      await page.mouse.up({ clickCount: 2 });
      expect(await selected(page)).toEqual([next]);
      await ticks(page, 2);
      await fitted(page);
      expect(await view()).toEqual(at);
      await expect.poll(() => armyOf(page, [moved])).toEqual([second]);
      // Back where it was, for the steps below.
      await card(page, second).click();
      await row(page, moved).click();
      await page.keyboard.press("Control+1");
      await expect.poll(() => armyOf(page, [moved])).toEqual([first]);
    }
  });

  await test.step("one picked that leaves the list another way is no longer picked", async () => {
    await card(page, first).click();
    const [, a, b] = await listed(page);
    await row(page, a).click();
    await row(page, b).click({ modifiers: ["Control"] });
    // Not by the player's hand, as a staff or a formation of its own would one day.
    await page.evaluate(([b, third]) => window.sandtable.session.command({ case: "assignDivisions", value: { divisionIds: [b], armyId: third, newCorps: false } }), [b, third]);
    await expect.poll(() => armyOf(page, [b])).toEqual([third]);
    await expect(row(page, b)).toHaveCount(0);
    expect(await selected(page)).toEqual([a]);
    await expect(page.locator(".roster-count")).toHaveText("사단 1개 선택");
    await page.evaluate(([b, first]) => window.sandtable.session.command({ case: "assignDivisions", value: { divisionIds: [b], armyId: first, newCorps: false } }), [b, first]);
    await expect(row(page, b)).toHaveCount(1);
    expect(await selected(page)).toEqual([a]);
  });

  await test.step("a click picks one, Ctrl adds and takes away, Shift picks all up to there; the list stays", async () => {
    const ids = await listed(page);
    await row(page, ids[1]).click();
    expect(await selected(page)).toEqual([ids[1]]);
    await row(page, ids[4]).click({ modifiers: ["Control"] });
    await row(page, ids[6]).click({ modifiers: ["Control"] });
    await row(page, ids[4]).click({ modifiers: ["Control"] });
    expect(await selected(page)).toEqual([ids[1], ids[6]]);
    await row(page, ids[2]).click();
    await row(page, ids[5]).click({ modifiers: ["Shift"] });
    expect(await selected(page)).toEqual(ids.slice(2, 6));
    await ticks(page, 7); // the list was written anew meanwhile
    expect(await marked(page)).toEqual(ids.slice(2, 6));
    expect(await listed(page)).toEqual(ids);
    await shot(page, "picked");
  });

  await test.step("the ticks leave the list where it was scrolled to", async () => {
    const picked = await selected(page);
    await page.locator(".roster-list").hover();
    await page.mouse.wheel(0, 600);
    await expect.poll(() => scrolled(page)).toBe(600);
    await ticks(page, 10);
    expect(await scrolled(page)).toBe(600);
    expect(await selected(page)).toEqual(picked);
  });

  await test.step("a row says what is so when it comes into sight, and goes on saying it", async () => {
    // Only the rows near those in sight are kept up to date. Here one far from them changes.
    const ids = await listed(page);
    const last = ids.at(-1)!;
    const strength = (id: number) => row(page, id).locator(".minibars").getAttribute("title");
    const before = await strength(last);
    const wound = (id: number, by: number) => page.evaluate(([id, by]) => {
      const { store } = window.sandtable;
      const real = store.division.bind(store);
      store.division = (asked) => {
        const d = real(asked);
        return d && asked === id ? { ...d, strength: d.strength - by } : d;
      };
    }, [id, by]);
    await page.locator(".roster-list").evaluate((l) => (l.scrollTop = 0));
    await ticks(page, 2);
    await wound(last, 1234);
    await ticks(page, 2);
    await pause(page); // then no view comes to write it
    await settled(page);
    expect(await strength(last)).toBe(before);
    await page.locator(".roster-list").evaluate((l) => (l.scrollTop = l.scrollHeight));
    await expect.poll(() => strength(last)).not.toBe(before);
    await resume(page);
    const worn = await strength(last);
    await wound(last, 1234);
    await expect.poll(() => strength(last)).not.toBe(worn);
    await page.locator(".roster-list").evaluate((l) => (l.scrollTop = 600));
  });

  /** A row in the middle of what is in sight, and the next two. */
  const inSight = async () => {
    const ids = await listed(page);
    const at = await page.locator(".roster-list").evaluate((l) => {
      const b = l.getBoundingClientRect();
      return Number(document.elementFromPoint(b.x + 60, b.y + b.height / 2)!.closest<HTMLElement>("li")!.dataset.division);
    });
    return ids.slice(ids.indexOf(at), ids.indexOf(at) + 3);
  };

  await test.step("a press that lasts over several ticks is still a click", async () => {
    const [id] = await inSight();
    const at = await on(page, id);
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await ticks(page, 5);
    await page.mouse.up();
    await expect.poll(() => selected(page)).toEqual([id]);
  });

  await test.step("a drag to the card of another corps moves what is picked; the list stays where it was", async () => {
    const ids = await inSight();
    await row(page, ids[0]).click();
    await row(page, ids[2]).click({ modifiers: ["Shift"] });
    const before = await listed(page);
    const from = await on(page, ids[1]);
    const to = (await card(page, third).boundingBox())!;
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x - 60, from.y + 40, { steps: 3 });
    await ticks(page, 4);
    await expect(page.locator(".roster-drag")).toHaveText("사단 3");
    await page.mouse.move(to.x + 30, to.y + 20, { steps: 5 });
    await ticks(page, 4);
    await expect(card(page, third)).toHaveClass(/drop/);
    await shot(page, "drag");
    await page.mouse.up();
    await expect(page.locator(".roster-drag")).toHaveCount(0);
    await expect(page.locator(".army.drop")).toHaveCount(0);
    await expect.poll(() => listed(page)).toEqual(before.filter((id) => !ids.includes(id)));
    expect(await selected(page)).toEqual([]);
    expect(await scrolled(page)).toBe(600);
    await expect.poll(() => armyOf(page, ids)).toEqual(ids.map(() => third));
  });

  await test.step("one that is not picked is dragged alone, and nothing moves when it is let go elsewhere", async () => {
    const [a, b] = await inSight();
    await row(page, a).click();
    const before = await listed(page);
    const drag = async (to: { x: number; y: number }) => {
      const from = await on(page, b);
      await page.mouse.move(from.x, from.y);
      await page.mouse.down();
      await page.mouse.move(to.x, to.y, { steps: 5 });
      await page.mouse.up();
    };
    const own = (await card(page, first).boundingBox())!;
    for (const to of [{ x: 500, y: 300 }, { x: own.x + 30, y: own.y + 20 }]) {
      await drag(to);
      await ticks(page, 3);
      expect(await listed(page)).toEqual(before);
      expect(await selected(page)).toEqual([b]);
    }
    const to = (await card(page, second).boundingBox())!;
    await drag({ x: to.x + 30, y: to.y + 20 });
    await expect.poll(() => armyOf(page, [a, b])).toEqual([first, second]);
    // With nothing picked any more, what can be done with a division does not
    // come up over the rows when the next one is.
    const height = () => page.locator(".roster-list").evaluate((l) => l.clientHeight);
    const tall = await height();
    await row(page, a).click();
    expect(await height()).toBe(tall);
  });

  await test.step("the list of other corps starts at its top", async () => {
    await card(page, first).click();
    await card(page, second).click({ modifiers: ["Control"] });
    await expect(page.locator(".roster-corps")).toHaveCount(2);
    // A heading is no division to find.
    await fitted(page);
    const at = await view();
    await page.locator(".roster-corps").first().dblclick();
    await ticks(page, 1);
    await fitted(page);
    expect(await view()).toEqual(at);
    await page.locator(".roster-list").hover();
    await page.mouse.wheel(0, 600);
    await expect.poll(() => scrolled(page)).toBe(600);
    await card(page, first).click(); // long enough to stay there
    await expect(page.locator(".roster-corps")).toHaveCount(0);
    expect(await scrolled(page)).toBe(0);
  });

  await test.step("a double click brings the map to the division", async () => {
    // The lowest row in sight at the end of the list, from the corps itself: the
    // first click folds its orders away, and the list grows and moves. Of a division
    // with no more than one other beside it: in a crowd it may be under the "+N".
    await card(page, first).click();
    await page.locator(".roster-list").hover();
    await page.mouse.wheel(0, 5000);
    await ticks(page, 3);
    const id = await page.locator(".roster-list").evaluate((l) => {
      const { bottom } = l.getBoundingClientRect();
      const { store } = window.sandtable;
      const rows = [...l.querySelectorAll("li")].filter((r) => r.getBoundingClientRect().bottom <= bottom).map((r) => Number(r.dataset.division));
      return rows.filter((id) => store.divisionsIn(store.division(id)!.province).length <= 2).at(-1)!;
    });
    const spot = await on(page, id);
    await page.mouse.move(spot.x, spot.y);
    for (const clickCount of [1, 2]) {
      await page.mouse.down({ clickCount });
      await page.mouse.up({ clickCount });
      await page.waitForTimeout(100); // the pace of a hand
      await fitted(page); // the map has its new size by the second
    }
    await redrawn(page);
    const box = (await page.locator("canvas.map").boundingBox())!;
    const at = await page.evaluate((id) => window.sandtable.screenOf(window.sandtable.store.division(id)!.province)!, id);
    expect(at.x).toBeCloseTo(box.x + box.width / 2, 0);
    expect(at.y).toBeCloseTo(box.y + box.height / 2, 0);
    // Its own counter is there to be clicked, not one of the next province lying over it.
    expect(await page.evaluate((id) => {
      const g = window.sandtable;
      const c = g.counterOf(id);
      return c && g.probe(c.x, c.y).hit;
    }, id)).toEqual({ division: id });
    expect(await selected(page)).toEqual([id]);
    await shot(page, "found");
  });

  await test.step("an order by right click goes to those picked from the list, and the list says so", async () => {
    const [id] = await selected(page);
    const to = await page.evaluate((id) => {
      const s = window.sandtable.store;
      const at = s.division(id)!.province;
      return s.static!.neighbours[at].find((p) => s.provinces[p].controller === s.factionId && s.static!.passable(p))!;
    }, id);
    await clickCell(page, to, "right");
    await expect(row(page, id).locator(".doing")).toHaveText("이동 중 · 직접 명령");
    await page.keyboard.press("x");
    await expect(row(page, id).locator(".doing")).not.toContainText("직접 명령");
  });

  await test.step("Ctrl on the map adds to the list's own, and shows any other with them instead of the list", async () => {
    const add = async (id: number) => {
      await redrawn(page);
      const c = await page.evaluate((id) => window.sandtable.counterOf(id)!, id);
      await page.keyboard.down("Control");
      await page.mouse.click(c.x, c.y);
      await page.keyboard.up("Control");
    };
    await card(page, first).click();
    const [ours] = await listed(page);
    await row(page, ours).dblclick();
    await add(ours); // takes it out again
    expect(await selected(page)).toEqual([]);
    await expect(page.locator(".roster")).toBeVisible();
    await card(page, third).click();
    const [other] = await listed(page);
    await row(page, other).dblclick();
    await card(page, first).click();
    await row(page, ours).click();
    await add(other);
    expect(await selected(page)).toEqual([ours, other]);
    await expect(page.locator(".roster")).toBeHidden();
    await expect(page.locator(".panel h2")).toHaveText("사단 2개 선택");
  });

  await test.step("divisions in no corps have a card of their own, as long as there are any", async () => {
    await expect(card(page, 0)).toBeHidden();
    await card(page, first).click();
    const ids = (await listed(page)).slice(0, 2);
    await row(page, ids[0]).click();
    await row(page, ids[1]).click({ modifiers: ["Shift"] });
    await page.getByLabel("군단 배치").selectOption("0");
    await expect(card(page, 0)).toHaveText("군단 없음사단 2");
    await card(page, 0).click();
    await expect(page.locator(".roster-head strong")).toHaveText("군단 없음");
    expect(await listed(page)).toEqual(ids);
    await ticks(page, 3);
    await shot(page, "loose");
    await page.locator(".roster-kinds button").click();
    await page.keyboard.press("Control+1");
    await expect(card(page, 0)).toBeHidden();
    await expect(page.locator(".panel")).toBeHidden();
  });

  await test.step("a field army lists its corps one after the other; a drawing tool puts the list away", async () => {
    const both = ["2 · 제2군단 · 사단 3", "3 · 제3군단 · 사단 3"];
    await card(page, second).click();
    await card(page, third).click({ modifiers: ["Control"] });
    await expect(page.locator(".roster-corps")).toHaveText(both); // the corps picked together
    await page.locator(".create-field").click();
    await expect(page.locator(".field-frame .army:not(.field-army)")).toHaveCount(2);
    await page.locator(".field-army").click();
    await expect(page.locator(".roster-head strong")).toHaveText("군단 2");
    await expect(page.locator(".roster-corps")).toHaveText(both);
    // Moved within the field army, it changes its place in the list.
    const [id] = await listed(page);
    await row(page, id).click();
    await page.keyboard.press("Control+3");
    await expect(page.locator(".roster-corps")).toHaveText(["2 · 제2군단 · 사단 2", "3 · 제3군단 · 사단 4"]);
    expect(await selected(page)).toEqual([]);
    await card(page, second).click();
    await page.keyboard.press("g");
    await expect(page.locator(".panel")).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(page.locator(".roster")).toBeVisible();
  });

  await test.step("after a move Shift starts a new range, even where what was moved is still listed", async () => {
    await card(page, first).click();
    await card(page, second).click({ modifiers: ["Control"] });
    const [a, moved, b, c, d] = await listed(page);
    await row(page, moved).click();
    await page.keyboard.press("Control+2");
    await expect.poll(() => armyOf(page, [moved])).toEqual([second]);
    expect(await listed(page)).toContain(moved);
    expect(await selected(page)).toEqual([]);
    await row(page, b).click({ modifiers: ["Shift"] });
    expect(await selected(page)).toEqual([b]);
    await row(page, d).click({ modifiers: ["Shift"] });
    expect(await selected(page)).toEqual([b, c, d]);
    await row(page, a).click({ modifiers: ["Shift"] });
    expect(await selected(page)).toEqual([a, b]);
  });

  await pause(page);
  await settled(page);

  await test.step("while paused a corps that leaves a field army leaves its list at once, with what was picked of it", async () => {
    // What the cards and the list show before the staff has answered: on a busy computer that takes a while.
    // All that the line tells the page is held back, to come in the order it came.
    const hold = () => page.evaluate(() => {
      const session = window.sandtable.session as unknown as { told(t: Told): void };
      const { told } = session;
      const late: Told[] = [];
      session.told = (t) => void late.push(t);
      Object.assign(window, { answers: (n: number) => late.filter((t) => t.kind === "ordered").length === n, letGo: () => {
        session.told = told;
        for (const t of late.splice(0)) session.told(t);
      } });
    });
    const letGo = async (n: number) => {
      await page.waitForFunction((n) => (window as unknown as { answers(n: number): boolean }).answers(n), n);
      await page.evaluate(() => (window as unknown as { letGo(): void }).letGo());
      await settled(page);
    };
    /** At one moment: the corps and divisions on the card of the field army, the rows of the list, and what is picked. */
    const shown = () => page.evaluate(async () => {
      await new Promise((done) => setTimeout(done, 50)); // the cards change just after the button is up
      return {
        card: document.querySelector(".field-army .army-strength")?.textContent,
        rows: [...document.querySelectorAll<HTMLElement>(".roster-list li[data-division]")].map((r) => Number(r.dataset.division)),
        picked: [...window.sandtable.selected],
      };
    });
    const drag = async (corps: number, to: { x: number; y: number }) => {
      const from = (await card(page, corps).boundingBox())!;
      await page.mouse.move(from.x + 20, from.y + 20);
      await page.mouse.down();
      await page.mouse.move(to.x, to.y, { steps: 5 });
      await page.mouse.up();
    };

    await page.locator(".field-army").click();
    const both = await listed(page);
    const armies = await armyOf(page, both);
    const [stays, goes] = [second, third].map((corps) => both.filter((_, i) => armies[i] === corps));
    const [kept, gone] = [stays[0], goes[0]];
    await row(page, kept).click();
    await row(page, gone).click({ modifiers: ["Control"] });
    expect(await shown()).toEqual({ card: `군단 2 · 사단 ${both.length}`, rows: both, picked: [kept, gone] });

    const out = async (corps: number) => {
      const bar = (await page.locator(".armybar").boundingBox())!;
      await drag(corps, { x: bar.x + bar.width - 12, y: bar.y + 12 });
    };
    const into = async (corps: number) => {
      const head = (await page.locator(".field-army").boundingBox())!;
      await drag(corps, { x: head.x + 20, y: head.y + 20 });
    };
    await hold();
    await out(third);
    expect(await shown()).toEqual({ card: `군단 1 · 사단 ${stays.length}`, rows: stays, picked: [kept] });
    await page.keyboard.press("Control+1");
    expect(await shown()).toMatchObject({ rows: stays.slice(1), picked: [] });
    await letGo(2);
    await resume(page);
    await expect.poll(() => armyOf(page, [kept])).toEqual([first]);
    await ticks(page, 3);
    expect(await armyOf(page, [kept, gone])).toEqual([first, third]);
    await pause(page);
    await settled(page);

    // The last corps takes the list with it, and what was picked there.
    await row(page, stays[1]).click();
    await hold();
    await out(second);
    expect(await shown()).toEqual({ card: "군단 0 · 사단 0", rows: [], picked: [] });
    await expect(page.locator(".panel")).toBeHidden();
    await into(second);
    await letGo(2);

    // Into it again: what is picked stays so.
    await row(page, stays[1]).click();
    await hold();
    await into(third);
    expect(await shown()).toEqual({ card: `군단 2 · 사단 ${both.length - 1}`, rows: both.filter((id) => id !== kept), picked: [stays[1]] });
    await letGo(1);

    await page.locator(".field-army").click();
    await expect(page.locator(".roster")).toBeVisible();
    await hold();
    await page.locator(".disband-field").click();
    expect(await page.evaluate(async () => {
      await new Promise((done) => setTimeout(done, 50));
      return [".field-frame", ".roster:not([hidden])"].map((s) => document.querySelectorAll(s).length);
    })).toEqual([0, 0]);
    await letGo(1);
    await expect(page.locator(".roster")).toBeHidden();
  });
});
