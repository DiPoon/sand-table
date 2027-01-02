// The map of Europe read from far and drawn cheaply (issue #46, piece F): the nations on the join
// screen, the ground that is painted again only where it changed, divisions that stand together as
// one marker, how far each nation is from surrendering, factories on the political map, what a
// division is doing, and names that nothing covers. The match runs at the fastest speed for most of
// it. Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import type { PlacedName } from "../src/render";
import { arrive, fitted, join, largestFactory, pause, redrawn, resume } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs a fresh match of Europe on its own server");
test.use({ baseURL: url(8116), viewport: { width: 1280, height: 800 } });

/** What the checks look at inside the renderer. */
interface Inside {
  draw(...args: unknown[]): boolean;
  typical: number;
  width: number;
  height: number;
  boxes: { x: number; y: number; w: number; h: number; hit: { division?: number; stack?: number[]; overflow?: number; own?: boolean } }[];
  names: PlacedName[];
  ground: { painted: { blocks: number; of: number }; wrong(store: unknown): number };
  rails: { canvas: HTMLCanvasElement; paintings: { whole: number; part: number }; paintedAt: number; forget(): void };
  orders: { canvas: HTMLCanvasElement };
  ordersOf: number[];
  stamps: { put(key: string, x: number, y: number, ...rest: unknown[]): void };
}

declare global {
  interface Window {
    /** Draws a frame now, outside the page's turn, and gives the renderer. */
    frame(): Inside;
  }
}

async function shot(page: Page, name: string) {
  await redrawn(page);
  await page.screenshot({ path: `test-results/screens/map-${name}.png` });
}

/** Puts a province in the middle, with cells of so many pixels; null for the whole map. */
async function look(page: Page, at: number | null, cell = 0) {
  await page.evaluate(([at, cell]) => {
    const g = window.sandtable;
    const r = window.frame();
    const { bounds, typical, sites } = g.geometry!;
    g.cam.fit(bounds, r.width, r.height, 16, typical);
    if (at !== null) {
      g.cam.zoomAt({ x: 0, y: 0 }, cell / (typical * g.cam.scale));
      const s = g.cam.toScreen(sites[at]);
      g.cam.pan(r.width / 2 - s.x, r.height / 2 - s.y);
    }
    g.requestDraw();
  }, [at, cell] as const);
  await redrawn(page);
}

/** Sends every corps at a nation and starts it. */
async function destroy(page: Page, key: string) {
  await page.evaluate((key) => {
    const g = window.sandtable;
    const { static: st, provinces } = g.store;
    const enemy = st!.factions.find((f) => f.key === key)!.id;
    const target = provinces.reduce((best, p, i) => (p.controller === enemy && p.factory > (provinces[best]?.factory ?? 0) ? i : best), -1);
    for (const { id } of g.store.corps()) {
      g.selectArmy(id);
      g.setTool("destroy");
      const at = g.screenOf(target)!;
      const canvas = document.querySelector("canvas.map")!;
      for (const type of ["pointerdown", "pointerup"]) {
        canvas.dispatchEvent(new PointerEvent(type, { clientX: at.x, clientY: at.y, button: 0, pointerId: 1, bubbles: true }));
      }
      (document.querySelector(".attack") as HTMLElement).click();
    }
    g.clearSelection();
  }, key);
}

/** The province with the most divisions in a battle the player sees. */
const battle = (page: Page) => page.evaluate(() => {
  const s = window.sandtable.store;
  const at = s.provinces.flatMap((p, i) => (p.visible && p.inBattle ? [i] : []));
  return at.sort((a, b) => s.divisionsIn(b).length - s.divisionsIn(a).length)[0] ?? -1;
});

/** The worst block of the ground against one painted afresh, at the very tick of the last view, and whether the sheet of the operations is as it should be. */
const stale = (page: Page) => page.evaluate(() => {
  const g = window.sandtable;
  const r = window.frame();
  const { canvas } = r.orders;
  const pixels = () => canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height).data;
  const was = pixels();
  r.ordersOf = []; // forget what it was painted from
  window.frame();
  const is = pixels();
  let orders = 0;
  for (let i = 0; i < is.length; i++) if (was[i] !== is[i]) orders++;
  return { ground: r.ground.wrong(g.store), orders };
});
/** More pixels than the edges of shapes leave in a block of 48 × 48. A cell or a line that was missed leaves hundreds. */
const ROUGH = 40;

test("Europe is easy to read and cheap to draw", async ({ page, context }) => {
  test.setTimeout(300_000);
  await page.addInitScript(() => {
    window.frame = () => {
      const g = window.sandtable as unknown as { renderer: Inside; store: unknown; cam: unknown; hl: unknown };
      g.renderer.draw(g.store, g.cam, g.hl, performance.now());
      return g.renderer;
    };
  });

  await test.step("the join screen shows where a nation is and how large", async () => {
    // The map fails to come at first: the names are there, and it is asked for again. The buttons
    // stay the same ones when it comes, as one may be under a press.
    let asked = 0;
    let away = true;
    await page.route("**/api/map*", (route) => (asked++, away ? route.abort() : route.continue()));
    await arrive(page);
    await page.mouse.move(2, 2); // off the list, which came up under the press that led to it
    const button = await page.locator('.faction[data-key="italy"]').elementHandle();
    const caption = page.locator(".join-caption");
    await expect(caption).toHaveText("지도를 불러오는 중…");
    const place = await button!.boundingBox();
    expect(asked).toBeGreaterThan(0);
    away = false;
    await expect(page.locator(".join-map")).toHaveCount(1, { timeout: 15_000 });
    expect(asked).toBeGreaterThan(1);
    expect(await button!.boundingBox()).toEqual(place);
    // The server is away for a moment and comes back: still one map.
    await page.route("**/api/match*", (route) => route.abort(), { times: 1 });
    await expect(page.locator(".join-status.error")).toBeVisible({ timeout: 15_000 });
    await expect(page.locator(".join-status.error")).toBeHidden({ timeout: 15_000 });
    await expect(page.locator(".join-map")).toHaveCount(1);
    await expect(caption).toHaveText("지도나 목록에서 나라를 고르세요. 시작할 때의 모습입니다.");
    const row = (key: string) => page.locator(`.faction[data-key="${key}"]`);
    const sizes = (key: string) => row(key).locator(".faction-size").allTextContents();
    const soviet = (await sizes("soviet")).map((t) => Number(t.replace(/\D/g, "")));
    const iberia = (await sizes("iberia")).map((t) => Number(t.replace(/\D/g, "")));
    expect(soviet[0]).toBeGreaterThan(5 * iberia[0]); // a large nation and a small one
    for (const n of [...soviet, ...iberia]) expect(n).toBeGreaterThan(0);

    const canvas = page.locator(".join-map");
    const image = () => canvas.evaluate((c: HTMLCanvasElement) => c.toDataURL());
    const plain = await image();
    await row("soviet").hover();
    await expect(caption).toContainText(`소련 · 땅 ${soviet[0].toLocaleString("ko-KR")}칸 · 생산 시설 ${soviet[1]} · 사단 ${soviet[2]}`);
    const lit = await image();
    expect(lit).not.toBe(plain);
    await row("iberia").hover();
    await expect(caption).toContainText("이베리아");
    expect(await image()).not.toBe(lit);
    await page.screenshot({ path: "test-results/screens/map-1-join-pointer.png" });

    // The map itself can be asked and clicked: its south-west is Iberia.
    const box = (await canvas.boundingBox())!;
    await page.mouse.move(box.x + box.width * 0.14, box.y + box.height * 0.64);
    await expect(caption).toContainText("이베리아");
    await expect(row("iberia")).toHaveClass(/over/);
    await page.mouse.click(box.x + box.width * 0.14, box.y + box.height * 0.64);
    await expect(row("iberia")).toHaveAttribute("aria-checked", "true");
    // The one chosen stays lit once the pointer has left.
    await page.mouse.move(box.x + box.width + 5, box.y - 10);
    await expect(caption).toContainText("이베리아");
    await page.screenshot({ path: "test-results/screens/map-1-join-chosen.png" });
  });

  await join(page, "alice", "germany");
  // The rows of the lobby have none of the columns of the join screen: the name stays on one line, inside.
  expect(await page.locator(".lobby-players li:not(.free)").evaluate((li) => {
    const name = li.querySelector(".faction")!.getBoundingClientRect();
    const last = li.lastElementChild!.getBoundingClientRect();
    return name.height < 24 && last.right <= li.getBoundingClientRect().right;
  })).toBe(true);
  await shot(page, "0-lobby");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);

  await test.step("someone who comes later sees the start, and that a nation is taken", async () => {
    const late = await context.newPage();
    await late.goto("/");
    const germany = late.locator('.faction[data-key="germany"]');
    await expect(germany.locator(".faction-state")).toHaveText("함께 맡기"); // and by whom (late.spec.ts)
    await expect(germany.locator(".faction-people")).not.toBeEmpty();
    await germany.hover({ force: true });
    await expect(late.locator(".join-caption")).toContainText("독일 · 땅");
    await late.close();
  });

  await test.step("factories show on the political map, also out of sight", async () => {
    await look(page, null);
    const colors = await page.evaluate(() => {
      const g = window.sandtable;
      const r = window.frame();
      const c = (document.querySelector("canvas.map") as HTMLCanvasElement).getContext("2d")!;
      const covered = (x: number, y: number) => [...r.boxes, ...r.names.map((n) => ({ x: n.x - n.w / 2, y: n.y - n.h / 2, w: n.w, h: n.h }))]
        .some((b) => x > b.x - 8 && x < b.x + b.w + 8 && y > b.y - 8 && y < b.y + b.h + 8);
      const out: { level: number; dark: number }[] = [];
      g.store.provinces.forEach((p, i) => {
        const s = g.cam.toScreen(g.geometry!.sites[i]);
        if (p.factory <= 0 || p.visible || covered(s.x, s.y)) return;
        // Its extent: the dark pixels around the site.
        const d = c.getImageData(Math.round(s.x) - 6, Math.round(s.y) - 6, 12, 12).data;
        let dark = 0;
        for (let k = 0; k < d.length; k += 4) if (Math.abs(d[k] - 61) + Math.abs(d[k + 1] - 58) + Math.abs(d[k + 2] - 82) < 9) dark++;
        out.push({ level: p.factory, dark });
      });
      return out;
    });
    expect(colors.length).toBeGreaterThan(40);
    const mean = (list: typeof colors) => list.reduce((n, f) => n + f.dark, 0) / list.length;
    for (const f of colors) expect(f.dark).toBeGreaterThan(0);
    // Large ones are told from small ones.
    expect(mean(colors.filter((f) => f.level >= 7))).toBeGreaterThan(3 * mean(colors.filter((f) => f.level <= 2)));
  });

  await test.step("from far the divisions that stand together are one marker, and close up each has its own", async () => {
    await look(page, null);
    const far = await page.evaluate(() => {
      const r = window.frame();
      const s = window.sandtable.store;
      const cities = r.names.map((n) => ({ x: n.x - n.w / 2, y: n.y - n.h / 2, w: n.w, h: n.h }));
      const meet = (a: typeof cities[0], b: typeof cities[0]) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
      return {
        single: r.boxes.filter((b) => !b.hit.stack).length,
        ids: r.boxes.flatMap((b) => b.hit.stack ?? []).sort((a, b) => a - b),
        known: s.divisions.map((d) => d.id),
        mixed: r.boxes.filter((b) => new Set(b.hit.stack!.map((id) => s.division(id)!.faction)).size !== 1).length,
        onNames: r.boxes.filter((b) => cities.some((c) => meet(b, c))).length,
        // The sites of the great factories stay in sight.
        onFactories: s.provinces.filter((p, i) => {
          const at = window.sandtable.cam.toScreen(window.sandtable.geometry!.sites[i]);
          return p.factory >= 5 && r.boxes.some((b) => at.x > b.x && at.x < b.x + b.w && at.y > b.y && at.y < b.y + b.h);
        }).length,
        markers: r.boxes.length,
      };
    });
    expect(far).toMatchObject({ single: 0, mixed: 0, onNames: 0, onFactories: 0 });
    expect(far.ids).toEqual(far.known); // each in one marker, none left out
    expect(far.markers).toBeLessThan(far.known.length / 2);
    await shot(page, "3-far");

    // A click on one picks what it stands for; with Shift another one joins.
    const own = () => page.evaluate(() => {
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      return window.frame().boxes.filter((b) => b.hit.own).sort((a, b) => b.hit.stack!.length - a.hit.stack!.length)
        .map((b) => ({ x: map.x + b.x + b.w / 2, y: map.y + b.y + b.h / 2, ids: b.hit.stack! }))
        .filter(({ x, y, ids }) => { // not under another one
          const { hit } = window.sandtable.probe(x, y);
          return hit && "stack" in hit && hit.stack[0] === ids[0];
        });
    });
    const picked = () => page.evaluate(() => [...window.sandtable.selected].sort((a, b) => a - b));
    const sorted = (ids: number[]) => [...ids].sort((a, b) => a - b);
    const [first] = await own();
    await page.mouse.click(first.x, first.y);
    expect(await picked()).toEqual(sorted(first.ids));
    await fitted(page);
    const second = (await own()).find((b) => b.ids.every((id) => !first.ids.includes(id)))!;
    await page.keyboard.down("Shift");
    await page.mouse.click(second.x, second.y);
    await page.keyboard.up("Shift");
    expect(await picked()).toEqual(sorted([...first.ids, ...second.ids]));
    await shot(page, "3-picked");
    // A right click on a marker goes to where most of its divisions stand, not to the cell it covers.
    const one = first.ids[0];
    await page.evaluate((id) => window.sandtable.selectOnly(id), one);
    await fitted(page);
    await redrawn(page);
    const enemy = await page.evaluate(() => {
      const s = window.sandtable.store;
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      for (const b of window.frame().boxes) {
        const at = b.hit.stack!.map((id) => s.division(id)!.province);
        const most = [...new Set(at)].sort((p, q) => at.filter((x) => x === q).length - at.filter((x) => x === p).length || p - q)[0];
        const x = map.x + b.x + b.w / 2, y = map.y + b.y + b.h / 2;
        if (!b.hit.own && window.sandtable.probe(x, y).province !== most) return { x, y, most };
      }
      throw new Error("no marker that stands off its divisions");
    });
    await page.mouse.click(enemy.x, enemy.y, { button: "right" });
    await expect.poll(() => page.evaluate((id) => window.sandtable.store.division(id)!.path.at(-1), one)).toBe(enemy.most);
    await page.keyboard.press("x");
    await page.keyboard.press("Escape");
    await fitted(page);

    const home = await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId));
    await look(page, home, 60);
    const near = await page.evaluate(() => window.frame().boxes.map((b) => b.hit));
    expect(near.some((h) => h.stack)).toBe(false);
    expect(near.some((h) => h.division)).toBe(true);
    await look(page, null);
  });

  await test.step("a click picks what was under the pointer when the button went down", async () => {
    const home = await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId));
    await look(page, home, 60);
    // The map moves on while the button is down, as a division that walks would: first away from a
    // counter, then so that a counter comes under a pointer that was on bare ground.
    const slide = async (x: number, y: number) => {
      await page.evaluate(([x, y]) => {
        window.sandtable.cam.pan(x, y);
        window.sandtable.requestDraw();
      }, [x, y]);
      await redrawn(page);
    };
    const under = (at: { x: number; y: number }) => page.evaluate(({ x, y }) => window.sandtable.probe(x, y).hit, at);
    const at = await page.evaluate(() => {
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      const r = window.frame();
      const open = (x: number, y: number) => document.elementFromPoint(x, y) === document.querySelector("canvas.map");
      for (const b of r.boxes) {
        const on = { x: map.x + b.x + b.w / 2, y: map.y + b.y + b.h / 2 };
        const id = b.hit.division;
        if (id === undefined || !window.sandtable.store.division(id)!.own || !open(on.x, on.y)) continue;
        for (const [dx, dy] of [[60, 0], [-60, 0], [0, 60], [0, -60], [90, 40], [-90, -40]]) {
          if (open(on.x + dx, on.y + dy) && !window.sandtable.probe(on.x + dx, on.y + dy).hit) return { id, on, dx, dy };
        }
      }
      throw new Error("no counter beside bare ground");
    });
    const bare = { x: at.on.x + at.dx, y: at.on.y + at.dy };
    const picked = () => page.evaluate(() => [...window.sandtable.selected]);

    await page.mouse.move(at.on.x, at.on.y);
    await page.mouse.down();
    await slide(-at.dx, -at.dy);
    expect(await under(at.on)).toBeNull();
    await page.mouse.up();
    expect(await picked()).toEqual([at.id]);

    await page.keyboard.press("Escape");
    await fitted(page);
    await look(page, home, 60);
    expect(await under(bare)).toBeNull();
    await page.mouse.move(bare.x, bare.y);
    await page.mouse.down();
    await slide(at.dx, at.dy);
    expect(await under(bare)).toEqual({ division: at.id });
    await page.mouse.up();
    expect(await picked()).toEqual([]);
    await page.keyboard.press("Escape");
    await fitted(page);
  });

  await test.step("the map comes back after the graphics were lost", async () => {
    await look(page, await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId)), 60);
    const pixels = () => page.evaluate(() => (document.querySelector("canvas.map") as HTMLCanvasElement).toDataURL());
    const whole = await pixels();
    // What the browser does then: every canvas is blank, also those kept out of sight, and then it says so.
    for (const which of ["the screen", "the ground", "the operations"]) {
      const kept = await page.evaluateHandle(() => {
        const r = window.sandtable["renderer"] as unknown as { palette: { patterns: unknown[] }; ground: { canvas: HTMLCanvasElement }; orders: { canvas: HTMLCanvasElement }; stamps: { known: Map<string, { canvas: HTMLCanvasElement }> } };
        const main = document.querySelector("canvas.map") as HTMLCanvasElement;
        for (const c of [main, r.ground.canvas, r.orders.canvas, ...[...r.stamps.known.values()].map((s) => s.canvas)]) {
          const ctx = c.getContext("2d")!;
          ctx.save();
          ctx.resetTransform();
          ctx.clearRect(0, 0, c.width, c.height);
          ctx.restore();
        }
        return r.palette.patterns;
      });
      expect(await pixels()).not.toBe(whole);
      await page.evaluate((which) => {
        const r = window.sandtable["renderer"] as unknown as { ground: { canvas: HTMLCanvasElement }; orders: { canvas: HTMLCanvasElement } };
        const c = which === "the screen" ? document.querySelector("canvas.map")! : which === "the ground" ? r.ground.canvas : r.orders.canvas;
        c.dispatchEvent(new Event("contextrestored"));
      }, which);
      await page.waitForFunction(() => window.sandtable.drawn);
      expect(await pixels(), which).toBe(whole);
      // The patterns are pictures too. They cannot be blanked from here, but they have to be new ones.
      expect(await kept.evaluate((old) => old !== (window.sandtable["renderer"] as unknown as { palette: { patterns: unknown[] } }).palette.patterns)).toBe(true);
    }
    await look(page, null);
  });

  await destroy(page, "poland");

  await test.step("what a division is doing shows on its counter", async () => {
    // The first battle, before the war is over, with a division that walks elsewhere. The match goes on for some ticks until
    // the pause is heard, and either may be over by then.
    const both = () => {
      const s = window.sandtable.store;
      const fights = (d: typeof s.divisions[0]) => s.provinces[d.province].visible && s.provinces[d.province].inBattle;
      return s.divisions.some((d) => d.own && !d.retreating && fights(d))
        && s.divisions.some((d) => d.own && !d.retreating && !fights(d) && !s.attacks(d) && d.path.length > 0 && d.halt === 0);
    };
    await expect(async () => {
      await resume(page);
      await page.waitForFunction(both, undefined, { timeout: 60_000, polling: 20 });
      await pause(page);
      expect(await page.evaluate(both)).toBe(true);
    }).toPass({ timeout: 90_000 });
    // One that the player's take part in. A narrow province has room for one counter of theirs, the others are under a "+N", and one
    // that retreats says nothing: those are out of the view of the page meanwhile.
    const at = await page.evaluate(() => {
      const s = window.sandtable.store;
      const at = s.divisions.find((d) => d.own && !d.retreating && s.provinces[d.province].visible && s.provinces[d.province].inBattle)!.province;
      Object.assign(window, { was: s.divisions });
      s.divisions = s.divisions.filter((d) => d.province !== at || !d.own || !d.retreating);
      return at;
    });
    const states = new Set<string>();
    // The battle, and a division that walks or recovers somewhere else.
    const places = await page.evaluate((battle) => {
      const s = window.sandtable.store;
      const type = (t: number) => s.static!.unitTypes[t];
      const quiet = (d: typeof s.divisions[0]) => d.own && !s.isShip(d) && !d.retreating && !s.provinces[d.province].inBattle && !s.attacks(d);
      const walks = s.divisions.find((d) => quiet(d) && d.path.length > 0 && d.halt === 0);
      const rests = s.divisions.find((d) => quiet(d) && !d.path.length && d.lack !== 2 && (d.org < type(d.type).maxOrg || d.strength < type(d.type).maxStrength));
      return [battle, walks?.province, rests?.province].filter((p): p is number => p !== undefined);
    }, at);
    for (const p of places) {
      await look(page, p, 110);
      const found = await page.evaluate(() => {
        const g = window.sandtable;
        const s = g.store;
        const { stamps } = window.frame();
        const put = stamps.put;
        const badges: { key: string; x: number; y: number }[] = [];
        stamps.put = function (key, x, y, ...rest) {
          if (key.startsWith("state ")) badges.push({ key: key.split(" ")[1], x, y });
          put.call(this, key, x, y, ...rest);
        };
        const r = window.frame();
        stamps.put = put;
        const on = (x: number, y: number) => x > 0 && y > 0 && x < r.width && y < r.height;
        return r.boxes.flatMap((b) => {
          const d = b.hit.division === undefined ? undefined : s.division(b.hit.division);
          if (!d || !on(b.x, b.y) || !on(b.x + b.w, b.y + b.h)) return [];
          const badge = badges.find((m) => Math.abs(m.x - b.x - b.w) < 4 && Math.abs(m.y - b.y) < 4)?.key ?? "none";
          const province = s.provinces[d.province];
          const worn = d.org < s.static!.unitTypes[d.type].maxOrg || d.strength < s.static!.unitTypes[d.type].maxStrength;
          const want = d.retreating ? "none" : province.visible && province.inBattle ? "fighting" : !d.own ? "none"
            : d.path.length && d.halt === 0 ? "moving" : d.path.length && d.halt === 2 ? "none" : !worn ? "none" : d.lack !== 2 ? "recovering" : "stranded";
          return [{ badge, want, own: d.own }];
        });
      });
      for (const f of found) {
        expect(f.badge).toBe(f.want);
        if (f.own) states.add(f.badge);
      }
      await shot(page, `6-states-${[...states].at(-1)}`);
    }
    for (const what of ["fighting", "moving"]) expect([...states]).toContain(what);
    await page.evaluate(() => { window.sandtable.store.divisions = (window as unknown as { was: typeof window.sandtable.store.divisions }).was; });
  });

  await test.step("nothing covers the name of a province and the swords in a battle", async () => {
    const at = await battle(page);
    for (const cell of [60, 100, 150]) {
      await look(page, at, cell);
      const r = await page.evaluate((at) => {
        const r = window.frame();
        const rect = (b: { x: number; y: number; w: number; h: number }) => ({ x: b.x - b.w / 2, y: b.y - b.h / 2, w: b.w, h: b.h });
        const meet = (a: { x: number; y: number; w: number; h: number }, b: typeof a) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
        const name = r.names.find((n) => n.id === at)!;
        const own = new Set(window.sandtable.store.divisionsIn(at).map((d) => d.id));
        const here = r.boxes.filter((b) => b.hit.overflow === at || own.has(b.hit.division!));
        const parts = [...(name.text ? [rect(name)] : []), ...(name.swords ? [rect({ ...name.swords, w: 2 * name.swords.r, h: 2 * name.swords.r })] : [])];
        return { swords: !!name.swords, over: name.over, covered: parts.filter((p) => here.some((b) => meet(p, b))).length };
      }, at);
      expect(r, `cells of ${cell}`).toEqual({ swords: true, over: true, covered: 0 });
      await shot(page, `7-battle-${cell}`);
    }
  });

  await test.step("from as far out as it goes, the names stand by their cities and not on the divisions", async () => {
    await look(page, null);
    await page.evaluate(() => {
      const r = window.frame();
      window.sandtable.cam.zoomAt({ x: r.width / 2, y: r.height / 2 }, 0.01);
      window.sandtable.requestDraw();
    });
    await redrawn(page);
    const r = await page.evaluate(() => {
      const g = window.sandtable;
      const r = window.frame();
      const meet = (a: { x: number; y: number; w: number; h: number }, b: typeof a) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
      return r.names.map((n) => {
        const s = g.cam.toScreen(g.geometry!.sites[n.id]);
        const box = { x: n.x - n.w / 2, y: n.y - n.h / 2, w: n.w, h: n.h };
        const away = Math.hypot(Math.max(box.x - s.x, 0, s.x - box.x - box.w), Math.max(box.y - s.y, 0, s.y - box.y - box.h));
        return { name: n.text, away, covers: r.boxes.filter((b) => meet(b, box)).length };
      });
    });
    expect(r.map((n) => n.name)).toContain("베를린");
    for (const n of r) {
      expect(n.away, n.name).toBeLessThan(8);
      expect(n.covers, n.name).toBe(0);
    }
    await shot(page, "7-farthest");
  });

  await test.step("from far the economy map keeps the names over the bars, and shows the factories", async () => {
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    await look(page, null);
    const order = await page.evaluate(() => {
      const r = window.frame() as unknown as Record<string, (...args: unknown[]) => unknown>;
      const calls: string[] = [];
      const parts = ["drawStacks", "drawIndustry", "drawFacilities", "drawWorks", "drawNames"];
      for (const part of parts) {
        const f = r[part];
        r[part] = (...args) => {
          calls.push(part);
          return f.apply(r, args);
        };
      }
      window.frame();
      for (const part of parts) delete r[part]; // those of the class again
      return calls;
    });
    expect(order).toContain("drawIndustry");
    expect(order.at(-1)).toBe("drawNames");
    await shot(page, "5-economy-far");
    await page.locator('.mapmodes button[data-mode="political"]').click();
  });

  await test.step("each kind of change shows at once, and the ground is painted only for its own and only around it", async () => {
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    const home = await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId));
    await look(page, home, 60);
    const results = await page.evaluate((home) => {
      const g = window.sandtable;
      const s = g.store;
      const near = new Set([home, ...s.static!.neighbours[home]]);
      const rail = s.rails.findIndex((r) => near.has(r.a) && near.has(r.b) && r.level > 0 && r.flow !== undefined);
      const { a, b } = s.rails[rail];
      // Not full yet, whatever the match made of it: it is to become so below.
      const found = s.rails;
      s.rails = found.map((r, i) => (i === rail ? { ...r, day: { state: "open", way: 1 } } : r));
      const cell = (change: (p: typeof s.provinces[0]) => object) => () => {
        const was = s.provinces[home];
        s.provinces[home] = { ...was, ...change(was) };
        return () => { s.provinces[home] = was; };
      };
      const track = (change: object | null) => () => {
        const was = s.rails;
        s.rails = was.flatMap((r, i) => (i !== rail ? [r] : change ? [{ ...r, ...change }] : []));
        return () => { s.rails = was; };
      };
      // The player's railways are drawn over the ground in every frame: hundreds of them change with the ticks.
      const changes: Record<string, () => () => void> = {
        controller: cell(() => ({ controller: 1, own: undefined })),
        fog: cell(() => ({ visible: false })),
        "a railway that a battle cuts": cell(() => ({ inBattle: true })),
        "a wider railway": track({ level: s.rails[rail].level + 1 }),
        "a railway that turns": track({ day: { state: "open", way: -1 } }),
        "a railway that was full for a day": track({ day: { state: "full", way: 1 } }),
        "a railway that is gone": track(null),
        "what a railway carries in one tick": track({ flow: 1e6 }),
      };
      /** The strip of the screen that the railway runs through. */
      const strip = () => {
        const c = (g as any).renderer.ctx as CanvasRenderingContext2D;
        const dpr = (g as any).renderer.dpr as number;
        const [p, q] = [a, b].map((id) => (g as any).cam.toScreen((g as any).geometry.sites[id]));
        const [x, y] = [Math.min(p.x, q.x) - 6, Math.min(p.y, q.y) - 6];
        return c.getImageData(x * dpr, y * dpr, (Math.abs(p.x - q.x) + 12) * dpr, (Math.abs(p.y - q.y) + 12) * dpr).data;
      };
      const results = Object.entries(changes).map(([name, change]) => {
        window.frame();
        const before = strip();
        const back = change();
        const { blocks, of } = window.frame().ground.painted;
        const after = strip();
        const wrong = window.frame().ground.wrong(s);
        back();
        window.frame();
        return { name, part: blocks / of, wrong, shows: before.some((v, i) => Math.abs(v - after[i]) > 24) };
      });
      s.rails = found;
      return results;
    }, home);
    expect(results).toHaveLength(8);
    for (const r of results) {
      if (["controller", "fog"].includes(r.name)) {
        expect(r.part, r.name).toBeGreaterThan(0);
        expect(r.part, r.name).toBeLessThan(0.1);
      } else expect(r.part, r.name).toBe(0);
      expect(r.wrong, r.name).toBeLessThan(ROUGH);
      if (!r.name.startsWith("what")) expect(r.shows, r.name).toBe(true);
    }
    await page.locator('.mapmodes button[data-mode="political"]').click();
  });

  await test.step("a railway of the player's that changes is painted alone, the others as they were", async () => {
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    const home = await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId));
    await look(page, home, 60);
    const results = await page.evaluate((home) => {
      const s = window.sandtable.store;
      const { rails } = window.frame();
      const { canvas } = rails;
      const pixels = () => canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height).data;
      /** The most pixels that differ in a block of 48 x 48. */
      const worst = (a: Uint8ClampedArray, b: Uint8ClampedArray) => {
        const blocks = new Map<number, number>();
        for (let i = 0; i < a.length; i += 4) {
          if (Math.max(...[0, 1, 2, 3].map((k) => Math.abs(a[i + k] - b[i + k]))) <= 24) continue;
          const at = Math.floor(i / 4 / canvas.width / 48) * 1000 + Math.floor(((i / 4) % canvas.width) / 48);
          blocks.set(at, (blocks.get(at) ?? 0) + 1);
        }
        return Math.max(0, ...blocks.values());
      };
      const was = { rails: s.rails, status: s.status };
      s.status = { ...s.status!, paused: false };
      type Rail = (typeof s.rails)[number];
      const ours = s.rails.filter((r) => r.level > 0 && r.flow !== undefined && (r.a === home || r.b === home));
      const [one, beside] = ours;
      const use = (r: Rail, state: "open" | "full", way: 1 | -1): Rail => ({ ...r, day: { state, way } });
      /** All railways, with others in the place of these two. */
      const all = (first: Rail | null, second: Rail) => was.rails.flatMap((r) => (r === one ? (first ? [first] : []) : r === beside ? [second] : [r]));
      const plain = use(one, "open", 1);
      const changes: Record<string, [Rail | null, Rail | null]> = {
        wider: [plain, { ...plain, level: one.level + 1 }],
        cut: [plain, { ...plain, flow: undefined }],
        gone: [plain, null],
        new: [null, plain],
      };
      const out = Object.entries(changes).map(([name, [before, after]]) => {
        s.rails = all(before, use(beside, "open", 1));
        rails.forget();
        window.frame();
        rails.paintedAt = Infinity; // however slow the machine is, the uses are not due
        const first = pixels();
        const count = { ...rails.paintings };
        // The one beside it is used otherwise from now on too. That waits: its strip runs through what is painted.
        s.rails = all(after, use(beside, "full", -1));
        window.frame();
        const kept = pixels();
        const painted = { whole: rails.paintings.whole - count.whole, part: rails.paintings.part - count.part };
        s.rails = all(after, use(beside, "open", 1));
        rails.forget();
        window.frame();
        return { name, painted, shows: worst(first, kept), wrong: worst(kept, pixels()) };
      });
      Object.assign(s, was);
      rails.forget();
      window.frame();
      return { ways: ours.length, out };
    }, home);
    expect(results.ways).toBeGreaterThan(1);
    for (const r of results.out) {
      expect(r.painted, r.name).toEqual({ whole: 0, part: 1 });
      expect(r.shows, r.name).toBeGreaterThan(ROUGH);
      expect(r.wrong, r.name).toBeLessThan(ROUGH);
    }
    await page.locator('.mapmodes button[data-mode="political"]').click();
  });

  await test.step("each thing an order is drawn from brings the areas of operations up to date", async () => {
    const home = await largestFactory(page, await page.evaluate(() => window.sandtable.store.factionId));
    const results = await page.evaluate((home) => {
      const g = window.sandtable as unknown as { store: typeof window.sandtable.store; hl: { armies: object[]; army: number; hover: number; picked: ReadonlySet<number>; stroke: object | null } };
      const s = g.store;
      const r = window.frame();
      const c = r.orders.canvas;
      const pixels = () => c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      const [first, second] = s.static!.neighbours[home];
      const other = s.static!.neighbours[home].at(-1)!;
      const [one, two] = s.corps();
      const front = { kind: 1, targets: [], territory: [], nations: [], borders: [{ friendly: home, hostile: first }, { friendly: home, hostile: other }], ports: [] as number[], coast: [] as number[] };
      const area = { kind: 2, targets: [first], territory: [second], nations: [], borders: [], ports: [], coast: [] };
      const at = s.static!.provinces[home];
      const far = (p: { x: number; y: number }) => (p.x - at.x) ** 2 + (p.y - at.y) ** 2;
      const [shore, beside] = s.static!.provinces.filter((p) => s.static!.lanes[p.id].length && s.static!.passable(p.id)).sort((a, b) => far(a) - far(b)).map((p) => p.id);
      const army = (over: object) => ({ ...one, field: true, queue: [front], orderIds: [1n], sectors: [], pins: [], due: [], waypoints: [], destination: undefined, ...over });
      const was = { ...g.hl };
      const base = { armies: [army({})], army: one.id, stroke: null, hover: -1, picked: new Set<number>() };
      const changes: Record<string, object> = {
        "the front": { armies: [army({ queue: [{ ...front, borders: front.borders.slice(1) }] })] },
        "a coast": { armies: [army({ queue: [{ ...front, coast: [shore] }] })] },
        "more of the coast": { armies: [army({ queue: [{ ...front, coast: [shore, beside] }] })] },
        "a port on it": { armies: [army({ queue: [{ ...front, coast: [beside], ports: [shore] }] })] },
        "a corps on a sector": { armies: [army({ sectors: [{ province: home, corps: two.id }] })] },
        "another corps on it": { armies: [army({ sectors: [{ province: home, corps: one.id }] })] },
        "a pinned sector": { armies: [army({ pins: [{ province: home, corps: two.id }] })] },
        "an area": { armies: [army({ queue: [area] })] },
        "the land around it": { armies: [army({ queue: [{ ...area, territory: [second, other] }] })] },
        "its targets": { armies: [army({ queue: [{ ...area, targets: [first, other] }] })] },
        "an order after it": { armies: [army({ queue: [area, { ...area, targets: [other] }], orderIds: [1n, 2n] })] },
        "a direct move": { armies: [army({ queue: [], destination: first })] },
        "where that goes on to": { armies: [army({ queue: [], destination: first, waypoints: [other] })] },
        "another organization in hand": { army: 0 },
        "a preview": { stroke: { mission: area, invalid: false, index: -1 } },
        "a preview of something else": { stroke: { mission: front, invalid: false, index: -1 } },
        "a preview that takes the place of the order": { stroke: { mission: area, invalid: false, index: 0 } },
        "a place that will not do": { stroke: { mission: area, invalid: true, index: -1 }, hover: first },
        "another place that will not do": { stroke: { mission: area, invalid: true, index: -1 }, hover: other },
        nothing: { armies: [] },
      };
      let last = new Uint8ClampedArray(0);
      const out = Object.entries(changes).map(([name, change]) => {
        Object.assign(g.hl, base, change);
        window.frame();
        const kept = pixels();
        const same = (a: Uint8ClampedArray, b: Uint8ClampedArray) => a.length === b.length && a.every((v, i) => v === b[i]);
        const result = { name, changed: !same(kept, last), right: true };
        last = kept;
        r.ordersOf = [];
        window.frame();
        result.right = same(pixels(), kept);
        return result;
      });
      Object.assign(g.hl, was);
      window.frame();
      return out;
    }, home);
    // Nothing to draw leaves the sheet as it was, and unused.
    for (const { name, changed, right } of results) expect({ name, changed, right }).toEqual({ name, changed: name !== "nothing", right: true });
  });

  await test.step("the ground is painted only where it changes, and what changes shows at that tick", async () => {
    await resume(page);
    const seen = { holders: 0, fog: 0 };
    const watched = async (mode: string) => {
      const before = await page.evaluate(() => {
        const g = window.sandtable;
        window.frame();
        return { tick: g.store.tick, look: g.store.provinces.map((p) => [p.controller, p.visible]) };
      });
      await page.waitForFunction((t) => window.sandtable.store.tick >= t + 12, before.tick);
      const wrong = await stale(page);
      expect(wrong.ground, `${mode} ground`).toBeLessThan(ROUGH);
      expect(wrong.orders, `${mode} operations`).toBe(0);
      const after = await page.evaluate(() => window.sandtable.store.provinces.map((p) => [p.controller, p.visible]));
      after.forEach(([holder, visible], i) => {
        if (holder !== before.look[i][0]) seen.holders++;
        if (visible !== before.look[i][1]) seen.fog++;
      });
    };
    for (const [mode, at, cell] of [["political", null, 0], ["economy", null, 0], ["terrain", null, 0], ["political", 1, 60], ["economy", 1, 60]] as const) {
      await page.locator(`.mapmodes button[data-mode="${mode}"]`).click();
      const front = at === null ? null : await page.evaluate(() => {
        const { store } = window.sandtable;
        const ashore = store.divisions.filter((d) => store.static!.passable(d.province));
        return (ashore.find((d) => d.own && d.path.length) ?? ashore[0]).province;
      });
      await look(page, front, cell);
      for (let round = 0; round < 3; round++) await watched(mode);
    }
    // Land did change hands and come into sight while it was looked at. How soon goes by how far the war is: it is watched on,
    // each time with the same demands.
    for (let more = 0; more < 25 && (seen.holders <= 5 || seen.fog <= 5); more++) await watched("economy");
    expect(seen.holders).toBeGreaterThan(5);
    expect(seen.fog).toBeGreaterThan(5);
    await page.locator('.mapmodes button[data-mode="political"]').click();
  });

  await test.step("a drag while the match runs copies the ground instead of painting it", async () => {
    await look(page, await largestFactory(page, 4), 30);
    const map = (await page.locator("canvas.map").boundingBox())!;
    const mid = { x: map.x + map.width / 2, y: map.y + map.height / 2 };
    await page.evaluate(() => {
      const r = window.frame();
      const { draw } = r;
      const shares: number[] = ((window as unknown as { shares: number[] }).shares = []);
      r.draw = (...args) => {
        const out = draw.apply(r, args);
        shares.push(r.ground.painted.blocks / r.ground.painted.of);
        return out;
      };
    });
    const view = () => page.evaluate(() => ({ x: window.sandtable.cam.x, y: window.sandtable.cam.y, scale: window.sandtable.cam.scale, tick: window.sandtable.store.tick }));
    const from = await view();
    await page.mouse.move(mid.x, mid.y);
    await page.mouse.down({ button: "middle" });
    for (let i = 1; i <= 40; i++) {
      await page.mouse.move(mid.x + 8 * i, mid.y + 4 * i);
      if (i % 4 === 0) await redrawn(page);
    }
    await page.mouse.up({ button: "middle" });
    const to = await view();
    expect(to.tick).toBeGreaterThan(from.tick);
    expect((from.x - to.x) * from.scale).toBeCloseTo(320, 0);
    expect((from.y - to.y) * from.scale).toBeCloseTo(160, 0);
    const shares = await page.evaluate(() => {
      const r = window.frame() as Partial<Inside>;
      delete r.draw; // the one above
      return (window as unknown as { shares: number[] }).shares;
    });
    expect(shares.length).toBeGreaterThan(10);
    expect(Math.max(...shares)).toBeLessThan(0.75); // never everything: that takes as long as a map without a sheet
    expect([...shares].sort((a, b) => a - b)[shares.length >> 1]).toBeLessThan(0.2);
    expect((await stale(page)).ground).toBeLessThan(ROUGH);

    // The wheel keeps the place under the pointer, and the sharp map follows.
    await page.mouse.move(mid.x, mid.y);
    const under = await page.evaluate((p) => window.sandtable.probe(p.x, p.y).province, mid);
    for (const turn of [-200, -200, 300, -200]) await page.mouse.wheel(0, turn);
    await expect.poll(() => page.evaluate((p) => window.sandtable.probe(p.x, p.y).province, mid)).toBe(under);
    await redrawn(page);
    expect((await stale(page)).ground).toBeLessThan(ROUGH);
  });

  await test.step("a marker is picked while the match runs", async () => {
    await look(page, null);
    const at = await page.evaluate(() => {
      const map = document.querySelector("canvas.map")!.getBoundingClientRect();
      const own = window.frame().boxes.filter((b) => b.hit.own).sort((a, b) => b.w * b.h - a.w * a.h)
        .map((b) => ({ x: map.x + b.x + b.w / 2, y: map.y + b.y + b.h / 2 }));
      return own.find(({ x, y }) => { // not under another one
        const { hit } = window.sandtable.probe(x, y);
        return hit && "stack" in hit && hit.own;
      })!;
    });
    await page.mouse.move(at.x, at.y);
    const tick = await page.evaluate(() => window.sandtable.store.tick);
    await page.mouse.down();
    await page.waitForFunction((t) => window.sandtable.store.tick > t + 1, tick);
    await page.mouse.up(); // once: a press that the ticks break must not be tried again
    expect(await page.evaluate(() => window.sandtable.selected.size)).toBeGreaterThan(0);
    await page.keyboard.press("Escape");
  });

});
