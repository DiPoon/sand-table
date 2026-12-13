// Shared controls for the two fresh generated matches. Only read game state
// from the page. All orders go through the same controls as a player's.
import { expect, type Page } from "@playwright/test";
import type { Game } from "../src/ui/game";

declare global {
  interface Window {
    sandtable: Game;
  }
}

async function join(page: Page, name: string, faction: string) {
  await page.goto("/");
  await page.getByLabel("이름").fill(name);
  await page.locator(`.faction[data-key="${faction}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => window.sandtable?.store.joined);
}

export async function settled(page: Page) {
  await page.waitForFunction(() => {
    const { store, drawn } = window.sandtable;
    return store.status?.paused && store.tick === store.status.tick && drawn;
  });
}

export async function pause(page: Page) {
  await page.getByRole("button", { name: "일시정지", exact: true }).click();
  await settled(page);
}

export async function resume(page: Page) {
  await page.getByRole("button", { name: "재개", exact: true }).click();
  await expect(page.locator(".pause")).toHaveAttribute("data-paused", "false");
}

export async function startMatch(page: Page) {
  const other = await page.context().newPage();
  await join(page, "alice", "bragiatum");
  await join(other, "bob", "zekrildsta");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(other);
  await page.locator(".speed", { hasText: "5" }).click();
  await expect(other.locator(".speed.active")).toHaveText("5");

  // These two towns held by the 2nd Army border an undefended stretch
  // of plains. Voustuwick leads to Teroundal, one step deeper inland.
  await page.locator('.army[data-army="2"]').click();
  const cells = await page.evaluate(() => {
    const st = window.sandtable.store.static!;
    const id = (key: string) => st.provinces.find((p) => p.key === key)!.id;
    return {
      north: id("p0002"), south: id("p0003"), rear: id("p0006"),
      first: id("p0015"), second: id("p0032"), west: id("p0024"), east: id("p0051"),
    };
  });
  // Centre the sector before drawing so that the panel cannot cover a destination.
  const { x, y } = await site(page, cells.south);
  const box = (await page.locator("canvas.map").boundingBox())!;
  await page.mouse.move(x, y);
  await page.mouse.down({ button: "middle" });
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.up({ button: "middle" });
  const scale = await page.evaluate(() => window.sandtable.cam.scale);
  await page.mouse.wheel(0, -1000);
  await page.waitForFunction((s) => window.sandtable.cam.scale > s && window.sandtable.drawn, scale);
  return { other, ...cells };
}

async function site(page: Page, id: number) {
  return page.evaluate((id) => {
    const g = window.sandtable;
    const point = g.screenOf(id)!;
    if (!(document.elementFromPoint(point.x, point.y) instanceof HTMLCanvasElement)) {
      throw new Error(`Province ${id} is obscured or outside the map`);
    }
    return point;
  }, id);
}

export async function pointAt(page: Page, id: number) {
  const p = await site(page, id);
  await page.mouse.move(p.x, p.y);
}

export async function clickCell(page: Page, id: number, button: "left" | "right" = "left") {
  const p = await site(page, id);
  await page.mouse.click(p.x, p.y, { button });
}

/** Leave the pointer down so tests can inspect or cancel the preview. */
export async function stroke(page: Page, start: number, ...rest: number[]) {
  await pointAt(page, start);
  await page.mouse.down();
  for (const p of rest) await pointAt(page, p);
}

export function planned(page: Page) {
  return page.evaluate(() => window.sandtable.ordersOf(2)!);
}

export function applied(page: Page) {
  return page.evaluate(() => window.sandtable.store.army(2)!);
}

export async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/ops-${name}.png` });
}
