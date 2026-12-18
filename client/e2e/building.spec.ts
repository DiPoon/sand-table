// Building, new divisions and the order of supply in the browser, the scenes
// of stage C of issue #37 on the lifeline map: facilities grow with what they
// receive, a wider railway fills the front faster, a new division joins the
// chosen corps, the player changes who is supplied first and takes it back,
// and a captured site goes on under its new owner. Screenshots go to
// test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { ClaimantKind, WorkKind } from "../src/gen/sandtable/v1/sandtable_pb";
import { advance, clickCell, join, pause, resume, settled } from "./army-match";

test.use({ baseURL: "http://127.0.0.1:8100", viewport: { width: 1280, height: 760 } });

const id = (page: Page, key: string) =>
  page.evaluate((key) => window.sandtable.store.static!.provinces.findIndex((p) => p.key === key), key);
const province = (page: Page, key: string) =>
  page.evaluate((key) => {
    const s = window.sandtable.store;
    return s.provinces[s.static!.provinces.findIndex((p) => p.key === key)];
  }, key);
const works = (page: Page) => page.evaluate(() => window.sandtable.store.works);
const flow = async (page: Page, a: string, b: string) => {
  const ends = await Promise.all([id(page, a), id(page, b)]);
  return page.evaluate(([a, b]) => Math.abs(window.sandtable.store.rail(a, b)?.flow ?? 0), ends);
};

const tool = (page: Page, name: string) => page.locator(".build-tool", { hasText: name });
const claim = (page: Page, name: string) => page.locator(".claim", { has: page.locator(".claim-name", { hasText: name }) });
const job = (page: Page, name: string) => page.locator(".job", { hasText: name });

async function click(page: Page, key: string, button: "left" | "right" = "left", shift = false) {
  if (shift) await page.keyboard.down("Shift");
  await clickCell(page, await id(page, key), button);
  if (shift) await page.keyboard.up("Shift");
}

/** Opens the panel of a province by a click below its counters. */
async function open(page: Page, key: string) {
  await page.keyboard.press("Escape");
  const spot = await page.evaluate((id) => {
    const g = window.sandtable;
    const s = g.screenOf(id)!;
    const cell = g.geometry!.spacing[id] * g.cam.scale;
    return { x: s.x - cell * 0.3, y: s.y + cell * 0.42 };
  }, await id(page, key));
  await page.mouse.click(spot.x, spot.y);
}

/** Runs the match until the condition holds in the page, then pauses it. */
async function until(page: Page, what: string, condition: string, ticks = 600) {
  const limit = (await page.evaluate(() => window.sandtable.store.tick)) + ticks;
  const done = `(() => { const s = window.sandtable.store; const at = (k) => s.provinces[s.static.provinces.findIndex((p) => p.key === k)]; return (${condition}); })()`;
  await resume(page);
  await page.waitForFunction(`${done} || window.sandtable.store.tick > ${limit}`, undefined, { timeout: 90_000 });
  await pause(page);
  expect(await page.evaluate(() => window.sandtable.store.tick), what).toBeLessThanOrEqual(limit);
}

async function shot(page: Page, name: string) {
  await page.mouse.move(640, 8);
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/building-${name}.png` });
}

test.setTimeout(120_000);

test("build, widen, raise, order and capture", async ({ context }) => {
  const a = await context.newPage();
  const b = await context.newPage();
  await join(a, "alice", "azure");
  await join(b, "bob", "crimson");
  await a.locator(".lobby button.primary").click();
  await expect(a.locator(".lobby")).toBeHidden();
  if (await a.locator(".pause").getAttribute("data-paused") === "false") await pause(a);
  await settled(b);
  await a.locator(".speed", { hasText: "5" }).click();
  const hint = a.locator(".hint");

  await test.step("the tools are on the economy map; each click asks for one level more", async () => {
    await expect(a.locator(".works")).toBeHidden();
    await a.locator('.mapmodes button[data-mode="economy"]').click();
    await expect(a.locator(".works")).toBeVisible();
    await expect(a.locator(".claim-name")).toHaveText([
      "싸우는 사단의 회복", "나머지 사단의 회복", "직접 시킨 일", "전선 채우기", "허브 잇기", "막힌 철도 넓히기", "재고 채우기", "생산 시설 짓기", "사단 창설",
    ]);
    // The rear is under the list. The player moves the map out from under it.
    await a.mouse.move(700, 560);
    await a.mouse.down({ button: "middle" });
    await a.mouse.move(700, 690, { steps: 4 });
    await a.mouse.up({ button: "middle" });
    await a.waitForFunction(() => window.sandtable.drawn);
    await tool(a, "생산 시설").click();
    await a.mouse.move(0, 0);
    await click(a, "c02");
    await expect(job(a, "Emberly")).toContainText("적용 대기");
    await click(a, "c02");
    await expect(job(a, "Emberly")).toContainText("Emberly 생산 시설 0 → 2");
    await expect(hint).toContainText("Emberly에 생산 시설 레벨 3 · 4,200 · 다 지으면 집결 +2");
    await click(a, "c08"); // the enemy's
    await expect(a.locator(".toast.error")).toContainText("아군이 통제하는 칸에만");
    await advance(a, 10);
    const { own } = await province(a, "c02");
    expect(own!.factoryWork).toBeGreaterThanOrEqual(80 * 9);
    await expect(job(a, "Emberly")).toContainText("+80/시간");
    await expect(a.locator(".topbar .spent")).toContainText("−80/시간");
    await shot(a, "1-factory");
  });

  await test.step("the other side learns of it when it is built, not before", async () => {
    await settled(b);
    expect(await works(b)).toEqual([]);
    expect((await province(b, "c02")).factory).toBe(0);
    await until(a, "the first level is built", `at("c02").factory === 1`, 80);
    await settled(b);
    expect((await province(b, "c02")).factory).toBe(1);
    expect(await works(a)).toHaveLength(1); // on to the second level
  });

  await test.step("pausing and cancelling keep what was built; ordering again goes on from there", async () => {
    await advance(a, 5);
    await job(a, "Emberly").getByRole("button", { name: "생산품을 받지 않게" }).click();
    await advance(a, 4);
    const before = (await province(a, "c02")).own!.factoryWork;
    expect(before).toBeGreaterThan(0);
    await expect(job(a, "Emberly")).toContainText("멈춤");
    await job(a, "Emberly").getByRole("button", { name: "그만 짓습니다" }).click();
    await advance(a, 4);
    expect(await works(a)).toEqual([]);
    expect((await province(a, "c02")).own!.factoryWork).toBe(before);
    // What is left is shown, and the next order costs so much less.
    await a.keyboard.press("Escape");
    await open(a, "c02");
    await expect(a.locator(".panel .joblist")).toContainText("짓다 만 것");
    await expect(a.locator(".panel .build-factory")).toHaveText(`생산 시설 2까지 (${(3500 - Math.floor(before)).toLocaleString("ko-KR")})`);
    await tool(a, "생산 시설").click();
    await click(a, "c02");
    await advance(a, 4);
    expect((await province(a, "c02")).own!.factoryWork).toBeGreaterThan(before);
  });

  await test.step("a railway is laid between two clicks, wider along its whole length", async () => {
    await a.keyboard.press("Escape");
    expect(await flow(a, "c05", "c06")).toBeLessThanOrEqual(30);
    await tool(a, "철도").click();
    // A hand that slips a little over a border is still clicking, the start once
    // more changes nothing, and Escape gives up the stroke alone.
    const [p, q] = [await id(a, "c01"), await id(a, "c02")];
    const between = await a.evaluate(([p, q]) => {
      const [s, t] = [window.sandtable.screenOf(p)!, window.sandtable.screenOf(q)!];
      return { x: (s.x + t.x) / 2 - 1, y: s.y };
    }, [p, q]);
    await a.mouse.move(between.x, between.y);
    await a.mouse.down();
    await a.mouse.move(between.x + 3, between.y);
    await a.mouse.up();
    await expect(hint).toContainText("Dorrance에서 시작");
    await click(a, "c01");
    await expect(hint).toContainText("Dorrance에서 시작");
    const far = await a.evaluate((p) => window.sandtable.screenOf(p)!, await id(a, "c05"));
    await a.mouse.move(between.x - 20, between.y);
    await a.mouse.down();
    await a.mouse.move(far.x, far.y, { steps: 5 });
    await a.keyboard.press("Escape");
    await a.mouse.up();
    await advance(a, 2);
    expect((await works(a)).filter((w) => w.kind === WorkKind.RAIL)).toEqual([]);
    await expect(tool(a, "철도")).toHaveAttribute("aria-pressed", "true");
    await click(a, "c01");
    await click(a, "c01");
    await expect(hint).toContainText("Dorrance에서 시작");
    const end = await a.evaluate((p) => window.sandtable.screenOf(p)!, await id(a, "c07"));
    await a.mouse.move(end.x, end.y);
    await expect(hint).toContainText("철도 6구간을 레벨 2로 · 1,800");
    await a.waitForFunction(() => window.sandtable.drawn);
    await a.screenshot({ path: "test-results/screens/building-2-railway-route.png" });
    await click(a, "c07", "left", true); // Shift: go on from here
    await click(a, "b07");
    await expect(job(a, "철도 7구간")).toContainText("레벨 2");
    await advance(a, 10);
    await shot(a, "2-railway-works");
    await until(a, "the railway is wider", `s.works.every((w) => w.kind !== ${WorkKind.RAIL})`);
    expect(await a.evaluate(() => window.sandtable.store.rails.filter((r) => r.level === 2).length)).toBe(7);
  });

  await test.step("the hub on the front fills faster over the wider railway", async () => {
    await a.keyboard.press("Escape");
    // Cancel the factory, let the rear fill up, and empty the front by a fight.
    await job(a, "Emberly").getByRole("button", { name: "그만 짓습니다" }).click();
    await a.evaluate(() => window.sandtable.clearSelection());
    const troops = ["2nd Infantry", "3rd Infantry", "2nd Armored", "1st Infantry", "1st Breakthrough"];
    for (const name of troops) {
      await a.evaluate((name) => {
        const g = window.sandtable;
        g.selectOnly(g.store.divisions.find((d) => d.own && d.name === name)!.id);
      }, name);
      await click(a, "b08", "right");
    }
    await a.keyboard.press("Escape");
    await until(a, "more than the old railway could carry", `Math.abs(s.rails.find((r) => r.level === 2 && Math.abs(r.flow ?? 0) > 31)?.flow ?? 0) > 31`);
    expect(await flow(a, "c05", "c06")).toBeGreaterThan(30);
    await shot(a, "2-wider-railway");
  });

  await test.step("the player moves what is supplied first, and takes it back", async () => {
    await tool(a, "허브").click();
    await click(a, "c04");
    await a.keyboard.press("Escape");
    await advance(a);
    const names = () => a.locator(".claim-name").allTextContents();
    await job(a, "Gallowmere").getByRole("button", { name: "맨 앞에서" }).click();
    expect((await names())[0]).toBe("따로 앞세운 일");
    await claim(a, "직접 시킨 일").getByRole("button", { name: "차례를 하나 위로" }).click();
    await advance(a);
    expect(await names()).toEqual([
      "따로 앞세운 일", "싸우는 사단의 회복", "직접 시킨 일", "나머지 사단의 회복", "전선 채우기", "허브 잇기", "막힌 철도 넓히기", "재고 채우기", "생산 시설 짓기",
      "사단 창설",
    ]);
    // The server supplies in that order: what is ordered by hand before the divisions at rest.
    expect((await a.evaluate(() => window.sandtable.store.order.map((c) => c.kind))).slice(1, 3)).toEqual([ClaimantKind.FIGHTING, ClaimantKind.RAISING]);
    expect((await works(a)).find((w) => w.kind === WorkKind.HUB)!.received).toBe(25);
    await a.evaluate(() => {
      const g = window.sandtable;
      g.selectOnly(g.store.divisions.find((d) => d.own && d.name === "4th Infantry")!.id);
    });
    await a.locator(".panel .recover-first").click();
    await advance(a);
    await expect(a.locator(".panel .recover-first")).toHaveAttribute("aria-pressed", "true");
    expect((await names())[0]).toBe("4th Infantry의 회복");
    await shot(a, "4-order");
    await a.locator(".works .automatic").click();
    await advance(a);
    expect((await names()).slice(0, 3)).toEqual(["싸우는 사단의 회복", "나머지 사단의 회복", "직접 시킨 일"]);
    await expect(claim(a, "직접 시킨 일").locator(".job")).toHaveCount(1);
    await expect(a.locator(".works .automatic")).toBeHidden();

    // Several changes while the game stands still, each on top of the last.
    const recover = async (name: string) => {
      await a.evaluate((name) => {
        const g = window.sandtable;
        g.selectOnly(g.store.divisions.find((d) => d.own && d.name === name)!.id);
      }, name);
      await a.locator(".panel .recover-first").click();
    };
    await recover("4th Infantry");
    await recover("1st Armored");
    await recover("4th Infantry"); // and back
    await recover("2nd Breakthrough");
    await job(a, "Gallowmere").getByRole("button", { name: "맨 앞에서" }).click();
    expect((await names()).slice(0, 4)).toEqual(["따로 앞세운 일", "2nd Breakthrough의 회복", "1st Armored의 회복", "싸우는 사단의 회복"]);
    await advance(a);
    expect((await names()).slice(0, 4)).toEqual(["따로 앞세운 일", "2nd Breakthrough의 회복", "1st Armored의 회복", "싸우는 사단의 회복"]);
    await expect(a.locator(".toast", { hasText: "명령 거부" })).toHaveCount(0);
    await a.locator(".works .automatic").click();
    await advance(a);
  });

  await test.step("a division is raised at a hub and joins the chosen corps at full strength and no organization", async () => {
    await job(a, "Gallowmere").getByRole("button", { name: "그만 짓습니다" }).click();
    await open(a, "c01");
    await a.getByLabel("유형", { exact: true }).selectOption({ label: "Armored · 11,500" });
    await a.getByLabel("들어갈 군단").selectOption({ label: "1 · 1st Corps" });
    await a.getByLabel("수", { exact: true }).selectOption("2");
    await a.getByRole("button", { name: "창설", exact: true }).click();
    await expect(a.locator(".panel .joblist li")).toHaveCount(2);
    await expect(claim(a, "직접 시킨 일").locator(".job")).toHaveCount(2);
    await advance(a, 20);
    await shot(a, "3-raising");
    await job(a, "Armored").last().getByRole("button", { name: "그만 만듭니다" }).click();
    const before = await a.evaluate(() => window.sandtable.store.divisions.map((d) => d.id));
    await until(a, "the division is ready", `s.divisions.some((d) => d.own && d.name === "4th Armored")`, 900);
    const recruit = await a.evaluate(() => window.sandtable.store.divisions.find((d) => d.name === "4th Armored")!);
    expect(before).not.toContain(recruit.id);
    expect(recruit).toMatchObject({ strength: 6000, province: await id(a, "c01") });
    expect(recruit.org).toBeLessThanOrEqual(8 * 4); // it recovers from zero while the pause takes hold
    expect(await a.evaluate((d) => window.sandtable.store.corpsNumber(d), recruit.army)).toBe(1);
    await a.evaluate((d) => window.sandtable.selectOnly(d), recruit.id);
    await shot(a, "3-raised");
  });

  await test.step("a captured site goes on under its new owner; a division being raised there is lost", async () => {
    await a.keyboard.press("Escape");
    await open(a, "c07");
    await a.locator(".build-factory").click();
    await advance(a, 12);
    await open(a, "b07");
    await a.getByRole("button", { name: "창설", exact: true }).click();
    await advance(a, 4);
    const begun = (await province(a, "c07")).own!.factoryWork;
    expect(begun).toBeGreaterThan(0);
    expect((await works(a)).map((w) => w.kind).sort()).toEqual([WorkKind.FACTORY, WorkKind.RAISE]);
    // Everybody leaves the front, and crimson walks in.
    await a.evaluate(() => {
      const g = window.sandtable;
      for (const d of g.store.divisions) if (d.own) g.selected.add(d.id);
    });
    await click(a, "b05", "right");
    await settled(b);
    for (const [name, to] of [["11th Infantry", "c07"], ["11th Breakthrough", "b07"]]) {
      await b.evaluate((name) => {
        const g = window.sandtable;
        g.selectOnly(g.store.divisions.find((d) => d.own && d.name === name)!.id);
      }, name);
      await click(b, to, "right");
    }
    await until(a, "crimson takes both", `at("c07").controller === 2 && at("b07").controller === 2`, 400);
    expect(await works(a)).toEqual([]);
    await settled(b);
    const taken = (await province(b, "c07")).own!.factoryWork;
    expect(taken).toBeGreaterThanOrEqual(begun);
    expect(await works(b)).toEqual([]);
    await b.locator('.mapmodes button[data-mode="economy"]').click();
    await open(b, "c07");
    await b.locator(".build-factory").click();
    // Its own worn divisions are supplied first.
    await until(b, "crimson builds on", `at("c07").own.factoryWork > ${taken + 1}`);
    await expect(b.locator(".panel .joblist")).toContainText("Juddock 생산 시설 0 → 1");
    await shot(b, "5-captured-site");
  });
});
