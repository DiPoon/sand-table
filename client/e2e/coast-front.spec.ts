// A front of the own land guards its ports and its coast (docs/operations.md section 5.2), on the map of Europe as Great
// Britain: what the tool says before a click on our land, on the sea and on the land of another, and where a corps goes.

import { expect, type Page, test } from "@playwright/test";
import { applied, clickCell, focus, join, pause, pointAt, redrawn, run, settled } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8156), viewport: { width: 1280, height: 800 } });

const shot = async (page: Page, name: string) => {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/coast-${name}.png` });
};

test("a click on our own island guards its ports, then its coast", async ({ page }) => {
  test.setTimeout(240_000);
  await join(page, "alice", "britain");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);

  const { inland, sea, paris, corps } = await page.evaluate(() => {
    const { store } = window.sandtable;
    const st = store.static!;
    const london = st.provinces.find((p) => p.name === "런던")!.id;
    // The first corps that is on the island, all of it.
    const island = new Set([london]);
    for (const p of island) for (const q of st.neighbours[p]) if (store.provinces[q].controller === store.factionId) island.add(q);
    const corps = store.corps().find((a) => {
      const troops = store.divisions.filter((d) => d.own && d.army === a.id);
      return troops.length > 3 && troops.every((d) => island.has(d.province));
    })!;
    const shore = [...island].filter((p) => st.lanes[p].length);
    return {
      inland: london, corps: corps.id, paris: st.provinces.find((p) => p.name === "파리")!.id,
      sea: shore.flatMap((p) => st.lanes[p]).find((p) => !store.divisionsIn(p).length)!,
    };
  });
  const hint = page.locator(".hint");

  await test.step("the hint says what each of the three clicks takes on", async () => {
    await page.locator(`.army[data-army="${corps}"]`).click();
    await page.keyboard.press("f");
    await focus(page, inland);
    await pointAt(page, inland);
    await expect(hint).toContainText(/해안 전선 · 값진 항구 \d+곳, 나머지 해안 \d+칸/);
    // The ports by name, and how far the divisions go: not all of that coast.
    await expect(hint).toContainText(/항구는 .*런던.* · 사단 \d+개로 항구 \d+곳과 해안 \d+칸쯤/);
    await shot(page, "preview-land");
    await focus(page, sea);
    await pointAt(page, sea);
    await expect(hint).toContainText(/해안 전선 · 값진 항구 \d+곳, 나머지 해안 \d+칸/);
    await focus(page, paris);
    await pointAt(page, paris);
    await expect(hint).toContainText("해안을 지키려면 내 땅을 클릭하세요");
  });

  await test.step("the corps goes to the ports, the most worth first", async () => {
    await focus(page, inland);
    await clickCell(page, inland);
    const { queue, due } = await applied(page, corps);
    expect(queue[0]).toMatchObject({ everyone: true, borders: [] });
    expect(queue[0].ports.length).toBeGreaterThan(2);
    expect(due).toEqual(queue[0].ports);
    await page.locator(".attack").click();
    await run(page, 2);
    await expect(page.locator(".task-status")).toContainText(/비어 있는 항구: \S+/);
    await run(page, 200);
    const manned = await page.evaluate(({ corps, ports }) => {
      const { store } = window.sandtable;
      const at = new Set(store.divisions.filter((d) => d.own && d.army === corps).map((d) => d.province));
      return ports.map((p) => at.has(p));
    }, { corps, ports: queue[0].ports });
    const troops = await page.evaluate((corps) => window.sandtable.store.divisions.filter((d) => d.own && d.army === corps).length, corps);
    expect(manned.filter(Boolean)).toHaveLength(Math.min(troops, manned.length));
    expect(manned.slice(0, troops).every(Boolean)).toBe(true);
    await expect(page.locator(".task-status")).toContainText(/항구에 모두 배치 · 그 밖의 해안 [1-9]\d*\/\d+칸에 배치/);
    await expect(page.locator(".task-status")).not.toContainText("비어 있는 항구");
    await focus(page, inland);
    await shot(page, "held");
  });

  await test.step("the page says how many go to the shore that enemies are off", async () => {
    // Two enemies in the view of the page alone: the match is paused, and its next tick takes them away.
    const at = await page.evaluate((corps) => {
      const g = window.sandtable;
      const { store } = g;
      const st = store.static!;
      const troops = store.divisions.filter((d) => d.own && d.army === corps);
      const [port] = store.army(corps)!.queue[0].ports;
      const enemy = store.divisions.find((d) => !d.own && !store.isShip(d)) ?? { ...troops[0], own: false, faction: store.factionId === 1 ? 2 : 1, army: 0, post: -1 };
      for (const id of [900001, 900002]) store.divisions.push({ ...enemy, id, province: st.lanes[port][0], retreating: false });
      troops.find((d) => d.post !== port)!.post = port;
      g["updateArmies"]();
      return st.provinces[port].name;
    }, corps);
    await expect(page.locator(".summary-line, .task-status").filter({ hasText: `${at} 앞바다에 적 2 · 1개가 지킴 · 1개가 가는 중 · 1개 모자람` }).first()).toBeVisible();
    await expect(page.locator(`.army[data-army="${corps}"]`)).toContainText(`${at}에 1개 가는 중`);
    await shot(page, "alarm");
    await run(page, 1);
    await expect(page.locator(`.army[data-army="${corps}"]`)).not.toContainText("가는 중");
  });

  await test.step("an order behind the front says that its turn will not come", async () => {
    await page.keyboard.press("Escape");
    await page.locator(`.army[data-army="${corps}"]`).click();
    await page.keyboard.press("r");
    await focus(page, paris);
    await clickCell(page, paris);
    await expect(page.locator(".toast", { hasText: "이 명령은 시작하지 않습니다" })).toBeVisible();
  });
});
