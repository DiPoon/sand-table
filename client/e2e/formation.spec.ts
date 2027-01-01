// Corps, queued moves and field armies, all through the player's controls:
// divisions picked with Ctrl go to a corps by the list or the number keys,
// right clicks with Shift queue up, and a field army is the frame around the
// cards of its corps. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { advance, clickCell, join, pause, settled } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8099), viewport: { width: 1280, height: 760 } });

const card = (page: Page, number: number) =>
  page.locator(".army:not(.field-army)", { has: page.locator(".army-number", { hasText: new RegExp(`^${number}$`) }) });
const provinceId = (page: Page, key: string) =>
  page.evaluate((key) => window.sandtable.store.static!.provinces.findIndex((p) => p.key === key), key);

async function clickDivision(page: Page, name: string, modifiers: ("Control" | "Shift")[] = []) {
  await page.waitForFunction(() => window.sandtable.drawn);
  const at = await page.evaluate((name) => {
    const g = window.sandtable;
    return g.counterOf(g.store.divisions.find((d) => d.own && d.name === name)!.id);
  }, name);
  for (const m of modifiers) await page.keyboard.down(m);
  await page.mouse.click(at!.x, at!.y);
  for (const m of modifiers) await page.keyboard.up(m);
}

const selected = (page: Page) =>
  page.evaluate(() => [...window.sandtable.selected].map((id) => window.sandtable.store.division(id)!.name).sort());

/** The number of the corps a division is in by the server's word, 0 for none. */
const corpsOf = (page: Page, name: string) =>
  page.evaluate((name) => {
    const s = window.sandtable.store;
    return s.corpsNumber(s.divisions.find((d) => d.name === name)!.army);
  }, name);

async function rightClick(page: Page, key: string, shift = false) {
  if (shift) await page.keyboard.down("Shift");
  await clickCell(page, await provinceId(page, key), "right");
  if (shift) await page.keyboard.up("Shift");
}

/** Every text the map draws in one frame. */
const drawnTexts = (page: Page) =>
  page.evaluate(() => {
    const g = window.sandtable as any;
    g.renderer.ordersOf = []; // what is kept is written again
    g.renderer.stamps.clear();
    const proto = CanvasRenderingContext2D.prototype;
    const { fillText } = proto;
    const texts: string[] = [];
    proto.fillText = function (this: CanvasRenderingContext2D, text: string, x: number, y: number) {
      texts.push(text);
      fillText.call(this, text, x, y);
    };
    try {
      g.renderer.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      proto.fillText = fillText;
    }
    return texts;
  });

async function shot(page: Page, name: string) {
  await page.mouse.move(5, 5);
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/formation-${name}.png` });
}

async function drag(page: Page, from: { x: number; y: number }, to: { x: number; y: number }, name?: string) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 4 });
  await page.mouse.move(to.x, to.y, { steps: 4 });
  if (name) await page.screenshot({ path: `test-results/screens/formation-${name}.png` });
  await page.mouse.up();
}

async function middle(locator: ReturnType<Page["locator"]>) {
  const b = (await locator.boundingBox())!;
  return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
}

/** The spot between the right edge of the last card and the edge of the window, outside every frame. */
async function beside(page: Page) {
  const b = (await page.locator(".armybar").boundingBox())!;
  return { x: b.x + b.width - 12, y: b.y + 12 };
}

test("corps by list and by key, queued moves, and field armies as frames", async ({ context }) => {
  const a = await context.newPage();
  const b = await context.newPage();
  await join(a, "alice", "azure");
  await join(b, "bob", "crimson");
  await a.locator(".lobby button.primary").click();
  await expect(a.locator(".lobby")).toBeHidden();
  if (await a.locator(".pause").getAttribute("data-paused") === "false") await pause(a);
  await settled(b);

  await test.step("plus and minus change the speed, for the host only", async () => {
    await a.keyboard.press("+");
    await expect(a.locator(".speed.active")).toHaveText("2");
    for (let k = 0; k < 4; k++) await a.keyboard.press("=");
    await expect(a.locator(".speed.active")).toHaveText("5");
    await a.keyboard.press("-");
    await expect(a.locator(".speed.active")).toHaveText("4");
    await a.keyboard.press("+");
    await expect(b.locator(".speed.active")).toHaveText("5");
    await b.keyboard.press("-");
    await expect(b.locator(".toast", { hasText: "호스트만" })).toBeVisible();
    await expect(b.locator(".speed.active")).toHaveText("5");
  });

  await test.step("Ctrl and Shift clicks pick divisions together, and take them out again", async () => {
    await clickDivision(a, "2nd Infantry");
    await clickDivision(a, "3rd Infantry", ["Control"]);
    await clickDivision(a, "2nd Armored", ["Shift"]);
    expect(await selected(a)).toEqual(["2nd Armored", "2nd Infantry", "3rd Infantry"]);
    await clickDivision(a, "2nd Armored", ["Control"]);
    expect(await selected(a)).toEqual(["2nd Infantry", "3rd Infantry"]);
    await expect(a.locator(".panel h2")).toHaveText("사단 2개 선택");
  });

  await test.step("the panel puts them in a new corps; the cards count them at once", async () => {
    await expect(card(a, 1)).toContainText("사단 9");
    await a.getByLabel("군단 배치").selectOption("new");
    await expect(card(a, 1)).toContainText("사단 7");
    await expect(a.locator(".army.founding")).toContainText("사단 2");
    await shot(a, "1-new-corps-ordered");
    await advance(a);
    await expect(card(a, 2)).toContainText("제2군단");
    await expect(card(a, 2)).toContainText("사단 2");
    await expect(card(a, 2)).toContainText("군단장 없음");
    await expect(a.locator(".army.founding")).toHaveCount(0);
    expect(await corpsOf(a, "3rd Infantry")).toBe(2);
    await shot(a, "1-new-corps");
  });

  await test.step("Ctrl and a digit fill a corps, or found the next one; the digit alone selects it", async () => {
    await clickDivision(a, "2nd Armored");
    await a.keyboard.press("Control+2");
    await expect(card(a, 2)).toContainText("사단 3");
    await clickDivision(a, "4th Infantry");
    await clickDivision(a, "2nd Breakthrough", ["Control"]);
    await a.keyboard.press("Control+7"); // there is no 7th yet: the next one is the 3rd
    await expect(a.locator(".army.founding")).toContainText("3");
    await expect(a.locator(".toast").last()).toHaveText("새 군단은 3번입니다");
    await clickDivision(a, "3rd Armored");
    await a.keyboard.press("Control+3"); // joins the corps that is being founded
    await expect(a.locator(".army.founding")).toContainText("사단 3");
    await advance(a, 4);
    await expect(card(a, 3)).toContainText("사단 3");
    await expect(card(a, 1)).toContainText("사단 3");
    expect(await corpsOf(a, "3rd Armored")).toBe(3);
    await a.keyboard.press("3");
    await expect(card(a, 3)).toHaveAttribute("aria-pressed", "true");
    await shot(a, "1-by-number");
    await a.keyboard.press("9");
    await expect(a.locator(".toast").last()).toContainText("9번 군단이 없습니다. 사단을 고르고 Ctrl+9을 누르면 새 군단이 생깁니다(가장 앞의 빈 번호)");
  });

  await test.step("a division can leave its corps, and nobody else learns of any of it", async () => {
    await clickDivision(a, "3rd Armored");
    await a.getByLabel("군단 배치").selectOption("0");
    await advance(a);
    expect(await corpsOf(a, "3rd Armored")).toBe(0);
    await expect(a.locator(".panel dd", { hasText: "군단 없음" })).toBeVisible();
    await expect(card(a, 3)).toContainText("사단 2");
    await settled(b);
    const seen = await b.evaluate(() => {
      const s = window.sandtable.store;
      return { corps: s.corps().length, armies: s.divisions.filter((d) => !d.own).map((d) => d.army) };
    });
    expect(seen.corps).toBe(1);
    expect(new Set(seen.armies)).toEqual(new Set([0]));
    await clickDivision(a, "3rd Armored");
    await a.keyboard.press("Control+3");
    await advance(a);
  });

  await test.step("right clicks with Shift queue up and show their numbers; the division goes round by itself", async () => {
    await clickDivision(a, "1st Armored");
    await rightClick(a, "a05");
    await rightClick(a, "b05", true);
    await rightClick(a, "b06", true);
    for (const n of ["1", "2", "3"]) expect(await drawnTexts(a)).toContain(n);
    await shot(a, "2-queued-while-paused");
    await advance(a);
    const stops = await Promise.all(["b05", "b06"].map((key) => provinceId(a, key)));
    const division = () => a.evaluate(() => window.sandtable.store.divisions.find((d) => d.name === "1st Armored")!);
    expect(await division()).toMatchObject({ waypoints: stops, path: [await provinceId(a, "a05")] });
    await expect(a.locator(".panel dt", { hasText: "목적지" }).locator("+ dd")).toContainText(" → ");
    await shot(a, "2-queued");
    await a.locator(".pause", { hasText: "재개" }).click();
    await a.waitForFunction((p) => window.sandtable.store.divisions.find((d) => d.name === "1st Armored")!.province === p, stops[0]);
    await a.waitForFunction((p) => window.sandtable.store.divisions.find((d) => d.name === "1st Armored")!.province === p, stops[1]);
    await pause(a);
    // A plain right click replaces the queue, and X drops all of it.
    await rightClick(a, "a05");
    await rightClick(a, "a04", true);
    await rightClick(a, "c05");
    await advance(a);
    expect(await division()).toMatchObject({ waypoints: [] });
    expect((await division()).path.at(-1)).toBe(await provinceId(a, "c05"));
    await rightClick(a, "a05", true);
    await a.keyboard.press("x");
    await advance(a);
    expect(await division()).toMatchObject({ waypoints: [], path: [] });
  });

  await test.step("an army queues its goals in the same way", async () => {
    await a.keyboard.press("2");
    await rightClick(a, "b05");
    await rightClick(a, "b04", true);
    expect(await drawnTexts(a)).toContain("2");
    await expect(a.locator(".order-summary")).toContainText(" → ");
    await advance(a);
    await shot(a, "2-army-queue");
    const army = () => a.evaluate(() => window.sandtable.store.corps()[1]);
    expect(await army()).toMatchObject({ destination: await provinceId(a, "b05"), waypoints: [await provinceId(a, "b04")] });
    await a.locator(".pause", { hasText: "재개" }).click();
    await a.waitForFunction((p) => window.sandtable.store.corps()[1].destination === p, await provinceId(a, "b04"));
    await a.waitForFunction(() => window.sandtable.store.corps()[1].destination === undefined);
    await pause(a);
  });

  await test.step("X takes back the orders of the selected army, and says so when there are none", async () => {
    await a.keyboard.press("2");
    await rightClick(a, "b05");
    await rightClick(a, "b03", true);
    await advance(a);
    const army = () => a.evaluate(() => window.sandtable.store.corps()[1]);
    expect((await army()).waypoints).toHaveLength(1);
    await expect(a.locator(".order-summary")).toContainText("이어 갈 곳 1 / 8");
    await a.keyboard.press("x");
    await advance(a);
    expect(await army()).toMatchObject({ destination: undefined, waypoints: [] });
    await a.keyboard.press("x");
    await expect(a.locator(".toast").last()).toHaveText("제2군단에 거둘 명령이 없습니다");
  });

  await test.step("several picked corps start and stop their operations together", async () => {
    for (const n of ["2", "3"]) {
      await a.keyboard.press(n);
      await a.keyboard.press("f");
      await clickCell(a, await provinceId(a, "c07"));
    }
    await card(a, 2).click({ modifiers: ["Control"] });
    const running = () => a.evaluate(() => window.sandtable.store.corps().map((c) => c.running));
    await a.locator(".attack").click();
    await advance(a);
    expect(await running()).toEqual([false, true, true]);
    await a.locator(".stop").click();
    await advance(a);
    expect(await running()).toEqual([false, false, false]);
    await a.keyboard.press("x");
    await advance(a);
  });

  await test.step("several picked corps move, queue and stop together", async () => {
    await a.keyboard.press("Escape");
    await card(a, 2).click();
    await card(a, 3).click({ modifiers: ["Control"] });
    await rightClick(a, "b05");
    await rightClick(a, "b04", true);
    await advance(a);
    const goals = () => a.evaluate(() => window.sandtable.store.corps().map((c) => [c.destination, ...c.waypoints]));
    const [b05, b04] = [await provinceId(a, "b05"), await provinceId(a, "b04")];
    expect(await goals()).toEqual([[undefined], [b05, b04], [b05, b04]]);
    await shot(a, "2-two-corps");
    await a.keyboard.press("x");
    await advance(a);
    expect(await goals()).toEqual([[undefined], [undefined], [undefined]]);
  });

  await test.step("Ctrl on a folded +N, and on the lists of the panel, adds and takes out own divisions", async () => {
    await a.keyboard.press("Escape");
    await clickDivision(a, "1st Infantry");
    const fold = await a.evaluate(() => {
      const g = window.sandtable as any;
      const box = g.renderer.boxes.find((b: { hit: object }) => "overflow" in b.hit);
      const r = document.querySelector("canvas.map")!.getBoundingClientRect();
      return { x: box.x + box.w / 2 + r.left, y: box.y + box.h / 2 + r.top, province: box.hit.overflow as number };
    });
    const there = await a.evaluate((p) => window.sandtable.store.divisionsIn(p).filter((d) => d.own).map((d) => d.name), fold.province);
    expect(there.length).toBeGreaterThan(2);
    const onFold = async (modifier: "Control" | "Shift") => {
      await a.keyboard.down(modifier);
      await a.mouse.click(fold.x, fold.y);
      await a.keyboard.up(modifier);
    };
    await onFold("Control");
    expect(await selected(a)).toEqual(["1st Infantry", ...there].sort());
    await a.locator(".divlist li", { hasText: there[0] }).click({ modifiers: ["Control"] });
    expect(await selected(a)).toEqual(["1st Infantry", ...there.slice(1)].sort());
    await onFold("Shift"); // one is missing: it comes back
    expect(await selected(a)).toEqual(["1st Infantry", ...there].sort());
    await onFold("Control");
    expect(await selected(a)).toEqual(["1st Infantry"]);
    // The list of a province stays open, to pick one after the other from it.
    await a.keyboard.press("Escape");
    await a.mouse.click(fold.x, fold.y);
    const rows = a.locator(".divlist li");
    await expect(rows).toHaveCount(there.length);
    for (const k of [0, 1]) await rows.nth(k).click({ modifiers: ["Control"] });
    await expect(rows).toHaveCount(there.length);
    await expect(a.locator(".divlist li.selected")).toHaveCount(2);
    expect(await selected(a)).toHaveLength(2);
    await expect(a.getByLabel("군단 배치")).toBeVisible();
  });

  await test.step("an order refused for several divisions is told once, and X takes back all of it while paused", async () => {
    await clickDivision(a, "1st Infantry");
    await clickDivision(a, "1st Breakthrough", ["Control"]);
    await rightClick(a, "a05");
    for (let k = 0; k < 8; k++) await rightClick(a, k % 2 ? "a05" : "a04", true);
    await rightClick(a, "a04", true);
    await expect(a.locator(".toast").last()).toHaveText("명령 거부: 사단 2개 — 이어 갈 곳은 8개까지 쌓을 수 있습니다");
    const queued = () => a.evaluate(() =>
      ["1st Infantry", "1st Breakthrough"].map((name) => window.sandtable.store.divisions.find((d) => d.name === name)!.waypoints.length));
    expect(await queued()).toEqual([8, 8]);
    await a.keyboard.press("x");
    await expect.poll(queued).toEqual([0, 0]);
    expect(await a.evaluate(() => (window.sandtable as any).hl.rings.size)).toBe(0);
    await advance(a);
    expect(await a.evaluate(() => window.sandtable.store.divisions.find((d) => d.name === "1st Infantry")!.path)).toEqual([]);
  });

  const frame = a.locator(".field-frame");
  await test.step("several corps picked with Ctrl become one field army: a frame around their cards", async () => {
    await a.keyboard.press("Escape");
    await card(a, 1).click();
    await card(a, 2).click({ modifiers: ["Control"] });
    await expect(a.locator(".create-field")).toHaveText("군단 2개로 야전군 생성");
    // Apart, each of them would line up along the whole of the same front.
    await a.keyboard.press("f");
    await expect(a.locator(".toast").last()).toContainText("함께 맡기려면 야전군으로 묶으세요");
    await expect(a.locator('.tool[data-tool="front"]')).toHaveAttribute("aria-pressed", "false");
    await a.locator(".create-field").click();
    await advance(a, 4);
    await expect(frame).toHaveCount(1);
    // The head is no corps to pick, and leaves the picked ones alone.
    await frame.locator(".field-army").click({ modifiers: ["Control"] });
    await expect(a.locator(".army.picked")).toHaveCount(2);
    await expect(card(a, 2)).toContainText("정지"); // the field army has no operation to follow
    await expect(frame.locator(".army-name").first()).toHaveText("제1야전군");
    await expect(frame.locator(".army-strength")).toHaveText("군단 2 · 사단 6");
    await expect(frame.locator(".army:not(.field-army)")).toHaveCount(2);
    await shot(a, "3-field-army");
  });

  await test.step("its head selects it with everything in it; a card inside selects that corps alone", async () => {
    await frame.locator(".field-army").click();
    await expect(frame).toHaveClass(/(^| )selected/);
    await expect(frame.locator(".under-selected")).toHaveCount(2);
    await shot(a, "3-field-army-selected");
    await card(a, 2).click();
    await expect(frame).not.toHaveClass(/(^| )selected/);
    await expect(card(a, 2)).toHaveClass(/(^| )selected/);
    await expect(card(a, 1)).not.toHaveClass(/selected/);
  });

  await test.step("cards are dragged into the frame and out of it, and keep their numbers", async () => {
    await drag(a, await middle(card(a, 3)), await middle(frame.locator(".field-army")), "3-dragging");
    await advance(a);
    await expect(frame.locator(".army:not(.field-army)")).toHaveCount(3);
    await drag(a, await middle(card(a, 1)), await beside(a));
    await advance(a);
    await expect(frame.locator(".army:not(.field-army)")).toHaveCount(2);
    await expect(frame.locator(".army-number")).toHaveText(["2", "3"]);
    const parents = () => a.evaluate(() => window.sandtable.store.corps().map((c) => c.parent > 0));
    expect(await parents()).toEqual([false, true, true]);
    // A flick leaves the card in a single move. Nothing hangs on afterwards.
    const [from, to, over] = [await middle(card(a, 3)), await beside(a), await middle(card(a, 2))];
    await a.mouse.move(from.x, from.y);
    await a.mouse.down();
    await a.mouse.move(to.x, to.y);
    await a.mouse.up();
    await a.mouse.move(over.x, over.y, { steps: 3 });
    await a.mouse.click(over.x, over.y, { button: "right" });
    await expect(a.locator(".dragging")).toHaveCount(0);
    await advance(a);
    expect(await parents()).toEqual([false, true, false]);
    await drag(a, await middle(card(a, 3)), await middle(frame.locator(".field-army")));
    await advance(a);
    expect(await parents()).toEqual([false, true, true]);
  });

  await test.step("a digit brings the card of its corps into view, and the wheel moves the cards sideways", async () => {
    const offset = () => a.evaluate(() => document.querySelector(".army-cards")!.scrollLeft);
    await a.setViewportSize({ width: 360, height: 760 });
    await a.keyboard.press("1");
    await expect(card(a, 3)).not.toBeInViewport({ ratio: 0.9 });
    await a.keyboard.press("3");
    await expect(card(a, 3)).toBeInViewport({ ratio: 0.9 });
    const at = await offset();
    expect(at).toBeGreaterThan(0);
    await card(a, 3).hover();
    await a.mouse.wheel(0, -2000);
    await expect.poll(offset).toBe(0);
    await a.setViewportSize({ width: 1280, height: 760 });
    await a.waitForFunction(() => window.sandtable.drawn);
  });

  await test.step("a corps with orders of its own stands out from those that follow the field army", async () => {
    await frame.locator(".field-army").click();
    await a.keyboard.press("f");
    await clickCell(a, await provinceId(a, "c07"));
    await a.locator(".attack").click();
    await a.keyboard.press("3");
    await rightClick(a, "c05");
    await advance(a, 6);
    await expect(card(a, 3)).toHaveClass(/own-orders/);
    await expect(card(a, 3)).toContainText("독자 명령");
    await expect(card(a, 2)).not.toHaveClass(/own-orders/);
    await expect(card(a, 2)).toContainText("야전군 작전");
    await shot(a, "3-own-orders");
  });

  await test.step("an empty field army stays as a frame until it is disbanded", async () => {
    for (const n of [2, 3]) {
      await a.keyboard.press(String(n));
      await a.getByLabel("소속 야전군").selectOption("0");
    }
    await advance(a);
    await expect(frame).toHaveClass(/empty/);
    await expect(frame).toContainText("군단을 끌어다 놓으면 편입됩니다");
    await shot(a, "3-empty-field-army");
    await frame.locator(".field-army").click();
    await a.locator(".disband-field").click();
    await advance(a);
    await expect(frame).toHaveCount(0);
    await expect(a.locator(".army-number")).toHaveText(["1", "2", "3"]);
  });

  await test.step("two field armies are made of two corps each before the game goes on", async () => {
    await a.keyboard.press("Escape");
    await a.evaluate(() => {
      const g = window.sandtable;
      g.selectOnly(g.store.divisions.find((d) => d.own)!.id);
    });
    await a.keyboard.press("Control+4");
    await advance(a);
    for (const [first, second] of [[1, 2], [3, 4]]) {
      await card(a, first).click();
      await card(a, second).click({ modifiers: ["Control"] });
      await a.locator(".create-field").click();
      await expect(a.locator(".create-field")).toBeDisabled(); // once is enough
    }
    await expect(frame).toHaveCount(2);
    const parents = await a.evaluate(() => window.sandtable.store.corps().map((c) => c.parent));
    expect(parents[0]).toBeGreaterThan(0);
    expect(parents[2]).toBeGreaterThan(0);
    expect(parents).toEqual([parents[0], parents[0], parents[2], parents[2]]);
    expect(parents[0]).not.toBe(parents[2]);
  });
});
