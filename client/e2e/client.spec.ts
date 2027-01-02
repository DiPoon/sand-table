// The web client against the real server, in order on one fresh match:
// two tabs from the join screen to a capture, mouse controls, and a refused join.
// Screenshots go to test-results/screens for a person to look at.

import { create, toBinary } from "@bufbuild/protobuf";
import { expect, type Page, test } from "@playwright/test";
import { ErrorCode, ServerMessageSchema } from "../src/gen/sandtable/v1/sandtable_pb";
import { arrive, listOff, seatButton } from "./army-match";

type Pt = { x: number; y: number };

const SHOTS = "test-results/screens";

function g<T>(page: Page, expr: string): Promise<T> {
  return page.evaluate(`(() => { const g = window.sandtable; return ${expr}; })()`) as Promise<T>;
}

function prov(page: Page, key: string): Promise<number> {
  return g<number>(page, `g.store.static.provinces.findIndex(p => p.key === ${JSON.stringify(key)})`);
}

async function shot(page: Page, name: string) {
  await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

async function joinAs(page: Page, name: string, faction: string) {
  await arrive(page);
  const button = page.locator(`.faction[data-key="${faction}"]`);
  await expect(button).toBeEnabled();
  await page.getByLabel("이름").fill(name);
  await button.click();
  await seatButton(page).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
  await listOff(page);
}

async function clickCounter(page: Page, division: number, shift = false) {
  await page.waitForFunction((id) => !!(window as any).sandtable.counterOf(id), division);
  const p = await g<Pt>(page, `g.counterOf(${division})`);
  if (shift) await page.keyboard.down("Shift");
  await page.mouse.click(p.x, p.y);
  if (shift) await page.keyboard.up("Shift");
}

async function rightClickProvince(page: Page, key: string) {
  const p = await g<Pt>(page, `g.screenOf(${await prov(page, key)})`);
  await page.mouse.click(p.x, p.y, { button: "right" });
}

/** Waits until this tab shows the paused (or running) state and the last tick is applied. */
async function settled(page: Page, paused: boolean) {
  await page.waitForFunction((v) => {
    const s = (window as any).sandtable.store;
    return s.status?.paused === v && (!v || s.tick === s.status.tick);
  }, paused);
  // The store asks for a frame as it applies the tick; wait until it is drawn.
  if (paused) await page.waitForFunction(() => (window as any).sandtable.drawn);
}

async function setPaused(page: Page, paused: boolean) {
  if ((await g<boolean>(page, "g.store.status.paused")) !== paused) await page.keyboard.press("Space");
  await settled(page, paused);
}

/** Pauses, takes a screenshot of every tab, resumes. */
async function moment(name: string, host: Page, others: Record<string, Page>) {
  await setPaused(host, true);
  for (const [who, p] of Object.entries(others)) {
    await settled(p, true);
    await shot(p, `${name}-${who}`);
  }
  await setPaused(host, false);
}

test.describe.serial("web client", () => {
  test("two tabs: join, lobby, start, attack, retreat, capture, fog, reload", async ({ context }) => {
    // Tab A: the join screen lists the free factions of the room.
    const a = await context.newPage();
    await arrive(a);
    await expect(a.locator(".join-status")).toHaveText("작은 지도 · 나라 2곳");
    await expect(a.locator(".faction")).toHaveCount(2);
    // The list refreshes every 2 seconds without replacing the buttons: focus and clicks survive it.
    const crimsonButton = await a.locator('.faction[data-key="crimson"]').elementHandle();
    await crimsonButton!.focus();
    await a.waitForTimeout(2500);
    expect(await crimsonButton!.evaluate((b) => b.isConnected && document.activeElement === b)).toBe(true);
    await shot(a, "1-join");
    await joinAs(a, "alice", "azure");
    await expect(a.locator(".lobby")).toBeVisible();
    await expect(a.locator(".mapmodes button")).toHaveText(["정치", "지형", "경제"]);
    await expect(a.locator(".lobby button.primary")).toBeVisible(); // first in: host

    // Tab B sees by whom azure is led, and that they may be asked to share it.
    const b = await context.newPage();
    await b.goto("/");
    const azure = b.locator('.faction[data-key="azure"]');
    await expect(azure.locator(".faction-people")).toHaveText("alice");
    await expect(azure.locator(".faction-state")).toHaveText("함께 맡기");
    await shot(b, "2-join-taken");
    await joinAs(b, "bob", "crimson");
    await expect(b.locator(".lobby-hint")).toHaveText("호스트가 판을 시작하기를 기다리는 중입니다.");
    await expect(b.locator(".lobby button.primary")).toBeHidden();
    await expect(a.locator(".lobby-players li")).toHaveCount(2);
    await shot(a, "3-lobby-host");
    await shot(b, "3-lobby-guest");

    // The host starts; only the host may change the speed.
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await expect(b.locator(".lobby")).toBeHidden();
    await expect(b.locator(".speed").first()).toBeDisabled();

    // Orders with the mouse: azure's 3rd Infantry and 1st Armored attack Larkspur, and crimson's
    // 11th Infantry falls back from Ironbridge to Marrowdale, out of azure's sight.
    // Given while paused, at the start: the battle's luck depends on the tick
    // they land on, which must not depend on how fast this machine is.
    await setPaused(a, true);
    await settled(b, true);
    const larkspur = await prov(a, "p12");
    await clickCounter(a, 3);
    await clickCounter(a, 4, true);
    await rightClickProvince(a, "p12");
    await clickCounter(b, 5);
    await rightClickProvince(b, "p13");
    await a.locator(".speed", { hasText: "4" }).click();
    await expect(b.locator(".speed.active")).toHaveText("4");
    await setPaused(a, false);
    await expect(a.locator(".clock")).not.toHaveText("1일차 00시");

    await a.waitForFunction((p) => (window as any).sandtable.store.provinces[p].inBattle, larkspur);
    await moment("4-battle", a, { azure: a, crimson: b });
    await a.waitForFunction(() => (window as any).sandtable.store.divisions.some((d: any) => d.retreating));
    await moment("5-retreat", a, { azure: a, crimson: b });
    await a.waitForFunction((p) => (window as any).sandtable.store.provinces[p].controller === 1, larkspur, { timeout: 60_000 });
    await setPaused(a, true);
    await settled(b, true);
    await shot(a, "6-captured-azure");
    await shot(b, "6-captured-crimson");

    // Fog: crimson sees its 11th Infantry in Marrowdale, azure does not.
    const marrowdale = await prov(b, "p13");
    expect(await g<number>(b, "g.store.division(5)?.province")).toBe(marrowdale);
    expect(await g<boolean>(a, "!!g.store.division(5)")).toBe(false);
    expect(await g<boolean>(a, `g.store.provinces[${marrowdale}].visible`)).toBe(false);
    // Azure's rear is in crimson's fog, and still shows azure as controller.
    const ashford = await prov(b, "p01");
    expect(await g<object>(b, `g.store.provinces[${ashford}]`)).toMatchObject({ controller: 1, visible: false, inBattle: false, own: undefined });

    // Reloading a tab rejoins the same faction without the join screen.
    for (const [page, faction, name] of [
      [a, 1, "Azure League"],
      [b, 2, "Crimson Pact"],
    ] as const) {
      const tick = await g<number>(page, "g.store.tick");
      await page.reload();
      await page.waitForFunction(() => (window as any).sandtable?.store.joined);
      await expect(page.locator(".join")).toHaveCount(0);
      expect(await g<number>(page, "g.store.factionId")).toBe(faction);
      await expect(page.locator(".me")).toContainText(name);
      expect(await g<number>(page, "g.store.tick")).toBe(tick); // still paused
    }
    await expect(a.locator(".player")).toHaveCount(2);
    await shot(a, "7-reloaded-azure");
    await a.close();
    await b.close();
  });

  test("the join screen asks for the browser of a PC on a narrow screen only, and lets one in all the same", async ({ browser, baseURL }) => {
    const screens = [
      [390, 844, false, true], [844, 390, false, true], [844, 390, true, true], [932, 430, true, true],
      [1280, 480, false, false], [1024, 460, false, false], [1024, 768, false, false], [1440, 860, false, false],
    ] as const;
    for (const [width, height, phone, narrow] of screens) {
      const context = await browser.newContext({ baseURL, viewport: { width, height }, isMobile: phone, hasTouch: phone });
      const page = await context.newPage();
      await arrive(page);
      await expect(page.locator(".faction").first()).toBeVisible();
      const notice = page.locator(".join-narrow");
      const join = seatButton(page);
      if (narrow) {
        await expect(notice).toContainText("PC의 브라우저에서 열어 주세요");
        await join.scrollIntoViewIfNeeded();
        await expect(notice).toBeInViewport({ ratio: 1 }); // wherever one scrolls
        await join.click({ trial: true });
      } else {
        await expect(notice).toBeHidden();
        const [map, card] = [await page.locator(".join-atlas").boundingBox(), await page.locator(".join-card").boundingBox()];
        expect(map!.x + map!.width, `${width}x${height}: the map is beside the list`).toBeLessThanOrEqual(card!.x);
      }
      await context.close();
    }
  });

  test("select, order with a right click, and the server moves the division", async ({ page }) => {
    // The match is running but paused: everybody left after the last test.
    await joinAs(page, "carol", "azure");
    await expect(page.locator(".lobby")).toBeHidden();
    await expect(page.locator(".players .absent"), "the match stops for the last one of them as well").toHaveText("끊김");
    await setPaused(page, true);

    // Left click selects an own division.
    await clickCounter(page, 2);
    expect(await g<number[]>(page, "[...g.selected]")).toEqual([2]);
    await expect(page.locator(".panel h2")).toHaveText("2nd Infantry");
    await expect(page.locator(".panel")).toContainText("Fallowfield");

    // A foreign division is not selected: its province is shown instead.
    await clickCounter(page, 6);
    expect(await g<number[]>(page, "[...g.selected]")).toEqual([]);
    await expect(page.locator(".panel h2")).toHaveText("Jadewater");
    await expect(page.locator(".panel")).toContainText("언덕");
    await expect(page.locator(".panel")).toContainText("Crimson Pact");
    await shot(page, "8-province-panel");

    // Right click on Greyhaven orders the move; the browser menu stays closed.
    await clickCounter(page, 2);
    const greyhaven = await prov(page, "p07");
    const target = await g<Pt>(page, `g.screenOf(${greyhaven})`);
    const prevented = await page.evaluate(({ x, y }) => {
      const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 2 });
      document.elementFromPoint(x, y)!.dispatchEvent(e);
      return e.defaultPrevented;
    }, target);
    expect(prevented).toBe(true);
    // The way shows at once. The server hears of it when the match goes on.
    await page.waitForFunction((p) => (window as any).sandtable.store.division(2)?.path[0] === p, greyhaven);
    await shot(page, "9-order-planned");
    await page.waitForTimeout(500);
    expect(await g<number[]>(page, "g.store.division(2).walk.path")).toEqual([]);
    await setPaused(page, false);
    await page.waitForFunction((p) => (window as any).sandtable.store.division(2)?.walk.path[0] === p, greyhaven);
    await page.locator(".speed", { hasText: "5" }).click();
    await expect(page.locator(".speed.active")).toHaveText("5");
    await page.waitForFunction((p) => (window as any).sandtable.store.division(2)?.province === p, greyhaven, { timeout: 30_000 });
    await expect(page.locator(".panel")).toContainText("Greyhaven");
    await expect(page.locator(".panel")).toContainText("정지");
    await shot(page, "10-division-panel");

    // Shift adds to the selection. A lake has no path; the refusal is shown in Korean.
    await clickCounter(page, 4, true);
    expect((await g<number[]>(page, "[...g.selected]")).sort()).toEqual([2, 4]);
    await expect(page.locator(".panel h2")).toHaveText("사단 2개 선택");
    await rightClickProvince(page, "p11");
    await expect(page.locator(".toast.error").first()).toContainText("그곳으로 가는 경로가 없습니다");
    await shot(page, "11-rejected");

    // Both into Greyhaven. Zoomed all the way out the cells of this small map still have room for
    // counters of their own: at least one of the two shows, beside "+1" if it has to.
    await rightClickProvince(page, "p07");
    await page.waitForFunction((p) => (window as any).sandtable.store.division(4)?.province === p, greyhaven, { timeout: 30_000 });
    const center = await g<Pt>(page, `g.screenOf(${greyhaven})`);
    await page.mouse.move(center.x, center.y);
    for (let i = 0; i < 10; i++) await page.mouse.wheel(0, 400);
    await page.waitForFunction(() => {
      const g = (window as any).sandtable;
      return g.cam.scale === g.cam.minScale && g.drawn && (!!g.counterOf(2) || !!g.counterOf(4));
    });
    await shot(page, "11b-zoomed-out");

    // Esc clears the selection.
    await page.keyboard.press("Escape");
    expect(await g<number[]>(page, "[...g.selected]")).toEqual([]);
    await expect(page.locator(".panel")).toBeHidden();
  });

  test("a refused join goes back to the join screen", async ({ context }) => {
    const owner = await context.newPage();
    await joinAs(owner, "dave", "azure");

    // A tab that believes it holds azure, with a token the server does not know.
    const other = await context.newPage();
    await other.goto("/");
    await other.evaluate(() =>
      sessionStorage.setItem("sandtable.session", JSON.stringify({ matchId: "default", faction: "azure", playerName: "eve", token: "bogus" })),
    );
    await other.reload();
    await expect(other.locator(".join-message")).toHaveText("이미 다른 사람이 잡은 나라입니다");
    expect(await other.evaluate(() => sessionStorage.getItem("sandtable.session"))).toBeNull();
    await shot(other, "12-refused");
    // The owner was not disturbed.
    expect(await g<number>(owner, "g.store.factionId")).toBe(1);
  });

  test("a tab that was open before the server was built again hears that the versions differ", async ({ page }) => {
    await arrive(page);
    const button = page.locator(".faction:enabled").first();
    await expect(button).toBeEnabled();
    await page.getByLabel("이름").fill("frank");
    // The server has been built again since: none of the files this page has yet to fetch is there any more, the thread
    // of the staff among them.
    await page.route(/\/assets\/[^/]+\.(js|wasm)$/, (route) => route.fulfill({ status: 404 }));
    // It speaks another version of the protocol now, and answers a hello as it does (crates/server/src/session.rs).
    const error = { code: ErrorCode.UNSUPPORTED_VERSION, message: "unsupported protocol version", fatal: true };
    const refusal = toBinary(ServerMessageSchema, create(ServerMessageSchema, { msg: { case: "error", value: error } }));
    await page.routeWebSocket(/\/ws$/, (ws) => {
      ws.onMessage(() => {
        ws.send(Buffer.from(refusal));
        ws.close();
      });
    });
    await button.click();
    await seatButton(page).click();
    // The page hears it without any of those files, and says the same as a tab that was in the match.
    await expect(page.locator(".join-message")).toHaveText("서버와 프로토콜 버전이 다릅니다. 페이지를 새로고침해 주세요.");
    await expect(page.locator(".toast")).toHaveCount(0);
  });

  test("a page whose thread for the staff does not start says so, and a reload puts it right", async ({ page }) => {
    const thread = /\/assets\/staff-worker[^/]*\.js$/;
    const trouble = page.locator(".staffless");
    const joined = () => page.waitForFunction(() => window.sandtable?.store.joined && window.sandtable.session.ready);
    const reload = () => Promise.all([page.waitForEvent("load"), trouble.getByRole("button", { name: "새로고침" }).click()]);
    await arrive(page);
    const button = page.locator(".faction:enabled").first();
    await expect(button).toBeEnabled();
    await page.getByLabel("이름").fill("grace");
    // The server has been built again with only the page changed: the version and the staff.wasm are the same, and just the
    // file of the thread has another name.
    await page.route(thread, (route) => route.fulfill({ status: 404 }));
    await button.click();
    await seatButton(page).click();
    await joined();
    expect(page.workers(), "the staff runs in the page").toHaveLength(0);
    await expect(trouble).toContainText("작전 계산이 화면과 따로 돌지 못해");
    await test.step("it lies flat at the top, and leaves every tool to the pointer", async () => {
      // Run by itself, this check finds the match not started yet.
      const start = page.locator(".lobby").getByRole("button", { name: "시작", exact: true });
      if (await start.isVisible()) await start.click();
      await expect(page.locator(".lobby")).toBeHidden();
      // Those before left the match, and the server stopped it: that banner is another one.
      const stopped = page.locator(".banner.stopped");
      if (await stopped.isVisible()) await stopped.getByRole("button").click();
      await expect(stopped).toBeHidden();
      const { width, height } = page.viewportSize()!;
      for (const wide of [390, 640, 1024, width]) {
        await page.setViewportSize({ width: wide, height });
        await expect.poll(async () => (await trouble.boundingBox())!.height, `${wide} wide`).toBeLessThan(80);
        await shot(page, `13-staff-in-page-${wide}`);
        const free = (tools: string) => expect.poll(() => page.locator(tools).evaluateAll((all) => all.filter((tool) => {
          const { x, y, width, height } = tool.getBoundingClientRect();
          return document.elementFromPoint(x + width / 2, y + height / 2)?.closest(".staffless");
        }).map((tool) => tool.textContent)), `covered, ${wide} wide`).toEqual([]);
        await expect(page.locator(".mapbar button")).toHaveCount(6);
        await expect(page.locator(".mapbar .renew"), "the one of the host").toBeVisible();
        await free(".mapbar button");
        await page.getByRole("button", { name: "경제", exact: true }).click();
        await expect(page.locator(".works .build-tool")).not.toHaveCount(0);
        await free(".works .build-tool");
        await page.getByRole("button", { name: "정치", exact: true }).click();
      }
    });

    // The same where the file is lost on the way.
    await page.unroute(thread);
    await page.route(thread, (route) => route.abort("connectionreset"));
    await reload();
    await joined();
    await expect(trouble).toContainText("작전 계산이 화면과 따로 돌지 못해");

    await page.unroute(thread);
    await reload();
    await joined();
    expect(page.workers()).toHaveLength(1);
    await expect(trouble).toBeHidden();

    // The thread starts, and what the staff is made of never comes: the match shows all the same, and the page says why it does not plan.
    await page.context().route(/\.wasm$/, (route) => route.abort("connectionreset"));
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await expect(trouble).toBeVisible();
    await expect(page.locator(".toast", { hasText: "작전 계산을 시작하지 못했습니다" })).toBeVisible();
    await shot(page, "14-staff-never-came");
    await page.context().unroute(/\.wasm$/);
    await reload();
    await joined();
    await expect(trouble).toBeHidden();
  });
});
