// The end of a match in a room (issue #42): what the others see when the host opens the next one,
// and what one finds who comes to a match of others that is over. Screenshots go to
// test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { arrive, join, pause, resume } from "./army-match";
import { url } from "./ports";
import { rejoin } from "./two-browsers";

test.use({ baseURL: process.env.SANDTABLE_URL ?? url(8141), viewport: { width: 1280, height: 760 } });

const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/issue42-${name}.png` });
const surrender = async (page: Page) => {
  await page.locator(".surrender").click();
  await page.getByRole("button", { name: "항복합니다" }).click();
};

test("the result stays until it is closed, and a newcomer finds the lobby", async ({ context, browser }) => {
  const [a, b] = [await context.newPage(), await context.newPage()];
  await arrive(a);
  await expect(a.locator(".faction")).toHaveCount(2);
  const [azure, other] = await a.locator(".faction").evaluateAll((f) => f.map((e) => (e as HTMLElement).dataset.key!));
  await join(a, "alice", azure);
  await join(b, "bob", other);
  const start = () => a.locator(".lobby button.primary").click();

  await test.step("the host picks how long it lasts, and everybody sees it", async () => {
    const choice = (page: Page, name: string) => page.locator(".limit-choices button", { hasText: name });
    for (const page of [a, b]) {
      await expect(page.locator(".limit-choices button")).toHaveText(["10분", "20분", "30분", "없음"]);
      await expect(choice(page, "없음")).toHaveAttribute("aria-pressed", "true");
    }
    await expect(choice(b, "20분")).toBeDisabled();
    await choice(a, "20분").click();
    for (const page of [a, b]) {
      await expect(choice(page, "20분")).toHaveAttribute("aria-pressed", "true");
      await expect(page.locator(".lobby-limit")).toContainText("생산이 많은 쪽이 이깁니다");
      await expect(page.locator(".remaining")).toHaveText("남은 시간100일");
      await expect(page.locator(".score")).toBeVisible();
      await expect(page.locator(".speed.active")).toHaveText("2");
    }
    await shot(a, "time-limit");
    await shot(b, "time-limit-other");
    await choice(a, "없음").click();
    for (const page of [a, b]) {
      await expect(choice(page, "없음")).toHaveAttribute("aria-pressed", "true");
      await expect(page.locator(".remaining")).toBeHidden();
      await expect(page.locator(".score")).toBeHidden();
    }
  });

  await test.step("without a time limit the end says who is left, not that the time is up", async () => {
    await start();
    await expect(a.locator(".remaining")).toBeHidden();
    await surrender(b);
    await expect(a.locator(".result h2")).toHaveText("승리");
    await expect(b.locator(".result h2")).toHaveText("패배");
    for (const page of [a, b]) {
      await expect(page.locator(".remaining")).toContainText("끝남");
      await expect(page.locator(".remaining .value")).toHaveText(/만 남음$/);
      await expect(page.locator(".remaining")).not.toContainText("남은 시간");
    }
    await shot(a, "ended");
  });

  await test.step("the host goes on, and the card of the other stays through the lobby and the start", async () => {
    await a.locator(".result .primary").click();
    await expect(a.locator(".lobby")).toBeVisible();
    await expect(a.locator(".result")).toBeHidden();
    await expect(b.locator(".result .next-match")).toContainText("호스트가 새 판을 열었습니다");
    await expect(b.locator(".result h2")).toHaveText("패배");
    await expect(b.locator(".result table")).toBeVisible();
    await expect(b.locator(".lobby")).toBeHidden();
    await shot(b, "next-open");
    // In the lobby of the next match too.
    await a.locator(".limit-choices button", { hasText: "10분" }).click();
    await expect(b.locator(".remaining")).toHaveText("남은 시간50일");
    await start();
    await expect(b.locator(".result .next-match")).toContainText("새 판이 시작됐습니다");
    await expect(b.locator(".result h2")).toHaveText("패배");
    await b.getByRole("button", { name: "닫고 새 판으로" }).click();
    await expect(b.locator(".result")).toBeHidden();
    await expect(b.locator(".surrender")).toBeVisible();
  });

  await test.step("a match with a limit says that the time is running", async () => {
    await expect(a.locator(".remaining")).toContainText("남은 시간");
    await expect(a.locator(".toast", { hasText: "생산이 많은 쪽이 이깁니다" })).toBeVisible();
  });

  await test.step("a surrender in a paused match still waits after joining again, and after a reload", async () => {
    const waits = b.locator(".toast", { hasText: "멈춘 판이 다시 흐르면 적용됩니다" });
    await pause(a);
    await expect(b.locator(".surrender")).toBeEnabled();
    await surrender(b);
    await expect(waits).toBeVisible();
    await expect(waits).toHaveCount(0, { timeout: 15_000 }); // the next one is another
    for (const again of [() => rejoin(b), () => b.reload()]) {
      await again();
      await expect(waits).toBeVisible();
      await expect(b.locator(".surrender")).toBeDisabled();
    }
    await expect(b.locator(".result")).toBeHidden();
    await resume(a);
  });

  await test.step("a reload shows the own result again; one who was not there sees no result", async () => {
    await expect(b.locator(".result h2")).toHaveText("패배");
    // Both were in it, in two tabs of one browser.
    for (const [page, verdict] of [[a, "승리"], [b, "패배"]] as const) {
      await expect(page.locator(".result h2")).toHaveText(verdict);
      await page.reload();
      await expect(page.locator(".result h2")).toHaveText(verdict);
    }
    await b.locator(".leave").click();
    const stranger = await browser.newContext({ viewport: { width: 1280, height: 760 } });
    const c = await stranger.newPage();
    await join(c, "carol", other);
    await expect(c.locator(".lobby")).toContainText("끝난 판입니다");
    await expect(c.locator(".lobby")).toContainText("호스트가 새 판을 열면");
    await expect(c.locator(".result")).toBeHidden();
    await expect(c.locator(".remaining")).toHaveText("끝남");
    await shot(c, "stranger");
    // The host leaves as well: the newcomer opens the next match from there.
    await a.locator(".leave").click();
    await c.getByRole("button", { name: "새 판 열기" }).click();
    await expect(c.locator(".lobby")).not.toContainText("끝난 판입니다");
    await c.getByRole("button", { name: "시작", exact: true }).click();
    await expect(c.locator(".lobby")).toBeHidden();
    await expect(c.locator(".surrender")).toBeEnabled(); // nothing is left of the one before
    await stranger.close();
  });
});
