// What the player is told of the sea while the match runs, on the map of Europe as Great Britain: an enemy that shows off
// the coast, and supplies that are sunk day after day in one notice. Nobody else plays, so what the server would tell
// of is put into the view of the page.

import { expect, type Page, test } from "@playwright/test";
import { fitted, join, pause, redrawn } from "./army-match";
import { url } from "./ports";
import { rejoin } from "./two-browsers";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8151), viewport: { width: 1280, height: 800 } });

const ticks = async (page: Page, n: number) => {
  const now = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, now + n);
};
/** How far a province is from the middle of the map, in pixels. */
const offCentre = (page: Page, id: number) => page.evaluate((id) => {
  const { x, y } = window.sandtable.screenOf(id)!;
  const map = document.querySelector("canvas.map")!.getBoundingClientRect();
  return Math.hypot(x - map.left - map.width / 2, y - map.top - map.height / 2);
}, id);
const toast = (page: Page, text: string) => page.locator(".toast:not(.gone):not(.leaving)", { hasText: text });
const line = (page: Page, text: string) => page.locator(".notice-log li", { hasText: text });

test("what happens at sea is one notice each, and leads there while the match runs", async ({ page }) => {
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  // How long a notice stays is not looked at here, and a busy machine may take longer to get to it.
  const { sea, name } = await page.evaluate(() => {
    const { toasts, store } = window.sandtable as unknown as {
      toasts: { show(text: string, kind?: string, ms?: number, ...rest: unknown[]): unknown };
      store: typeof window.sandtable.store;
    };
    const show = toasts.show.bind(toasts);
    toasts.show = (text, kind, _ms, ...rest) => show(text, kind, 600_000, ...rest);
    const dover = store.static!.provinces.find((p) => p.name === "도버")!.id;
    const sea = store.static!.lanes[dover].find((p) => store.static!.isSea(p) && store.static!.lanes[p].some((q) => store.static!.isSea(q)))!;
    return { sea, name: "가까운 바다에 보입니다" };
  });

  /** Puts divisions of France on the water there. */
  const show = (n: number, first: number) => page.evaluate(([sea, n, first]) => {
    const { store } = window.sandtable;
    const faction = store.static!.factions.find((f) => f.key === "france")!.id;
    const like = store.divisions.find((d) => d.own && !store.isShip(d))!;
    for (let i = 0; i < n; i++) store.divisions.push({ ...like, id: first + i, own: false, faction, province: sea, path: [], waypoints: [], army: 0, post: -1 });
  }, [sea, n, first] as const);

  await test.step("an enemy off the coast, once however many come and however long they stay", async () => {
    await show(1, 900_001);
    await expect(toast(page, name)).toHaveText(/사단 1개가/);
    await show(7, 900_002);
    await expect(toast(page, name)).toHaveText(/사단 8개가/);
    await ticks(page, 30);
    await expect(toast(page, name)).toHaveCount(1);
  });

  await test.step("the pointer on it holds what it says, and a click goes to that sea", async () => {
    const box = (await toast(page, name).boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await show(4, 900_010);
    await expect(line(page, name)).toHaveText(/사단 12개가/); // told by now
    await expect(toast(page, name)).toHaveText(/사단 8개가/);
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await expect(toast(page, name)).toHaveCount(0);
    expect(await offCentre(page, sea)).toBeLessThan(5);
    await page.mouse.move(5, 400);
  });

  await test.step("supplies sunk day after day are one notice and one line, that say what it has come to", async () => {
    await page.evaluate((sea) => {
      const { store } = window.sandtable;
      store.lostIn = () => new Map([[sea, 10]]);
    }, sea);
    // Told late on a busy machine it may be of more than one day already.
    await expect(toast(page, "바다에서 잃은 보급")).toHaveCount(1);
    await expect(toast(page, "바다에서 잃은 보급")).toHaveText(/^바다에서 잃은 보급 ([4-9]|\d\d+)일째/);
    await expect(toast(page, "바다에서 잃은 보급")).not.toContainText("적이 보이지"); // that is in the list
    expect((await toast(page, "바다에서 잃은 보급").boundingBox())!.height).toBeLessThan(45); // one line
    await page.locator(".log-button").click();
    await expect(line(page, "바다에서 잃은 보급")).toHaveCount(1);
    await expect(line(page, "가까운 바다에 보입니다")).toHaveCount(1);
    // While it is read what is written in it changes, and the line stays.
    const text = await line(page, "바다에서 잃은 보급").textContent();
    const at = (await line(page, "바다에서 잃은 보급").boundingBox())!;
    await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
    await page.mouse.down();
    await expect(line(page, "바다에서 잃은 보급")).not.toHaveText(text!);
    await page.evaluate(() => window.sandtable.cam.pan(300, 0));
    await page.mouse.up();
    await expect.poll(() => offCentre(page, sea)).toBeLessThan(5);
    await page.screenshot({ path: "test-results/screens/navy-news.png" });
    // No more of them: told anew every few days, they would push out what the steps below look at.
    await page.evaluate(() => { delete (window.sandtable.store as { lostIn?: unknown }).lostIn; });
  });

  await test.step("a fleet that beats an enemy says so, and one that is sent away what it leaves to itself", async () => {
    const said = toast(page, "물리쳤습니다");
    const [london, far] = await page.evaluate(() => {
      const { store } = window.sandtable;
      const st = store.static!;
      const id = (name: string) => st.provinces.find((p) => p.name === name)!.id;
      const ship = store.division(store.fleets.find((f) => f.number === 4)!.ships[0])!;
      store.divisions.push({ ...ship, id: 900_100, own: false, faction: st.factions.find((f) => f.key === "france")!.id });
      return [id("런던"), st.lanes[id("글래스고")].find((p) => st.isSea(p) && st.lanes[p].some((q) => st.isSea(q)))!];
    });
    await ticks(page, 2);
    await expect(said).toHaveCount(0);
    await page.evaluate(() => { window.sandtable.store.division(900_100)!.retreating = true; });
    await expect(said).toHaveText(/^프랑스 군함 1척을 .*앞바다에서 물리쳤습니다/);
    await page.locator(".log-button").click(); // closed
    await page.keyboard.press("Shift+Digit4");
    await expect(page.locator(".army.fleet.selected, .army.fleet[aria-pressed=true]")).toHaveCount(1);
    await fitted(page);
    await redrawn(page);
    const bare = toast(page, "지킬 성한 내 군함이 없습니다");
    await expect(bare).toHaveCount(0);
    // Close enough that the click is on that sea: from far a cell is a few pixels, and the land beside it takes the click.
    await page.evaluate((far) => {
      const g = window.sandtable;
      const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
      g.cam.zoomAt({ x: 0, y: 0 }, 60 / (g.geometry!.typical * g.cam.scale));
      const s = g.cam.toScreen(g.geometry!.sites[far]);
      g.cam.pan(width / 2 - s.x, height / 3 - s.y); // above the notices
      g.requestDraw();
    }, far);
    await redrawn(page);
    const at = (await page.evaluate((far) => window.sandtable.screenOf(far), far))!;
    await page.mouse.click(at.x, at.y, { button: "right" });
    await expect(bare).toHaveText(/^런던 앞바다를 지킬/);
    // And who is there to meet a landing.
    const guards = await page.evaluate((id) => window.sandtable.store.divisionsIn(id).filter((d) => d.own && !d.retreating).length, london);
    await expect(bare).toContainText(guards ? `런던에 사단 ${guards}개가 있습니다` : "런던에는 사단도 없습니다 · 군단에 전선(F)을 맡기세요");
    await page.screenshot({ path: "test-results/screens/navy-bare.png" });
    // The map takes the click and hands it on.
    await expect(bare).toHaveClass(/link/);
    const box = (await bare.boundingBox())!;
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await expect.poll(() => offCentre(page, london)).toBeLessThan(5);
    await ticks(page, 30);
    await expect(line(page, "지킬 성한 내 군함이 없습니다")).toHaveCount(1);
  });

  /** These cities go to France, for as long as this page looks. */
  const fall = (...names: string[]) => page.evaluate((names) => {
    const { store } = window.sandtable;
    const st = store.static!;
    const france = st.factions.find((f) => f.key === "france")!.id;
    for (const name of names) {
      const p = st.provinces.find((p) => p.name === name)!.id;
      store.provinces[p] = { ...store.provinces[p], controller: france, own: undefined };
    }
  }, names);
  const great = page.locator(".toast.great:not(.gone):not(.leaving)");
  const click = async (box: { x: number; y: number; width: number; height: number }) =>
    page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);

  await test.step("the capital that falls stands out, and the small ones do not push it out", async () => {
    await page.mouse.move(5, 400); // on none of them, which it would hold
    await fall("런던", "리즈");
    await expect(great).toHaveText("런던의 생산 시설·보급 허브 빼앗김");
    // In the list: what the running match tells by itself, as of factories that stop, may have pushed the small one out by now.
    await expect(line(page, "리즈의 생산 시설·보급 허브 빼앗김")).not.toHaveClass(/great/);
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { announce(text: string, kind: string, ms: number): void };
      for (let i = 1; i <= 130; i++) g.announce(`작은 소식 ${i}`, "info", 600_000);
    });
    await expect(great).toHaveCount(1);
    await expect(page.locator(".toast:not(.gone)")).toHaveCount(3);
    await page.screenshot({ path: "test-results/screens/great-1.png" });
    await expect(line(page, "리즈의")).toHaveCount(0); // so many came since
    await expect(line(page, "런던의 생산 시설")).toHaveClass(/great/);
  });

  await test.step("a nation on its way to surrender is told so twice, and the notice opens what is left of all", async () => {
    await expect(toast(page, "보다 적어지면 항복")).toHaveCount(0);
    await fall("버밍엄", "맨체스터");
    await expect(toast(page, "생산 시설이 처음의 39%로 줄었습니다 · 20%보다 적어지면 항복(앞으로 9레벨)")).toHaveClass(/great/);
    await expect(toast(page, "곧 항복하게 됩니다")).toHaveCount(0);
    await fall("글래스고");
    await expect(toast(page, "곧 항복하게 됩니다")).toHaveClass(/link/);
    await page.screenshot({ path: "test-results/screens/great-2.png" });
    await expect(page.locator(".nations")).toBeHidden();
    await click((await toast(page, "곧 항복하게 됩니다").boundingBox())!);
    await expect(page.locator(".nations")).toBeVisible();
    await ticks(page, 20);
    await expect(line(page, "보다 적어지면 항복")).toHaveCount(2);
    await page.locator(".nations-close").click();
  });

  await test.step("a great one that went by unread marks the button, and the list opens at it", async () => {
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { announce(text: string, kind: string, ms: number): void };
      for (let i = 1; i <= 4; i++) g.announce(`큰 소식 ${i}`, "great", 600_000);
      for (let i = 1; i <= 40; i++) g.announce(`또 작은 소식 ${i}`, "info", 600_000);
    });
    await expect(page.locator(".log-button .badge")).toHaveClass(/great/);
    await page.locator(".log-button").click();
    await expect(line(page, "런던의 생산 시설")).toBeInViewport(); // the first of those that went
    await expect(line(page, "또 작은 소식 40")).not.toBeInViewport();
    await page.screenshot({ path: "test-results/screens/great-3.png" });
    await page.locator(".log-button").click();
    await expect(page.locator(".log-button .badge")).toBeHidden();
  });

  await test.step("the same ship beaten again and again is one line", async () => {
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { seaNews: unknown[]; tell(news: unknown[]): void; store: typeof window.sandtable.store };
      const ship = g.store.division(g.store.fleets[0].ships[0])!;
      const beaten = () => {
        g.seaNews.push({
          kind: "routed", ships: [ship.id], name: ship.name, province: ship.province, foe: { nation: "이탈리아", count: 1, others: false },
          how: "out", to: ship.province, watched: "all", port: false,
        });
        g.tell([]);
      };
      beaten();
      return new Promise<void>((done) => {
        setTimeout(beaten, 700);
        setTimeout(() => { beaten(); done(); }, 1400);
      });
    });
    await expect(line(page, "3번째")).toHaveCount(1);
    await expect(line(page, "에 져서")).toHaveCount(1);
    await expect(line(page, "3번째")).toHaveText(/에 져서 .*물러납니다.* · 3번째/);
  });

  await test.step("a fleet that is worn out again and again is one line too, and leads to the fleet", async () => {
    await page.evaluate(() => {
      const g = window.sandtable as unknown as { fleetWatch: { observe(store: unknown): unknown[] }; tellWatches(): void; store: typeof window.sandtable.store };
      const { number, ships } = g.store.fleets[0];
      const sea = g.store.division(ships[0])!.province;
      const watch = g.fleetWatch;
      g.fleetWatch = { observe: () => [{ text: `${number}함대가 지쳐서 지키기를 멈췄습니다`, kind: "spent", fleet: number, sea }] };
      g.tellWatches();
      g.tellWatches();
      g.fleetWatch = watch;
    });
    await expect(line(page, "지키기를 멈췄습니다")).toHaveCount(1);
    await expect(line(page, "지키기를 멈췄습니다")).toHaveText(/ · 2번째/);
    await expect(toast(page, "지키기를 멈췄습니다")).toHaveCount(1);
    await expect(toast(page, "지키기를 멈췄습니다")).toHaveClass(/link/); // not as it comes up
    await click((await toast(page, "지키기를 멈췄습니다").boundingBox())!);
    await expect(page.locator(".army.fleet.selected, .army.fleet.picked")).toHaveCount(1);
    await page.keyboard.press("Escape");
  });

  const londons = (kind = "") => page.locator(`.notice-log li${kind}`, { hasText: "런던의 생산 시설·보급 허브 빼앗김" });

  await test.step("joined again in the same match, a city that falls once more is not a great loss once more", async () => {
    // Its own again with the view of the server. The first time was long ago: this one is great.
    await rejoin(page);
    await ticks(page, 2);
    await fall("런던");
    await expect(londons(".great")).toHaveCount(2);
    await rejoin(page);
    await ticks(page, 2);
    await fall("런던");
    await expect(londons()).toHaveCount(3);
    await expect(londons(".great")).toHaveCount(2);
  });

  await pause(page);
});
