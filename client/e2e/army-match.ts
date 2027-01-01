// Shared controls for the two fresh generated matches. Only read game state
// from the page. All orders go through the same controls as a player's.
import { expect, type Page } from "@playwright/test";
import { MatchPhase } from "../src/gen/sandtable/v1/sandtable_pb";
import { ProductionKind } from "../src/gen/sandtable/v1/staff_pb";
import type { Game } from "../src/ui/game";

declare global {
  interface Window {
    sandtable: Game;
  }
}

/** Opens the address, and goes on to the name and the nations of a match of their own, if nobody has opened one. */
export async function arrive(page: Page, address = "/") {
  await page.goto(address);
  // Who comes first is asked what to play. To a match that somebody opened there is only one way.
  await expect(page.locator(".join-ways, .join-seats").filter({ visible: true })).toHaveCount(1);
  const custom = page.getByRole("button", { name: "커스텀 플레이" });
  if (await custom.isVisible()) await custom.click();
  await expect(page.locator(".faction").first()).toBeVisible();
}

/** The button that leads to the lobby, or into the match of others: the one who opens a match waits there for friends. */
export const seatButton = (page: Page) => page.getByRole("button", { name: /^(참가하기|친구 기다리기|이어서 하기)$/ });

/** Joins as one who knows the game (no guide, playwright.config.ts) and builds by hand: the production list is switched off. */
export async function join(page: Page, name: string, faction: string) {
  await arrive(page);
  await page.getByLabel("이름").fill(name);
  await page.locator(`.faction[data-key="${faction}"]`).click();
  await seatButton(page).click();
  await page.waitForFunction(() => window.sandtable?.store.joined);
  await listOff(page);
}

/**
 * Waits until the match has stopped for each player of an earlier test, whose page is closed. Only from then on is it this
 * page alone that pauses and resumes it.
 */
export async function alone(page: Page) {
  await page.waitForFunction(() => {
    const { status, factionId } = window.sandtable.store;
    return status!.players.every((p) => p.factionId === factionId || p.absence !== 0);
  });
}

/**
 * Switches the production list off, as each new match begins with it on: what a check does not order itself is not to happen.
 * The page takes no orders in the lobby, but by the first tick the list has ordered something. So this one goes past that.
 */
export async function listOff(page: Page) {
  // Nothing is built in a match that is over, and its staff takes no orders.
  if (await page.evaluate((ended) => window.sandtable.store.status!.phase === ended, MatchPhase.ENDED)) return;
  const fixed = [ProductionKind.FIGHTING, ProductionKind.RESTING, ProductionKind.MANUAL];
  await page.evaluate(({ fixed, phase }) => {
    const g = window.sandtable as unknown as { store: Game["store"]; sendList(list: object): void };
    const { store } = g;
    const { status } = store;
    const list = store.building.list();
    store.status = { ...status!, phase };
    g.sendList({ ...list, lines: list.lines.map(({ kind }) => ({ kind, on: fixed.includes(kind) })) });
    store.status = status;
  }, { fixed, phase: MatchPhase.RUNNING });
  await page.waitForFunction((fixed) => window.sandtable.store.production.list.lines.every((l) => l.on === fixed.includes(l.kind)), fixed);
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
  await page.locator(".pause", { hasText: "재개" }).click();
  await expect(page.locator(".pause")).toHaveAttribute("data-paused", "false");
}

/** After a reload the match goes on by itself, unless the reload took longer than the server waits for its only player. */
export async function goesOn(page: Page) {
  if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
}

export async function startMatch(page: Page) {
  const other = await page.context().newPage();
  await join(page, "alice", "starerkbom");
  await join(other, "bob", "sotirkvale");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  await settled(other);
  await page.locator(".speed", { hasText: "5" }).click();
  await expect(other.locator(".speed.active")).toHaveText("5");

  // The 2nd Army starts near Lewothsiark. Taking the three undefended
  // neighbours to its south cuts its last links to the rest of the enemy land.
  await page.locator('.army[data-army="2"]').click();
  // The tools of the corps take room from the map, which is fitted to what is left a frame later: until then all is elsewhere.
  await fitted(page);
  const cells = await page.evaluate(() => {
    const st = window.sandtable.store.static!;
    const id = (key: string) => st.provinces.find((p) => p.key === key)!.id;
    return {
      north: id("p0002"), south: id("p0003"), rear: id("p0006"),
      first: id("p0015"), pocket: id("p0024"), ring: [id("p0019"), id("p0051"), id("p0105")],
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

/** The orders with those the staff has not answered yet. */
export function planned(page: Page, id = 2) {
  return page.evaluate((id) => window.sandtable.ordersOf(id)!, id);
}

/** The plan of the staff, once it has answered everything. */
export async function applied(page: Page, id = 2) {
  await page.waitForFunction((id) => window.sandtable.store.army(id) === window.sandtable.ordersOf(id), id);
  return page.evaluate((id) => window.sandtable.store.army(id)!, id);
}

/**
 * Runs the match until the condition holds, or for `ticks` at the most, and pauses it. The page
 * looks at every tick itself and pauses at that one: from here to the button a busy machine lets
 * many more go by. `condition` and `caught` see the store as `s`, a province and a railway by
 * their keys as `at(key)` and `rail(key, key)`, and a division by its name as `named(name)`.
 * Returns whether it held, and what `caught` was then.
 */
export async function run(page: Page, ticks: number, condition = "false", caught = "null") {
  type Seen = { ok: boolean; caught: unknown };
  const stands = await page.evaluate(([ticks, condition, caught]) => {
    const { store: s, session } = window.sandtable;
    // Asked before the match can be paused from here: what stands still after that is not to be resumed.
    const { paused } = s.status!;
    const id = (key: string) => s.static!.provinces.findIndex((p) => p.key === key);
    const at = (key: string) => s.provinces[id(key)];
    const rail = (a: string, b: string) => s.rails.find((r) => r.a === id(a) && r.b === id(b));
    const named = (name: string) => s.divisions.find((d) => d.name === name);
    const [met, take] = [condition, caught].map((code) => {
      const ask = new Function("s", "at", "rail", "named", `return (${code});`);
      return () => ask(s, at, rail, named);
    });
    const last = s.tick + ticks;
    const seen = new Promise<Seen>((done) => {
      const off = s.subscribe((change) => {
        if (change === "plan" || change === "welcome") return;
        // Not before it runs: to pause it now would go unheard, and nobody would after the button.
        if (s.status!.paused) return;
        const ok = Boolean(met());
        if (!ok && s.tick < last) return;
        off();
        session.send({ case: "setPause", value: { paused: true } });
        done({ ok, caught: ok ? structuredClone(take()) : null });
      });
    });
    Object.assign(window, { seen });
    return paused;
  }, [ticks, condition, caught] as const);
  if (stands) await page.locator(".pause", { hasText: "재개" }).click();
  const seen = await page.evaluate(() => (window as unknown as { seen: Promise<Seen> }).seen);
  await settled(page);
  return seen;
}

/**
 * Lets some ticks go by: commands are applied in the next one. A few go by at half a second each, whatever the speed of the
 * match: the pause gets to the server before the next one even when the page hears of a tick late. At the last speed a busy
 * machine lets fifteen more go by. Only the host can do that.
 */
export async function advance(page: Page, ticks = 2) {
  const speed = await page.evaluate(() => (window.sandtable.store.isHost ? window.sandtable.store.status!.speed : 0));
  const slow = ticks <= 6 && speed > 2;
  if (slow) await setSpeed(page, 2);
  await run(page, ticks);
  if (slow) await setSpeed(page, speed);
}

async function setSpeed(page: Page, speed: number) {
  await page.evaluate((speed) => window.sandtable.session.send({ case: "setSpeed", value: { speed } }), speed);
  await page.waitForFunction((speed) => window.sandtable.store.status!.speed === speed, speed);
}

/** All initial contacts are one connected front on this generated map. */
export function frontier(page: Page) {
  return page.evaluate(() => {
    const s = window.sandtable.store;
    const ours = (p: number) => s.provinces[p].controller === s.factionId;
    return s.static!.edges.filter(({ a, b }) => ours(a) !== ours(b))
      .map(({ a, b }) => ours(a) ? { friendly: a, hostile: b } : { friendly: b, hostile: a })
      .sort((a, b) => a.friendly - b.friendly || a.hostile - b.hostile);
  });
}

/**
 * Every text of one frame, and what it belongs to: the marker of divisions that stand together, the
 * mark of a factory, or the rest. What is kept from one frame to the next is written again.
 */
export function written(page: Page): Promise<{ text: string; of: "stack" | "factory" | "" }[]> {
  return page.evaluate(() => {
    type Any = (...args: unknown[]) => unknown;
    const g = window.sandtable as unknown as { store: unknown; cam: unknown; hl: unknown; renderer: { draw: Any; drawFactory: Any; ordersOf: number[]; stamps: { put: Any; clear(): void } } };
    const { renderer: r } = g;
    r.ordersOf = [];
    r.stamps.clear();
    let of: "stack" | "factory" | "" = "";
    const out: { text: string; of: "stack" | "factory" | "" }[] = [];
    const proto = CanvasRenderingContext2D.prototype;
    const { fillText } = proto;
    const { put } = r.stamps;
    const { drawFactory } = r;
    const during = (what: typeof of, f: Any, self: unknown): Any => (...args) => {
      of = what;
      try {
        return f.apply(self, args);
      } finally {
        of = "";
      }
    };
    proto.fillText = function (text: string, x: number, y: number) {
      out.push({ text, of });
      fillText.call(this, text, x, y);
    };
    r.stamps.put = (...args) => during(String(args[0]).startsWith("stack ") ? "stack" : "", put, r.stamps)(...args);
    r.drawFactory = during("factory", drawFactory, r);
    try {
      r.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      proto.fillText = fillText;
      r.stamps.put = put;
      r.drawFactory = drawFactory;
    }
    return out;
  });
}

export async function shot(page: Page, name: string) {
  await page.waitForFunction(() => window.sandtable.drawn);
  await page.screenshot({ path: `test-results/screens/ops-${name}.png` });
}

/**
 * Waits until a drawing begun after now is over: what was done before is on the map, and the
 * counters are where it drew them. While a match runs on a map that takes longer to draw than a
 * tick, a newer view always waits, and `drawn` would not come.
 */
export async function redrawn(page: Page) {
  const n = await page.evaluate(() => window.sandtable.drawings);
  await page.waitForFunction((n) => window.sandtable.drawn || window.sandtable.drawings >= n + 2, n);
}

/**
 * Waits until the map fills its place. Picking a division folds the orders of its corps away, and
 * the map, with that much more room, is fitted anew in a later frame: on a slow machine, well after the click.
 */
export const fitted = (page: Page) => page.waitForFunction(() => {
  const map = document.querySelector<HTMLCanvasElement>("canvas.map")!;
  return Math.abs(map.height - map.clientHeight * devicePixelRatio) <= 1;
});

/** The province with the largest factory of a faction (an ID, from 1). */
export function largestFactory(page: Page, faction: number): Promise<number> {
  return page.evaluate((faction) => {
    const { provinces } = window.sandtable.store;
    const own = provinces.flatMap((p, id) => (p.controller === faction ? [id] : []));
    return own.reduce((a, b) => (provinces[b].factory > provinces[a].factory ? b : a));
  }, faction);
}

/** How close the pages are that were zoomed in already: the camera stays that close until a reload. */
const zoomed = new WeakMap<Page, number>();

/** Moves the camera until the province is near the middle of the map, then zooms in once. */
export async function focus(page: Page, id: number, zoom = true) {
  const box = (await page.locator("canvas.map").boundingBox())!;
  const mid = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  for (let i = 0; i < 12; i++) {
    const at = (await page.evaluate((id) => window.sandtable.screenOf(id), id))!;
    const [dx, dy] = [mid.x - at.x, mid.y - at.y];
    if (Math.abs(dx) < 40 && Math.abs(dy) < 40) break;
    const step = (d: number) => Math.max(-250, Math.min(250, d));
    await page.mouse.move(mid.x, mid.y);
    await page.mouse.down({ button: "middle" });
    await page.mouse.move(mid.x + step(dx), mid.y + step(dy), { steps: 4 });
    await page.mouse.up({ button: "middle" });
  }
  const scale = await page.evaluate(() => window.sandtable.cam.scale);
  if (zoom && scale < (zoomed.get(page) ?? Infinity)) {
    await page.mouse.move(mid.x, mid.y);
    await page.mouse.wheel(0, -600);
    await page.waitForFunction((s) => window.sandtable.cam.scale > s, scale);
    zoomed.set(page, await page.evaluate(() => window.sandtable.cam.scale));
    await focus(page, id, false);
  }
  await redrawn(page);
}
