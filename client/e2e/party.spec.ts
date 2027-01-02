// Two friends lead one nation together (issue #343, docs/party-plan.md section 8.1): one asks to be let in, the corps are dealt
// out in the lobby and handed over in the match, and what one leads the other sees but does not order. On North Africa.
// Screenshots go to test-results/screens.

import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join as path, resolve } from "node:path";
import { type Browser, expect, type Page, test } from "@playwright/test";
import { MissionKind } from "../src/gen/sandtable/v1/staff_pb";
import { arrive, clickCell, focus, join, redrawn } from "./army-match";
import { address, port, url } from "./ports";
import { Relay } from "./relay";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match on its own server");
test.setTimeout(180_000);

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/party-${name}.png` });
const toast = (page: Page, text: string | RegExp) => page.locator(".toast:not(.gone)", { hasText: text });
const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const tick = (page: Page) => page.evaluate(() => window.sandtable.store.tick);
const runs = async (page: Page, ticks = 3) => {
  const at = await tick(page);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + ticks);
};
const missions = (page: Page, corps: number) => page.evaluate((id) => window.sandtable.store.army(id)!.queue.map((m) => m.kind), corps);
const open = async (browser: Browser) => (await browser.newContext({ baseURL: url(8196), viewport: { width: 1280, height: 760 } })).newPage();
/** The division of a corps to click on, where no other stands. */
const alone = (page: Page, corps: number) => page.evaluate((id) => {
  const { divisions } = window.sandtable.store;
  return divisions.find((d) => d.army === id && divisions.every((o) => o.province !== d.province || o.army === id))!.province;
}, corps);

test("two who share a nation go to another map together, and one may move out", async ({ browser }) => {
  const a = await open(browser);
  const b = await open(browser);
  const broken: string[] = [];
  for (const page of [a, b]) page.on("pageerror", (e) => broken.push(e.message));
  const at = (page: Page) => page.evaluate(() => {
    const { status, static: st, factionId, seat, charge } = window.sandtable.store;
    return { map: status?.scenario, nation: st?.faction(factionId)?.key, seat, shares: !!charge };
  });
  const rows = (page: Page) => page.locator(".lobby-players li:not(.free, .opponent)").evaluateAll((all) =>
    all.sort((x, y) => Number(x.style.order) - Number(y.style.order)).map((li) => li.querySelector(".name")!.textContent));
  const ask = async () => {
    await arrive(b);
    await b.getByLabel("이름").fill("서연");
    await b.locator('.faction[data-key="france"]').click();
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await a.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await expect.poll(() => at(b)).toMatchObject({ nation: "france", seat: 2, shares: true });
  };
  const map = (name: string) => a.locator(".lobby .map-choice button", { hasText: name });
  await join(a, "지우", "france");
  await ask();

  await test.step("the map is changed: both are in one nation there, and deal out anew", async () => {
    await a.locator(".share-row").nth(2).locator("select").selectOption({ label: "서연" });
    await expect(b.locator(".share-row").nth(2).locator("option:checked")).toContainText("서연");
    await map("유럽").click();
    for (const [page, seat] of [[a, 1], [b, 2]] as const) {
      await expect.poll(() => at(page)).toEqual({ map: "europe", nation: "france", seat, shares: true });
      await expect.poll(() => rows(page)).toEqual(["지우", "서연"]);
      await expect(page.locator(".share-row").nth(2).locator("option:checked")).toContainText("지우");
      await expect(page.locator(".lobby-note")).toHaveText("지도가 바뀌었습니다: 유럽. 내 나라는 프랑스입니다. 제한 시간은 없습니다. 맡을 군단은 다시 나누세요.");
    }
    await shot(a, "map-europe");
    await shot(b, "map-europe-guest");
    await map("대칭 지도").click();
    for (const page of [a, b]) await expect.poll(() => at(page)).toMatchObject({ map: "duel", nation: "fuzaldhas", shares: true });
  });

  await test.step("one who was away while the nation became another has the seat still, and nobody is asked", async () => {
    await b.goto("about:blank");
    await expect.poll(() => a.evaluate(() => window.sandtable.store.charge!.others[0].present)).toBe(false);
    await map("북아프리카").click();
    await expect.poll(() => at(a)).toMatchObject({ map: "north-africa", nation: "france", shares: true });
    await b.goto("/");
    await expect(b.locator(".join-message")).toHaveText("지도가 바뀌어 내 자리는 이제 프랑스입니다. 함께 맡기를 누르면 돌아갑니다.");
    await shot(b, "moved-seat");
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await expect.poll(() => at(b)).toEqual({ map: "north-africa", nation: "france", seat: 2, shares: true });
    await expect(a.locator(".lobby .party-row")).toHaveCount(0);
    await map("대칭 지도").click();
    for (const page of [a, b]) await expect.poll(() => at(page)).toMatchObject({ map: "duel", nation: "fuzaldhas", shares: true });
  });

  await test.step("one moves to a free nation: each leads one alone", async () => {
    const move = b.locator(".lobby-players .move:visible");
    await expect(move).toHaveAttribute("title", /지금 나라는 지우에게 맡깁니다/);
    await move.click();
    await expect.poll(() => at(b)).toEqual({ map: "duel", nation: "madrost", seat: 1, shares: false });
    await expect.poll(() => at(a)).toEqual({ map: "duel", nation: "fuzaldhas", seat: 1, shares: false });
    for (const page of [a, b]) {
      await expect(page.locator(".lobby-share")).toBeHidden();
      await expect.poll(() => rows(page)).toEqual(["지우", "서연"]);
    }
    await shot(a, "moved-out");
    // The page is loaded again in the nation it moved to.
    await b.reload();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    expect(await at(b)).toMatchObject({ nation: "madrost", shares: false });
    await map("북아프리카").click();
    await expect.poll(() => at(a)).toMatchObject({ map: "north-africa", nation: "france" });
  });

  await test.step("who was given nothing is not said to be through with the guide", async () => {
    await b.getByRole("button", { name: "나가기", exact: true }).click();
    await ask();
    for (const page of [a, b]) await page.locator(".lobby").getByLabel("첫 판 따라 하기").check();
    await expect.poll(() => a.evaluate(() => window.sandtable.store.status!.players.map((p) => p.reading))).toEqual([true, false]);
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await expect(b.locator(".party-row")).toContainText("맡은 군단이 없습니다");
    await expect(toast(a, "따라 하기를 끝냈습니다")).toHaveCount(0);
    await shot(a, "guide");
  });

  await test.step("one who gives up the match for a new one is told that it is the other's too", async () => {
    await b.getByRole("button", { name: "나가기", exact: true }).click();
    await expect(b.locator(".join")).toBeVisible();
    await b.context().close();
    await a.getByRole("button", { name: "나가기", exact: true }).click();
    await a.getByRole("button", { name: "그만두고 처음으로" }).click();
    await expect(a.locator(".confirm p")).toContainText("서연과 함께 맡은 나라입니다. 그만두면 서연도 이어서 할 수 없습니다.");
    await shot(a, "drop");
    await a.locator(".confirm").getByRole("button", { name: "그만두고 처음으로" }).click();
    await expect(a.locator(".join-ways")).toBeVisible();
  });
  expect(broken).toEqual([]);
  await a.context().close();
});

test("two lead one nation, from the first page to coming back", async ({ browser }) => {
  const a = await open(browser);
  const b = await open(browser);
  await join(a, "민수", "france");
  let border = -1;

  await test.step("the second one asks, and is told whom they wait for", async () => {
    await arrive(b);
    const nation = b.locator('.faction[data-key="france"]');
    await expect(nation.locator(".faction-people")).toHaveText("민수");
    await expect(nation.locator(".faction-state")).toHaveText("함께 맡기");
    await b.getByLabel("이름").fill("영희");
    await nation.click();
    await shot(b, "ask");
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await expect(b.locator(".banner.asking")).toContainText("민수가 받아 주기를 기다립니다");
    await expect(a.locator(".lobby .party-row")).toContainText("영희가 프랑스를 함께 맡고 싶어 합니다");
    await shot(a, "asked");
    await shot(b, "waiting");
  });

  await test.step("turned down, they may pick again", async () => {
    await a.getByRole("button", { name: "거절" }).click();
    await expect(b.locator(".join-message")).not.toBeEmpty();
    await expect(a.locator(".lobby .party-row")).toHaveCount(0);
  });

  await test.step("let in, they are told so while the staff is still on its way", async () => {
    let arrives = () => {};
    const held = new Promise<void>((done) => (arrives = done));
    await b.context().route(/\.wasm$/, async (route) => {
      await held;
      await route.continue();
    });
    await arrive(b); // the one before had it loaded
    await b.getByLabel("이름").fill("영희");
    await b.locator('.faction[data-key="france"]').click();
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await expect(b.locator(".banner.asking")).toContainText("민수가 받아 주기를 기다립니다");
    await a.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await expect(b.locator(".banner.asking")).toContainText("함께 맡게 됐습니다. 판을 불러오는 중입니다…");
    await shot(b, "let-in");
    arrives();
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await b.context().unroute(/\.wasm$/);
  });

  await test.step("the corps are dealt out in the lobby, by the one who has them", async () => {
    await expect(b.locator(".banner.asking")).toBeHidden();
    await expect(b.locator(".lobby-players li", { hasText: "프랑스" })).toHaveCount(2);
    await expect(a.locator(".share-row")).toHaveCount(5);
    await expect(b.locator(".share-row select").first()).toBeDisabled();
    for (const n of [2, 3]) await a.locator(".share-row").nth(n).locator("select").selectOption({ label: "영희" });
    for (const page of [a, b]) {
      for (const n of [2, 3]) await expect(page.locator(".share-row").nth(n).locator("option:checked")).toContainText("영희");
      await expect(page.locator(".share-row").nth(0).locator("option:checked")).toContainText("민수");
    }
    await shot(a, "deal");
    await shot(b, "dealt");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await runs(b);
  });

  await test.step("each has their own corps, and sees whose the others are", async () => {
    await expect(a.locator(".army-holder")).toHaveText(["영희", "영희"]);
    await expect(b.locator(".army-holder")).toHaveText(["민수", "민수"]);
    await card(b, 3).click();
    await shot(b, "own-corps");
  });

  await test.step("an order to the corps of the other moves nothing, and says whose it is", async () => {
    const at = await alone(b, 1);
    await focus(b, at);
    await redrawn(b);
    await clickCell(b, at);
    await clickCell(b, at, "right");
    await expect(toast(b, "민수가 맡은")).toHaveCount(1);
    await shot(b, "not-yours");
  });

  await test.step("who does not build reads who does, and has nothing to press there", async () => {
    await b.getByRole("button", { name: "경제", exact: true }).click();
    await expect(b.locator(".works-others")).toContainText("민수가 맡고 있습니다");
    await expect(b.locator(".works button:visible")).toHaveCount(0);
    await expect(a.locator(".works-others:visible")).toHaveCount(0);
    await shot(b, "economy");
    await b.getByRole("button", { name: "정치", exact: true }).click();
  });

  await test.step("a list that is open stays open while the match runs, and hands over a corps with what it is at", async () => {
    await card(a, 2).click();
    border = await a.evaluate(() => {
      const { store } = window.sandtable;
      const { neighbours } = store.static!;
      return store.provinces.findIndex((p, at) => p.controller === store.factionId
        && neighbours[at].some((n) => ![0, store.factionId].includes(store.provinces[n].controller)));
    });
    await focus(a, border);
    await redrawn(a);
    await a.keyboard.press("f");
    await clickCell(a, border);
    await expect.poll(() => missions(a, 2)).toEqual([MissionKind.FRONT]);
    await a.keyboard.press("Escape");
    await card(a, 2).click();
    const list = a.locator(".armybar .holder select");
    await list.focus();
    await list.evaluate((e) => ((e as unknown as { mark: boolean }).mark = true));
    await runs(a, 5);
    expect(await list.evaluate((e) => (e as unknown as { mark?: boolean }).mark === true && document.activeElement === e)).toBe(true);
    const before = await missions(a, 2);
    await list.selectOption({ label: "영희" });
    await expect(toast(b, "민수가 제2군단을 넘겼습니다")).toHaveCount(1);
    await expect(b.locator(".army-holder")).toHaveText(["민수"]);
    expect(await missions(b, 2)).toEqual(before);
    await shot(b, "handed");
    await shot(a, "gave");
    await expect(toast(b, "민수가 제2군단을 넘겼습니다")).toHaveClass(/link/);
    const at = (await toast(b, "민수가 제2군단을 넘겼습니다").boundingBox())!;
    await b.mouse.click(at.x + at.width / 2, at.y + at.height / 2);
    await expect.poll(() => b.evaluate(() => (window.sandtable as unknown as { army: number }).army)).toBe(2);
  });

  await test.step("where fronts of both overlap it says whose the other is, and nothing that cannot be done", async () => {
    await card(a, 1).click();
    await focus(a, border);
    await redrawn(a);
    await a.keyboard.press("f");
    await clickCell(a, border);
    await expect(toast(a, "영희의 제2군단도 같은 곳을 맡아 겹쳐 섭니다")).toContainText("한 사람이 맡아 야전군으로 묶거나");
    await a.keyboard.press("Escape");
    await shot(a, "overlap");
    const height = () => a.locator("canvas.map").evaluate((e) => e.clientHeight);
    const before = await height();
    await card(a, 2).click({ modifiers: ["ControlOrMeta"] });
    await expect(a.locator(".slot")).toHaveText("내 군단 1개만 따릅니다");
    expect(await height()).toBe(before);
    await shot(a, "mixed");
  });

  await test.step("one is lost: the other takes over what they had, and goes on", async () => {
    await b.goto("about:blank");
    const row = a.locator(".party-row", { hasText: "영희가 자리를 비웠습니다" });
    await expect(row).toBeVisible();
    await expect(a.locator(".standstill")).toBeVisible();
    await shot(a, "lost");
    await card(a, 1).click();
    const list = a.locator(".armybar .holder select");
    await expect(list.locator("option", { hasText: "영희 · 끊김" }), "nothing goes to who is away").toBeDisabled();
    await expect(list.locator("option", { hasText: "민수" })).toBeEnabled();
    await a.keyboard.press("Escape");
    // What they were given and have not read is not seen from here, so it does not say that there is none.
    await card(a, 3).click();
    const said = a.locator(".armybar .summary-line");
    await expect(said).toHaveText("넘긴 작전이 있으면 영희가 돌아올 때 이어집니다");
    expect(await said.evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0);
    await shot(a, "kept-for-them");
    await a.keyboard.press("Escape");
    await row.getByRole("button", { name: "영희의 군단 이어받기" }).click();
    await expect(a.locator(".army-holder")).toHaveCount(0);
    await expect(row).toHaveCount(0);
  });

  await test.step("they come back to their seat, and read what became of it", async () => {
    await b.goto("/");
    await b.waitForFunction(() => window.sandtable?.store.joined);
    await expect(toast(b, "자리를 비운 동안 민수가 군단 3개를 이어받았습니다")).toHaveCount(1);
    await expect(b.locator(".party-row")).toContainText("맡은 군단이 없습니다. 민수가");
    await expect(a.locator(".party-row")).toContainText("영희가 맡은 군단이 없습니다");
    await shot(b, "back");
    await shot(a, "idle");
  });

  await test.step("one who leaves on their own finds their nation picked", async () => {
    await b.getByRole("button", { name: "나가기", exact: true }).click();
    await b.getByLabel("이름").fill("영희");
    await expect(b.locator('.faction[data-key="france"]')).toHaveAttribute("aria-checked", "true");
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await a.getByRole("button", { name: "받기", exact: true }).click();
    await b.waitForFunction(() => window.sandtable?.store.joined);
  });

  await test.step("giving up is for both, and the other reads who did", async () => {
    await a.getByRole("button", { name: "항복", exact: true }).click();
    await expect(a.getByText("영희와 함께 맡은 나라입니다.")).toBeVisible();
    await shot(a, "surrender");
    await a.getByRole("button", { name: "항복합니다" }).click();
    const resume = a.getByRole("button", { name: "재개", exact: true });
    if (await resume.isVisible()) await resume.click(); // it is taken when the match goes on
    await expect(b.locator(".result")).toContainText("민수가 항복을 정했습니다.");
    await expect(a.locator(".result")).toBeVisible();
    await expect(a.locator(".result")).not.toContainText("민수가");
    await shot(b, "surrendered");
  });
  await a.context().close();
  await b.context().close();
});

// The one who keeps the match restarts the server, and the network between goes and comes: both pages stay open all the while.
test("both come back to their own after the network goes, and after the server starts again", async ({ browser }) => {
  const home = await mkdtemp(path(tmpdir(), "sandtable-party-"));
  const at = port(8195);
  const start = async () => {
    const server = spawn(resolve("../bin/sandtable-server"), ["--addr", `127.0.0.1:${at}`, "--state-dir", home, "--seed", "42", "--no-opponents", "--scenario", "north-africa"], { cwd: resolve(".."), stdio: "ignore" });
    await expect.poll(() => fetch(`${address(at)}/api/match?id=default`).then((r) => r.ok, () => false)).toBe(true);
    return server;
  };
  const stop = async (server: Awaited<ReturnType<typeof start>>) => {
    const gone = once(server, "exit");
    server.kill("SIGTERM");
    await gone;
  };
  let server = await start();
  const relay = await Relay.open(at);
  const theirs = await Relay.open(at); // the way of the second one alone
  // At an address of its own, so that it is not led along like a first match (playwright.config.ts).
  const [a, b] = await Promise.all([relay, theirs].map(async ({ url }) => {
    const storageState = { cookies: [], origins: [{ origin: url, localStorage: [{ name: "sandtable.guide", value: "off" }] }] };
    return (await browser.newContext({ baseURL: url, viewport: { width: 1280, height: 760 }, storageState })).newPage();
  }));
  const lost = (page: Page) => page.locator(".banner", { hasText: "서버와 연결이 끊겼습니다" });
  const waiting = (page: Page) => page.locator(".banner.asking");
  const joined = (page: Page) => page.waitForFunction(() => window.sandtable.session.ready);
  const holders = (page: Page) => page.locator(".army-holder").allTextContents();
  try {
    await join(a, "민수", "france");
    await arrive(b);
    await b.getByLabel("이름").fill("영희");
    await b.locator('.faction[data-key="france"]').click();
    await b.getByRole("button", { name: "함께 맡기", exact: true }).click();
    await a.getByRole("button", { name: "함께 맡기", exact: true }).click();
    for (const n of [2, 3]) await a.locator(".share-row").nth(n).locator("select").selectOption({ label: "영희" });
    await a.locator(".lobby button.primary").click();
    await runs(b, 1);

    await test.step("the network goes and comes: nobody is asked", async () => {
      for (const way of [relay, theirs]) way.cut();
      for (const page of [a, b]) await expect(lost(page)).toBeVisible();
      for (const page of [a, b]) await joined(page);
      for (const page of [a, b]) {
        await expect(lost(page)).toBeHidden();
        await expect(waiting(page)).toBeHidden();
        await expect(page.locator(".party-row")).toHaveCount(0);
      }
      expect([await holders(a), await holders(b)]).toEqual([["영희", "영희"], ["민수", "민수"]]);
    });

    await test.step("what was handed to one whose connection is gone by then goes on when they are back", async () => {
      const border = await a.evaluate(() => {
        const { store } = window.sandtable;
        const { neighbours } = store.static!;
        return store.provinces.findIndex((p, at) => p.controller === store.factionId
          && neighbours[at].some((n) => ![0, store.factionId].includes(store.provinces[n].controller)));
      });
      await card(a, 1).click();
      await focus(a, border);
      await redrawn(a);
      await a.keyboard.press("f");
      await clickCell(a, border);
      await expect.poll(() => missions(a, 1)).toEqual([MissionKind.FRONT]);
      await a.keyboard.press("Escape");
      await card(a, 1).click();
      theirs.holdDown();
      const kept = relay.kept.length;
      await a.locator(".armybar .holder select").selectOption({ label: "영희" });
      await expect.poll(() => holders(a)).toHaveLength(3);
      await expect.poll(() => relay.kept.length, "it is out of the plans of who gave it").toBeGreaterThan(kept);
      theirs.cut();
      await expect(lost(b)).toBeVisible();
      await joined(b);
      await expect.poll(() => holders(b)).toHaveLength(1);
      await expect.poll(() => missions(b, 1)).toEqual([MissionKind.FRONT]);
      await expect.poll(() => missions(a, 1), "and the other one sees it").toEqual([MissionKind.FRONT]);
      await shot(b, "handed-while-cut-off");
      // Back to how it was.
      await card(b, 1).click();
      await b.locator(".armybar .holder select").selectOption({ label: "민수" });
      await expect.poll(() => missions(a, 1)).toEqual([MissionKind.FRONT]);
      await expect.poll(() => holders(b)).toHaveLength(2);
      for (const page of [a, b]) await page.keyboard.press("Escape");
    });

    for (const answered of ["asked twice", "let in"]) await test.step(`the server starts again: the second to come gives up and asks again, or waits: ${answered}`, async () => {
      await stop(server);
      await expect(lost(b)).toBeVisible();
      await expect(waiting(b)).toBeHidden();
      server = await start();
      // Whoever comes first is let in at once.
      await expect.poll(async () => (await waiting(a).isVisible()) || (await waiting(b).isVisible())).toBe(true);
      const [first, second, name, other] = (await waiting(b).isVisible()) ? [a, b, "영희", "민수"] : [b, a, "민수", "영희"];
      await expect(waiting(second)).toContainText(`${other}가 받아 주기를 기다립니다`);
      await expect(lost(second)).toBeHidden();
      await expect(first.locator(".party-row")).toHaveCount(1);
      await expect(first.locator(".party-row")).toContainText(`${name}의 이름으로 다시 들어오려는 사람이 있습니다`);
      await shot(first, `restarted-${answered.replace(" ", "-")}-first`);
      await shot(second, `restarted-${answered.replace(" ", "-")}-second`);
      if (answered === "asked twice") {
        await waiting(second).getByRole("button", { name: "그만두기" }).click();
        await expect(first.locator(".party-row")).toContainText(`${name}의 군단 이어받기`);
        await second.getByLabel("이름").fill(name);
        await second.locator('.faction[data-key="france"]').click();
        await second.getByRole("button", { name: "함께 맡기", exact: true }).click();
      }
      await first.getByRole("button", { name: "받기", exact: true }).click();
      await joined(second);
      await expect(waiting(second)).toBeHidden();
      expect([await holders(a), await holders(b)]).toEqual([["영희", "영희"], ["민수", "민수"]]);
    });
  } finally {
    await Promise.all([a, b].map((page) => page.context().close()));
    for (const way of [relay, theirs]) way.close();
    await stop(server);
    await rm(home, { recursive: true });
  }
});
