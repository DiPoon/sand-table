// The title: who opens the address first picks what to play, a friend who was sent it reads whose match it is, and one who has a
// seat goes straight back to it (issue #339). On North Africa on 8191 for one who plays alone, on the symmetric map on 8190 for the tutorial, which opens its own map, on Europe on 8192 for friends.
// Screenshots go to test-results/screens.

import { type Browser, expect, type Page, test } from "@playwright/test";
import { join } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs fresh matches on its own servers");

const ABOUT = "지도 위에서 군단과 사단을 지휘해 적을 포위하고 섬멸하는 실시간 전략 게임";
const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/title-${name}.png` });
const open = async (browser: Browser, baseURL: string) => (await browser.newContext({ baseURL, viewport: { width: 1280, height: 720 } })).newPage();
const match = (page: Page) => page.evaluate(() => {
  const { status, isHost } = window.sandtable.store;
  return { phase: status!.phase, players: status!.players.map((p) => p.name), opponents: status!.opponents.length, limit: status!.timeLimit, map: status!.scenario, isHost };
});
/** Notes in the page whether one of these was ever to be seen, from the first drawing on. */
const watchFor = (page: Page, css: string) => page.addInitScript((css) => {
  const seen = window as unknown as { seen: boolean };
  seen.seen = false;
  const look = () => {
    seen.seen ||= [...document.querySelectorAll(css)].some((e) => e.checkVisibility());
    requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
}, css);
const seen = (page: Page) => page.evaluate(() => (window as unknown as { seen: boolean }).seen);

test("one who plays alone is in the match with three presses, and a reload leads back to it", async ({ browser }) => {
  let a = await open(browser, url(8191));
  await watchFor(a, ".lobby");
  const waits: string[] = []; // who could come in is nobody that the host has to let in
  a.on("request", (r) => void (r.url().includes("waiting") && waits.push(r.url())));
  await a.goto("/");
  await expect(a.locator(".join-about")).toHaveText(ABOUT);
  await expect(a.locator(".join-status")).toHaveText("북아프리카 · 나라 2곳");
  await expect(a.locator(".join-way strong")).toHaveText(["튜토리얼", "대전 시작", "커스텀 플레이"]);
  await expect(a.getByLabel("이름")).toBeHidden();
  await expect(a.locator(".join-seats")).toBeHidden();
  await expect(a.getByRole("link", { name: "1941년 독소전의 기록" })).toBeVisible();

  await test.step("the way back is there", async () => {
    await a.getByRole("button", { name: "커스텀 플레이" }).click();
    await expect(a.getByLabel("이름")).toBeFocused();
    await expect(a.getByRole("button", { name: "참가하기" }), "there is nothing to join").toBeHidden();
    await a.getByRole("button", { name: "처음으로" }).click();
    await expect(a.locator(".join-way").first()).toBeVisible();
    await expect(a.locator(".join-seats")).toBeHidden();
  });

  await a.getByRole("button", { name: "커스텀 플레이" }).click();
  await expect(a.getByLabel("첫 판 따라 하기")).not.toBeChecked();
  await expect(a.getByLabel("빈 나라는")).toBeChecked();
  await expect(a.locator(".limit-choices .active")).toHaveText("없음");
  await a.locator('.faction[data-key="france"]').click();
  await a.getByRole("button", { name: "시작", exact: true }).click();
  await a.waitForFunction(() => window.sandtable?.store.joined && window.sandtable.store.tick > 2);
  expect(await match(a)).toEqual({ phase: 2, players: [expect.stringMatching(/^플레이어 \d{4}$/)], opponents: 1, limit: 0, map: "north-africa", isHost: true });
  expect(await seen(a), "the lobby did not show").toBe(false);
  expect(waits).toEqual([]);
  await expect(a.locator(".mapbar .newcomer")).toBeHidden();

  await test.step("a friend who comes now reads whose match it is", async () => {
    const b = await open(browser, url(8191));
    await b.goto("/");
    await expect(b.locator(".join-status")).toHaveText(/^플레이어 \d{4}[이가] 연 판 · 북아프리카 · 진행 중\(\d+일차 \d\d시\)$/);
    await expect(b.locator(".join-full")).toContainText("판이 이미 시작됐습니다");
    await expect(b.locator(".join-ways")).toBeHidden();
    await expect(a.locator(".mapbar .newcomer"), "the host is told").toBeVisible({ timeout: 10_000 });
    await b.context().close();
  });

  await test.step("who has a seat does not see the title", async () => {
    await watchFor(a, ".join");
    await a.reload();
    await a.waitForFunction(() => window.sandtable?.store.joined);
    expect(await seen(a)).toBe(false);
  });

  await test.step("closed and opened again, the tab is known without a name, and one press leads back", async () => {
    const [context, name] = [a.context(), (await match(a)).players[0]];
    await a.close();
    const b = await open(browser, url(8191)); // somebody else, who started without a name as well
    await b.addInitScript(() => localStorage.setItem("sandtable.unnamed", "플레이어 1"));
    await b.goto("/");
    await expect(b.locator(".join-full")).toContainText(`${name}의 자리입니다`);
    await expect(b.locator('.faction[data-key="france"]')).toContainText("끊김");
    await b.locator('.faction[data-key="france"]').click();
    await b.getByRole("button", { name: "참가하기" }).click();
    await expect(b.locator(".join-message"), "the others want to know who it is").toHaveText("이름을 입력하세요.");
    await b.context().close();

    a = await context.newPage();
    await a.goto("/");
    await expect(a.locator('.faction[data-key="france"]')).toContainText("내 자리");
    await expect(a.locator(".join-full")).toBeHidden();
    await expect(a.getByLabel("이름"), "the name it was given is not that of the player").toHaveValue("");
    await expect(a.locator(".join-status")).toHaveText(/^하던 판이 있습니다 · /);
    await shot(a, "back");
    await a.getByRole("button", { name: "이어서 하기" }).click();
    await a.waitForFunction(() => window.sandtable?.store.joined);
    expect(await match(a)).toMatchObject({ phase: 2, players: [name], isHost: true });
  });

  await test.step("the match they left is there for whoever opens the address next", async () => {
    await a.getByRole("button", { name: "나가기" }).click();
    await expect(a.locator(".join-status")).toHaveText(/^하던 판이 있습니다 · 북아프리카 · /);
    await expect(a.locator(".join-ways")).toBeHidden();
    await expect(a.getByRole("button", { name: "이어서 하기" })).toBeEnabled();
  });

  await test.step("another browser, which had that nation in an earlier match, does not take it for its own", async () => {
    const b = await open(browser, url(8191));
    await b.addInitScript(() => localStorage.setItem("sandtable.seat", JSON.stringify(["0".repeat(32), "france"])));
    await b.goto("/");
    await expect(b.locator('.faction[data-key="france"]')).toContainText("비어 있음");
    await expect(b.getByRole("button", { name: "참가하기" })).toBeVisible();
    await b.getByRole("button", { name: "그만두고 처음으로" }).click();
    await expect(b.locator(".confirm p")).toContainText("다른 사람이 하던 판일 수 있습니다. 그만두면 그 사람도 이어서 할 수 없습니다.");
    await shot(b, "give-up-others");
    await b.context().close();
  });

  await test.step("they may give it up, and are back at the start", async () => {
    await a.getByRole("button", { name: "그만두고 처음으로" }).click();
    await expect(a.locator(".confirm p")).toHaveText("지금 판은 여기서 그만두고 이어서 할 수 없습니다.");
    await shot(a, "give-up");
    await a.getByRole("button", { name: "그대로 둡니다" }).click();
    await expect(a.locator(".join-status")).toHaveText(/^하던 판이 있습니다 · /);
    await a.getByRole("button", { name: "그만두고 처음으로" }).click();
    await a.locator(".confirm").getByRole("button", { name: "그만두고 처음으로" }).click();
    await expect(a.locator(".join-way").first()).toBeFocused({ timeout: 10_000 });
    await expect(a.locator(".join-status")).toHaveText("북아프리카 · 나라 2곳");
    await a.reload();
    await expect(a.locator(".join-way").first(), "no seat is left behind").toBeVisible();
    await a.getByRole("button", { name: "튜토리얼" }).click();
    await a.locator('.faction[data-key="italy"]').click();
    await a.getByRole("button", { name: "시작", exact: true }).click();
    await a.waitForFunction(() => window.sandtable?.store.joined && window.sandtable.store.status!.phase === 2);
  });
  await a.context().close();
});

test("the tutorial is a match with the guide on, also for one who has been through it", async ({ browser }) => {
  const a = await open(browser, url(8190));
  await a.addInitScript(() => localStorage.setItem("sandtable.guide", "off"));
  await a.goto("/");
  await a.getByRole("button", { name: "튜토리얼" }).click();
  await expect(a.getByLabel("이름"), "no name is asked for").toBeHidden();
  await expect(a.locator(".join-options")).toBeHidden();
  await shot(a, "tutorial");
  await expect(a.locator(".join-status"), "whatever map the server was started with").toHaveText("북아프리카 · 나라 2곳");
  await a.locator('.faction[data-key="france"]').click();
  await a.getByRole("button", { name: "시작", exact: true }).click();
  await a.waitForFunction(() => window.sandtable?.store.joined && window.sandtable.store.status!.phase === 2);
  await expect(a.locator(".guide")).toBeVisible();
  // The server was started with the computer off: in the tutorial it always plays.
  expect(await match(a)).toMatchObject({ opponents: 1, limit: 0, map: "north-africa" });
  await test.step("and a match of their own is on the map the server was started with again", async () => {
    await a.getByRole("button", { name: "나가기" }).click();
    await a.getByRole("button", { name: "그만두고 처음으로" }).click();
    await a.locator(".confirm").getByRole("button", { name: "그만두고 처음으로" }).click();
    await expect(a.locator(".join-status")).toHaveText("대칭 지도 · 나라 2곳");
  });
  await a.context().close();
});

test("what is picked beside the nations is that of the match", async ({ browser }) => {
  const a = await open(browser, url(8193));
  await a.goto("/");
  await a.getByRole("button", { name: "커스텀 플레이" }).click();
  await a.getByLabel("이름").fill("민수");
  await a.getByLabel("빈 나라는").uncheck();
  await a.locator(".limit-choices button", { hasText: "20분" }).click();
  await a.locator('.faction[data-key="fuzaldhas"]').click();
  await a.getByRole("button", { name: "친구 기다리기" }).click();
  await expect(a.locator(".lobby")).toBeVisible();
  await expect(a.locator(".lobby").getByLabel("빈 나라는")).not.toBeChecked();
  await expect(a.locator(".lobby .limit-choices .active")).toHaveText("20분");
  expect(await match(a)).toMatchObject({ phase: 1, players: ["민수"], limit: 2400 });
  await a.context().close();
});

test("friends meet in the lobby, also one who was about to play alone", async ({ browser }) => {
  const home = url(8192);
  const [a, b, c, d] = [await open(browser, home), await open(browser, home), await open(browser, home), await open(browser, home)];
  const sizes = [[1366, 768], [1280, 720], [1024, 600], [800, 500]] as const;

  await test.step("with ten nations the button is in view, whatever the window", async () => {
    await c.goto("/");
    await expect(c.getByRole("button", { name: "튜토리얼" }), "it has its own map").toBeEnabled();
    await c.getByRole("button", { name: "커스텀 플레이" }).click();
    await expect(c.getByLabel("첫 판 따라 하기")).toBeHidden();
    for (const [width, height] of sizes) {
      await c.setViewportSize({ width, height });
      // Before any click: that would scroll to it.
      for (const name of ["시작", "친구 기다리기"]) {
        await expect(c.getByRole("button", { name, exact: true })).toBeInViewport({ ratio: 1 });
        await c.getByRole("button", { name, exact: true }).click({ trial: true, timeout: 5000 });
      }
    }
    await c.locator(".limit-choices button", { hasText: "10분" }).click();
    await c.locator('.faction[data-key="italy"]').click();
    await shot(c, "alone");
  });
  // C hears nothing of what happens from here on, as if it happened just before the last press.
  const stale = await (await c.request.get("/api/match?id=default")).text();
  await c.route("**/api/match*", (route) => route.fulfill({ contentType: "application/json", body: stale }));

  await d.goto("/");
  await d.getByRole("button", { name: "커스텀 플레이" }).click();
  await d.locator(".limit-choices button", { hasText: "30분" }).click();
  await d.locator('.faction[data-key="germany"]').click();

  await join(a, "민수", "germany");
  await test.step("one who was picking is told what becomes of it", async () => {
    await expect(d.locator(".join-message")).toHaveText("민수가 먼저 판을 열었습니다. 제한 시간과 빈 나라는 그 판의 것을 따릅니다. 고르던 나라에는 민수가 들어갔습니다. 다른 나라를 고르세요.");
    await expect(d.locator(".join-status")).toHaveText("민수가 연 판 · 유럽 · 기다리는 중");
    await shot(d, "first");
    await d.context().close();
  });
  await test.step("the host is told what to send", async () => {
    await expect(a.locator(".invite")).toContainText("이 컴퓨터에서만 열립니다. 친구에게는 터널로 낸 주소를 보내세요.");
    await expect(a.locator(".invite a")).toHaveAttribute("href", /play-with-friends\.md#2-/);
    for (const [width, height] of sizes) {
      await a.setViewportSize({ width, height });
      await expect(a.locator(".lobby button.primary")).toBeInViewport({ ratio: 1 });
      await expect(a.locator(".invite a")).toBeInViewport({ ratio: 1 });
      await a.locator(".lobby button.primary").click({ trial: true, timeout: 5000 });
      await shot(a, `lobby-${width}`);
    }
  });

  await test.step("a friend has only one way to go", async () => {
    await b.goto("/");
    await expect(b.locator(".join-about")).toHaveText(ABOUT);
    await expect(b.locator(".join-status")).toHaveText("민수가 연 판 · 유럽 · 기다리는 중");
    await expect(b.locator(".join-ways")).toBeHidden();
    await expect(b.getByRole("button", { name: "처음으로" })).toBeHidden();
    await shot(b, "friend");
    await b.getByLabel("이름").fill("영희");
    await b.locator('.faction[data-key="france"]').click();
    await b.getByRole("button", { name: "참가하기" }).click();
    await expect(b.locator(".lobby")).toBeVisible();
    await expect(b.locator(".invite"), "for the host only").toBeHidden();
  });

  await c.getByRole("button", { name: "시작", exact: true }).click();
  await expect(c.locator(".lobby")).toBeVisible();
  await expect(a.locator(".lobby-players li:not(.opponent, .free)")).toHaveCount(3);
  await c.waitForTimeout(500); // for what it would have asked for to come back refused
  expect(await match(c)).toMatchObject({ phase: 1, limit: 0, isHost: false });
  await expect(c.locator(".toast")).toHaveText(["민수가 먼저 판을 열었습니다. 제한 시간과 빈 나라는 그 판의 것을 따릅니다."]);

  await Promise.all([a, b, c].map((page) => page.context().close()));
});

test("the address of a house is said to work there only, and is copied by hand where the browser refuses", async ({ browser }) => {
  const { port } = new URL(url(8193));
  const home = await browser.browserType().launch({ args: ["--host-resolver-rules=MAP 192.168.0.7 127.0.0.1"] });
  const a = await home.newPage();
  await a.addInitScript(() => (document.execCommand = () => false));
  await a.goto(`http://192.168.0.7:${port}/`);
  await a.getByRole("button", { name: "커스텀 플레이" }).click();
  await a.getByLabel("이름").fill("민수");
  await a.locator('.faction[data-key="fuzaldhas"]').click();
  await a.getByRole("button", { name: "친구 기다리기" }).click();
  await expect(a.locator(".invite input")).toHaveValue(`http://192.168.0.7:${port}/`);
  await expect(a.locator(".invite p")).toContainText("같은 공유기에 있는 사람만 열 수 있습니다.");
  await a.locator(".invite button").click();
  await expect(a.locator(".invite button")).toHaveText("직접 복사하세요");
  await shot(a, "house");
  await home.close();
});
