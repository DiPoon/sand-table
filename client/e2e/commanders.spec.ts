// The stance of a corps is that of its commander (docs/operations.md section 6): the list tells what each kind gives and who is
// free, whoever sits elsewhere is taken from there, and it is the same after a reload and in another browser.

import { expect, type Page, test } from "@playwright/test";
import { advance, join, pause, settled, shot } from "./army-match";
import { url } from "./ports";
import { elsewhere } from "./two-browsers";

test.use({ baseURL: url(8172), viewport: { width: 1440, height: 860 } });

const list = (page: Page) => page.getByLabel("군단장", { exact: true });
const chosen = (page: Page) => list(page).locator("option:checked");
const kinds = (page: Page) => list(page).locator("optgroup").evaluateAll((all) => all.map((g) => (g as HTMLOptGroupElement).label));
const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const seats = (page: Page) => page.evaluate(() => window.sandtable.store.corps().map((c) => window.sandtable.store.static!.commander(c.commander)?.key ?? ""));

test("a corps fights the way of its commander, and there are three of each kind", async ({ browser, page }) => {
  page.setDefaultTimeout(20_000);
  await join(page, "alice", "germany");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(page);
  const corps = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
  expect(corps.length).toBeGreaterThan(3);
  const nobody = "군단장 없음 · 균형";

  await test.step("the list tells what each kind gives, and there is no other list of stances", async () => {
    await card(page, corps[0]).click();
    await expect(card(page, corps[0]).locator(".army-commander")).toHaveText(nobody);
    await expect(chosen(page)).toHaveText(nobody);
    expect(await kinds(page)).toEqual(["신중 · 3명 중 3명 남음", "균형 · 3명 중 3명 남음", "공격적 · 3명 중 3명 남음"]);
    await expect(list(page).locator("option.gives")).toHaveText([
      "조직력 90% · 병력 75%부터 공격에 나섬", "방어 +5% · 지역 점령에서 접경 칸마다 사단 하나를 남김",
      "조직력 65% · 병력 45%부터 공격에 나섬", "공격 +3% · 방어 +2.5% · 지역 점령에 사단 절반을 내보냄",
      "조직력 30% · 병력 15%부터 공격에 나섬", "공격 +6% · 지역 점령에 사단을 모두 내보냄",
    ]);
    expect(await list(page).locator("option.gives").evaluateAll((all) => all.every((o) => (o as HTMLOptionElement).disabled))).toBe(true);
    await expect(list(page).locator("option.shared")).toHaveText("공격과 방어는 사단이 20개를 넘으면 줄어듦");
    await expect(page.getByLabel("성향")).toHaveCount(0);
    await shot(page, "commanders");
  });

  await test.step("with two corps picked it says whose commander it is, and only that corps gets one", async () => {
    const of = (id: number) => page.evaluate((id) => `${window.sandtable.store.army(id)!.name} 군단장`, id);
    await expect(page.locator(".commander-of")).toHaveText(await of(corps[0]));
    await card(page, corps[1]).click({ modifiers: ["Control"] });
    await expect(page.locator(".commander-of")).toHaveText(await of(corps[1]));
    await list(page).selectOption({ label: "공격적인 멧돼지" });
    await expect(card(page, corps[1]).locator(".army-commander")).toHaveText("공격적인 멧돼지");
    await expect(card(page, corps[0]).locator(".army-commander")).toHaveText(nobody);
    await list(page).selectOption({ label: nobody });
  });

  await test.step("once all of a kind have a corps it says so, and one of them is taken from his", async () => {
    for (const [i, name] of ["신중한 부엉이", "신중한 두루미", "신중한 고슴도치"].entries()) {
      await card(page, corps[i]).click();
      await list(page).selectOption({ label: name });
      await expect(card(page, corps[i]).locator(".army-commander")).toHaveText(name);
    }
    await card(page, corps[3]).click();
    expect((await kinds(page))[0]).toBe("신중 · 3명 모두 앉아 있음");
    const first = (await page.evaluate((id) => window.sandtable.store.army(id)!.name, corps[0]));
    await list(page).selectOption({ label: `신중한 부엉이 · ${first}에서 데려오기` });
    await expect(chosen(page)).toHaveText("신중한 부엉이");
    await expect(card(page, corps[3]).locator(".army-commander")).toHaveText("신중한 부엉이");
    await expect(card(page, corps[0]).locator(".army-commander")).toHaveText(nobody);
    await advance(page);
    expect((await seats(page)).slice(0, 4)).toEqual(["", "careful_2", "careful_3", "careful_1"]);
  });

  await test.step("a reload and another browser find the same", async () => {
    const before = await seats(page);
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await settled(page);
    expect(await seats(page)).toEqual(before);
    await elsewhere(page, browser, async (other) => {
      await settled(other);
      expect(await seats(other)).toEqual(before);
      await card(other, corps[3]).click();
      await expect(chosen(other)).toHaveText("신중한 부엉이");
    }, `${url(8172)}/`);
  });
});
