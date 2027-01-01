// Where the divisions go that the production list raises, on the map of Europe while the match runs:
// Italy has corps on two lands. With none told to receive them they stay at the hub, in no corps.
// They are picked all at once and dragged to a corps. Then two corps receive them, each where its
// divisions can walk to it.
// Screenshots go to test-results/screens.

import { expect, type Page, test } from "@playwright/test";
import { join, pause, resume } from "./army-match";
import { url } from "./ports";

test.use({ baseURL: url(8131), viewport: { width: 1440, height: 860 } });

const ticks = async (page: Page, n: number) => {
  const at = await page.evaluate(() => window.sandtable.store.tick);
  await page.waitForFunction((t) => window.sandtable.store.tick >= t, at + n);
};
const shot = (page: Page, name: string) => page.screenshot({ path: `test-results/screens/receive-${name}.png` });
const card = (page: Page, corps: number) => page.locator(`.army[data-army="${corps}"]`);
const selected = (page: Page) => page.evaluate(() => [...window.sandtable.selected].sort((a, b) => a - b));
/** How many divisions each corps has, and how many are in none. */
const sizes = (page: Page) => page.evaluate(() => {
  const s = window.sandtable.store;
  const own = s.divisions.filter((d) => d.own && !s.isShip(d));
  return { corps: s.corps().map((a) => own.filter((d) => d.army === a.id).length), loose: own.filter((d) => !d.army).length };
});
/** The land that each province of the player is on: what can be walked to over own land. */
const lands = `(() => {
  const s = window.sandtable.store, land = new Map();
  s.provinces.forEach((p, from) => {
    if (!p.own || land.has(from)) return;
    const todo = [from];
    land.set(from, from);
    for (const at of todo) for (const n of s.static.neighbours[at]) {
      if (land.has(n) || !s.provinces[n].own || !s.static.passable(n)) continue;
      land.set(n, from);
      todo.push(n);
    }
  });
  return land;
})()`;
/** The hub with the most divisions in no corps, its divisions, and a point on its land beside the counters. */
const crowded = (page: Page) => page.evaluate(() => {
  const s = window.sandtable.store;
  const at = new Map<number, number[]>();
  for (const d of s.divisions) if (d.own && !d.army && !s.isShip(d)) at.set(d.province, [...(at.get(d.province) ?? []), d.id]);
  const [province, ids] = [...at].sort((a, b) => b[1].length - a[1].length)[0];
  return { province, ids };
});
const open = (page: Page, province: number) => page.evaluate((id) => {
  const g = window.sandtable as unknown as { showProvince(p: number): void; hl: { province: number }; updatePanel(): void };
  g.showProvince(id);
  g.hl.province = id;
  g.updatePanel();
}, province);

/** The middle of what is written in the panel or on a card, near its left. In one go: every tick writes the rows anew. */
const spot = (page: Page, what: string) => page.evaluate((what) => {
  const e = document.querySelector(what)!;
  e.scrollIntoView({ block: "nearest" });
  const { x, y, width, height } = e.getBoundingClientRect();
  return { x: x + Math.min(width / 2, 60), y: y + height / 2 };
}, what);
/** Presses on it and moves on far enough for a drag. The panel may have been scrolled to it just now, and be drawn anew elsewhere. */
const grab = async (page: Page, what: string) => {
  await expect(async () => {
    const { x, y } = await spot(page, what);
    await page.mouse.move(x, y);
    await page.evaluate(() => new Promise(requestAnimationFrame));
    expect(await page.evaluate(([what, x, y]) => !!document.elementFromPoint(x, y)?.closest(what), [what, x, y] as const)).toBe(true);
  }).toPass({ timeout: 10_000 });
  const { x, y } = await spot(page, what);
  await page.mouse.down();
  await page.mouse.move(x - 50, y + 40, { steps: 4 });
};
/** Drags it to the card of a corps by hand, and says which divisions went along. */
const dragTo = async (page: Page, what: string, corps: number) => {
  await grab(page, what);
  const ids = await selected(page);
  const to = await spot(page, `.army[data-army="${corps}"]`); // where it is by now: the cards move as a corps is let go
  await page.mouse.move(to.x, to.y, { steps: 6 });
  await expect(card(page, corps)).toHaveClass(/drop/);
  await page.mouse.up();
  return ids;
};
/** Drags the button for all that are in the province to a corps. Says which divisions the panel showed as it was pressed, and which went along. */
const dragAll = async (page: Page, corps: number) => {
  await page.evaluate(() => window.addEventListener("pointerdown", () => {
    const own = window.sandtable.store.divisions.filter((d) => d.own);
    const rows = [...document.querySelectorAll<HTMLElement>(".panel .divlist li.own")];
    (window as unknown as { shown: (number | undefined)[] }).shown = rows.map((li) => own.find((d) => d.name === li.title)?.id);
  }, { capture: true, once: true }));
  const dragged = await dragTo(page, ".pick-here", corps);
  return { dragged, shown: await page.evaluate(() => (window as unknown as { shown: number[] }).shown.sort((a, b) => a - b)) };
};
const row = async (page: Page, id: number) => `.panel .divlist li.own[title="${await page.evaluate((id) => window.sandtable.store.division(id)!.name, id)}"]`;
/** The corps that these divisions are in, or were just put in. */
const corpsOf = (page: Page, ids: number[]) => page.evaluate((ids) => {
  const { store } = window.sandtable;
  return ids.map((id) => store.plans.corpsOf(store.division(id)!));
}, ids);
/** The province where the most divisions of the player stand, whatever corps they are in. One on the march would leave. */
const stack = (page: Page, least: number) => page.evaluate((least) => {
  const s = window.sandtable.store;
  const at = new Map<number, number[]>();
  for (const d of s.divisions) if (d.own && !d.retreating && !d.path.length && !s.isShip(d)) at.set(d.province, [...(at.get(d.province) ?? []), d.id]);
  const [province, ids] = [...at].sort((a, b) => b[1].length - a[1].length)[0];
  if (ids.length < least) throw new Error(`only ${ids.length} divisions in one province`);
  return { province, ids };
}, least);

test("new divisions wait in no corps, or go to the corps the player picks", async ({ page }) => {
  test.setTimeout(240_000);
  await join(page, "alice", "italy");
  await page.locator(".lobby button.primary").click();
  await expect(page.locator(".lobby")).toBeHidden();
  await page.locator(".speed", { hasText: "5" }).click();
  await page.locator('.mapmodes button[data-mode="economy"]').click();
  const raising = page.locator(".claims li[data-line]", { hasText: "사단 창설" }).first();
  const before = await sizes(page);

  await test.step("with no corps to receive them they stay at the hub, and the line says so", async () => {
    await raising.locator("input.switch").click();
    await expect(raising).toContainText("군단에 넣지 않고 허브에 둡니다");
    if (await page.locator(".pause").getAttribute("data-paused") === "true") await resume(page);
    await page.waitForFunction(() => {
      const at = new Map<number, number>();
      const s = window.sandtable.store;
      for (const d of s.divisions) if (d.own && !d.army && !s.isShip(d)) at.set(d.province, (at.get(d.province) ?? 0) + 1);
      return Math.max(...at.values()) >= 2 && at.size >= 2;
    }, null, { timeout: 120_000 });
    const now = await sizes(page);
    expect(now.corps).toEqual(before.corps);
    await shot(page, "1-loose");
    // Once the card of those in no corps is picked the map says where they are, and covers neither the counters there nor another
    // mark. Without it the map is as ever.
    const marked = () => page.evaluate(() => (window.sandtable as unknown as { renderer: { loose: unknown[] } }).renderer.loose.length);
    expect(await marked()).toBe(0);
    await page.locator(".army.loose").click();
    await expect.poll(marked).toBeGreaterThan(0);
    // Around the hub with the fewest divisions, the same all the way in: a mark that finds no room is left out, and there it has some.
    const quiet = await page.evaluate(() => {
      const s = window.sandtable.store;
      const hubs = s.divisions.filter((d) => d.own && !d.army && s.provinces[d.province].hub > 0).map((d) => d.province);
      return hubs.reduce((a, b) => (s.divisionsIn(b).length < s.divisionsIn(a).length ? b : a));
    });
    for (const mode of ["political", "economy"]) {
      await page.locator(`.mapmodes button[data-mode="${mode}"]`).click();
      for (const closer of [0, -600, -600]) {
        const at = await page.evaluate((p) => window.sandtable.screenOf(p)!, quiet);
        if (closer) {
          await page.mouse.move(at.x, at.y);
          await page.mouse.wheel(0, closer);
          await page.waitForFunction(() => window.sandtable.drawn);
        }
        const { marks, covered } = await page.evaluate(() => {
          type Box = { x: number; y: number; w: number; h: number };
          const r = (window.sandtable as unknown as { renderer: { loose: Box[]; boxes: Box[] } }).renderer;
          const over = (m: Box, b: Box) => Math.abs(m.x - b.x) < (m.w + b.w) / 2 && Math.abs(m.y - b.y) < (m.h + b.h) / 2;
          const counters = r.boxes.map((b) => ({ ...b, x: b.x + b.w / 2, y: b.y + b.h / 2 }));
          return { marks: r.loose.length, covered: r.loose.filter((m, i) => [...counters, ...r.loose.slice(i + 1)].some((b) => over(m, b))).length };
        });
        expect(marks, `${mode} ${closer}`).toBeGreaterThan(0);
        expect(covered, `${mode} ${closer}`).toBe(0);
        await shot(page, `loose-${mode}-${closer}`);
      }
      await page.mouse.wheel(0, 1200);
    }
    await page.keyboard.press("Escape");
    await expect.poll(marked).toBe(0);
  });

  await test.step("all that are in a province are picked at once, and dragged to a corps while the match runs", async () => {
    await page.locator('.mapmodes button[data-mode="political"]').click();
    const { province, ids } = await crowded(page);
    await open(page, province);
    const all = page.locator(".pick-here");
    await expect(all).toContainText("모두 고르기");
    await all.click();
    expect((await selected(page)).filter((id) => ids.includes(id))).toEqual(ids);
    await expect(all).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".panel h2").first()).toBeVisible(); // the province stays open

    const [corps] = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
    const was = (await sizes(page)).corps[0];
    // Some that stand there may be of that corps already.
    const joining = (await corpsOf(page, await selected(page))).filter((army) => army !== corps).length;
    expect(joining).toBeGreaterThanOrEqual(2);
    // In one go: every tick writes the rows anew.
    const [from, to] = await page.evaluate((corps) => [".panel .divlist li.own", `.army[data-army="${corps}"]`].map((selector) => {
      const { x, y } = document.querySelector(selector)!.getBoundingClientRect();
      return { x, y };
    }), corps);
    await page.mouse.move(from.x + 60, from.y + 10);
    await page.mouse.down();
    await page.mouse.move(from.x - 60, from.y + 60, { steps: 3 });
    await expect(page.locator(".roster-drag")).toHaveText(`사단 ${(await selected(page)).length}`);
    await ticks(page, 6);
    await page.mouse.move(to.x + 30, to.y + 20, { steps: 5 });
    await expect(card(page, corps)).toHaveClass(/drop/);
    await ticks(page, 6);
    await page.mouse.up();
    const moved = await selected(page);
    await expect.poll(async () => (await sizes(page)).corps[0]).toBe(was + joining);
    expect(moved.length).toBeGreaterThanOrEqual(2);
  });

  await test.step("with Shift those of another province are added", async () => {
    await page.keyboard.press("Escape");
    await pause(page);
    const [a, b] = await page.evaluate(() => {
      // Two provinces with own divisions, whose counters leave some of the land free.
      const g = window.sandtable, s = g.store;
      const own = [...new Set(s.divisions.filter((d) => d.own && !s.isShip(d)).map((d) => d.province))];
      return own.slice(0, 2).map((p) => [p, s.divisionsIn(p).filter((d) => d.own).map((d) => d.id)] as const);
    });
    await open(page, a[0]);
    if (await page.locator(".pick-here").count()) await page.locator(".pick-here").click();
    else await page.locator(".panel .divlist li.own").first().click();
    expect(await selected(page)).toEqual([...a[1]].sort((x, y) => x - y));
    // On its land, not on a counter: the click asks the map what is there.
    await page.evaluate((id) => {
      const g = window.sandtable as unknown as { click(p: { x: number; y: number }, add: boolean): void; pressed: unknown; aim(p: unknown): number };
      const aim = g.aim;
      g.aim = () => id;
      g.pressed = null;
      g.click({ x: 5, y: 5 }, true);
      g.aim = aim;
    }, b[0]);
    expect(await selected(page)).toEqual([...a[1], ...b[1]].sort((x, y) => x - y));
    await page.keyboard.press("Escape");
    await resume(page);
  });

  await test.step("corps that receive them say so, and each gets only what can walk to it", async () => {
    const homes = await page.evaluate(`(() => {
      const s = window.sandtable.store, land = ${lands};
      const of = (id) => { const n = new Map(); for (const d of s.divisions) if (d.own && d.army === id) { const l = land.get(d.province); n.set(l, (n.get(l) ?? 0) + 1); } return [...n].sort((a, b) => b[1] - a[1])[0][0]; };
      return s.corps().map((a) => [a.id, of(a.id)]);
    })()`) as [number, number][];
    const first = homes[0];
    const overseas = homes.find(([, land]) => land !== first[1])!;
    expect(overseas, "a corps on another land").toBeTruthy();
    const size = await sizes(page);
    for (const [corps] of [first, overseas]) {
      await card(page, corps).click();
      const receive = page.locator(".corps-tools .receive");
      await expect(receive).toHaveAttribute("aria-pressed", "false");
      await receive.click();
      await expect(receive).toHaveAttribute("aria-pressed", "true");
      await expect(card(page, corps).locator(".army-receives")).toHaveText("새 사단");
    }
    await page.keyboard.press("Escape");
    await page.locator('.mapmodes button[data-mode="economy"]').click();
    await expect(raising).not.toContainText("군단에 넣지 않고");
    await shot(page, "2-receive");
    const wrong = new Set<string>();
    await expect.poll(async () => {
      const works = await page.evaluate(`(() => { const s = window.sandtable.store, land = ${lands}; return s.works.filter((w) => w.kind === 4 && w.army).map((w) => [w.army, land.get(w.province)]); })()`) as [number, number][];
      for (const [army, land] of works) if (homes.find(([id]) => id === army)![1] !== land) wrong.add(`${army} at ${land}`);
      const now = await sizes(page);
      return now.corps[0] > size.corps[0] || now.corps[homes.indexOf(overseas)] > size.corps[homes.indexOf(overseas)];
    }, { timeout: 120_000, intervals: [100] }).toBe(true);
    expect([...wrong]).toEqual([]);
    const now = await sizes(page);
    const others = homes.flatMap((h, i) => (h === first || h === overseas ? [] : [i]));
    expect(others.map((i) => now.corps[i])).toEqual(others.map((i) => size.corps[i]));
  });

  await test.step("they go on receiving after a reload, and what keeps one from it is told on its card", async () => {
    await page.reload();
    await page.waitForFunction(() => window.sandtable?.store.joined);
    await expect(page.locator(".army-receives")).toHaveCount(2);
    if (await page.locator(".pause").getAttribute("data-paused") !== "true") await pause(page); // it stops when its only player leaves
    const blocked = page.locator(".army-receives.blocked");
    for (const [progress, why] of [[5, /허브가 없습니다/], [12, /먼저 모으는 칸/]] as const) { // NO_HUB, GATHERING
      await page.evaluate((progress) => {
        const g = window.sandtable as unknown as { store: { production: { receivers: { progress: number }[] } }; updateArmies(): void };
        g.store.production.receivers[0].progress = progress;
        g.updateArmies();
      }, progress);
      await expect(blocked).toHaveText("새 사단 막힘");
      await expect(blocked).toHaveAttribute("title", why);
    }
  });
});

/** Italy again, in the match that is running. */
const back = async (page: Page) => {
  await join(page, "alice", "italy");
  const start = page.locator(".lobby button.primary");
  if (await start.isVisible()) await start.click(); // when a check runs alone
  await expect(page.locator(".lobby")).toBeHidden();
};
/** Does it in a match that is paused, and in one that runs: there every tick writes the panel anew. */
const bothWays = async (page: Page, what: () => Promise<void>) => {
  for (const flowing of [false, true]) {
    await test.step(flowing ? "while the match runs" : "paused", async () => {
      await page.keyboard.press("Escape");
      if ((await page.locator(".pause").getAttribute("data-paused") === "true") === flowing) await (flowing ? resume : pause)(page);
      await what();
    });
  }
};

test("one row after another is dragged from the panel of a province to a corps", async ({ page }) => {
  await back(page);
  await bothWays(page, async () => {
    const { province, ids } = await stack(page, 2);
    await open(page, province);
    const corps = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
    for (const [i, id] of [...ids, ...ids].slice(0, 5).entries()) {
      const [now] = await corpsOf(page, [id]);
      const to = corps.find((c) => c !== now && c !== corps[i % corps.length])!;
      expect(await dragTo(page, await row(page, id), to), `drag ${i + 1}`).toEqual([id]);
      await expect.poll(() => corpsOf(page, [id]), `drag ${i + 1}`).toEqual([to]);
    }
  });
});

test("a click counts after a drag that the browser took away", async ({ page }) => {
  await back(page);
  await bothWays(page, async () => {
    const { province, ids } = await stack(page, 2);
    await open(page, province);
    await grab(page, await row(page, ids[0]));
    await expect(page.locator(".roster-drag")).toBeVisible();
    // As when it begins a drag of its own: the pointer is cancelled, and its release never comes.
    await page.evaluate(() => {
      window.addEventListener("pointerup", (e) => e.stopImmediatePropagation(), { capture: true, once: true });
      window.dispatchEvent(new PointerEvent("pointercancel", { pointerId: 1 }));
    });
    await expect(page.locator(".roster-drag")).toHaveCount(0);
    await page.mouse.move(700, 430);
    await page.mouse.up();
    const paused = await page.locator(".pause").getAttribute("data-paused");
    await page.locator(".pause").click();
    await expect(page.locator(".pause")).not.toHaveAttribute("data-paused", paused!);
    await page.locator(".pause").click();
    await expect(page.locator(".pause")).toHaveAttribute("data-paused", paused!);
  });
});

test("with a corps picked, a row and the button drag the divisions of others", async ({ page }) => {
  await back(page);
  await bothWays(page, async () => {
    const { province, ids } = await stack(page, 2);
    const corps = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
    const home = await corpsOf(page, ids);
    // The first is of another corps, and so are most of the rest.
    const [picked] = corps.filter((c) => c !== home[0]).sort((a, b) => home.filter((c) => c === a).length - home.filter((c) => c === b).length);
    const pick = async () => {
      await page.keyboard.press("Escape");
      await card(page, picked).click();
      // As a click on its land does: the corps stays picked.
      await page.evaluate((id) => {
        const g = window.sandtable as unknown as { hl: { province: number }; updatePanel(): void };
        g.hl.province = id;
        g.updatePanel();
      }, province);
      expect(await page.evaluate(() => (window.sandtable as unknown as { army: number }).army)).toBe(picked);
    };
    await pick();
    expect(await dragTo(page, await row(page, ids[0]), picked)).toEqual([ids[0]]);
    await expect.poll(() => corpsOf(page, [ids[0]])).toEqual([picked]);
    await expect(page.locator(".pick-here")).toBeVisible(); // the province stays open
    await pick();
    // One of them is of the picked corps by now, the others are not.
    expect(new Set(await corpsOf(page, ids)).size).toBeGreaterThan(1);
    const to = corps.find((c) => c !== picked)!;
    // All that the panel shows go along. While the match runs it is written a few times a second only: one that has just come may
    // not be in it yet, and one that has just gone may still be.
    const { dragged, shown } = await dragAll(page, to);
    expect(shown.length).toBeGreaterThan(1);
    expect(dragged).toEqual(shown);
    await expect.poll(() => corpsOf(page, dragged)).toEqual(dragged.map(() => to));
  });
});

test("in a low window the panel leaves the cards of the corps free, and divisions are dragged to them", async ({ page }) => {
  test.setTimeout(120_000);
  await back(page);
  // It has stopped already if nobody was in it for a while.
  if (await page.locator(".pause").getAttribute("data-paused") === "false") await pause(page);
  // Nine corps: their cards reach under the panel.
  const alone = await page.evaluate(() => {
    const { store } = window.sandtable;
    return store.divisions.filter((d) => d.own && !d.retreating && !store.isShip(d)).slice(0, 9 - store.corps().length).map((d) => d.id);
  });
  for (const [i, id] of alone.entries()) {
    await page.evaluate((id) => {
      const { selected } = window.sandtable;
      selected.clear();
      selected.add(id);
    }, id);
    await page.keyboard.press(`Control+${9 - alone.length + 1 + i}`);
  }
  await resume(page);
  await page.waitForFunction(() => window.sandtable.store.corps().filter((a) => a.id > 0).length === 9);
  const corps = await page.evaluate(() => window.sandtable.store.corps().map((a) => a.id));
  await page.evaluate(() => {
    const seen = window as unknown as { cancelled: number };
    seen.cancelled = 0;
    document.querySelector(".panel .cancel-orders")!.addEventListener("click", () => seen.cancelled++);
  });
  /** Shows a province where divisions stand and picks these. The match is paused. */
  const show = async (width: number, height: number, at: number) => {
    await page.setViewportSize({ width, height });
    await page.keyboard.press("Escape");
    await open(page, at);
    await page.locator(".pick-here").click();
    await expect(page.locator(".panel .cancel-orders")).toBeVisible();
  };
  const parts = () => page.evaluate(() => [...document.querySelectorAll(".panel, .panel-head, .site-controls, .pick-here, .panel-here, .panel-body, .assign, .cancel-orders")].map((e) => {
    const { x, y, width, height } = e.getBoundingClientRect();
    return [e.className, x, y, width, height];
  }));

  await test.step("where there is room every part is where it was without this", async () => {
    await pause(page);
    // A port has more in it than other provinces, and takes a higher window. Where divisions stand differs from match to
    // match: in the view of the page two are put there, and back.
    for (const [port, height] of [[false, 860], [true, 960]] as const) {
      const { at, moved } = await page.evaluate((port) => {
        const s = window.sandtable.store;
        const at = s.provinces.findIndex((p, id) => p.own && p.factory > 0 && p.hub > 0 && s.isPort(id) === port);
        const two = s.divisions.filter((d) => d.own && !s.isShip(d) && !d.retreating && !d.path.length && d.province !== at).slice(0, 2);
        const moved = two.map((d) => [d.id, d.province]);
        for (const d of two) d.province = at;
        return { at, moved };
      }, port);
      await show(1440, height, at);
      await expect(page.locator(".panel .raise-ship")).toBeVisible({ visible: port });
      expect(await page.locator(".panel").evaluate((e) => e.scrollHeight - e.clientHeight), port ? "a port" : "no port").toBe(0);
      const now = await parts();
      const before = await page.addStyleTag({ content: ".panel { overflow: visible } .panel .division-controls { position: static; margin: 12px 0 0; padding: 0 }" });
      expect(await parts()).toEqual(now);
      await before.evaluate((e) => (e as Element).remove());
      await shot(page, `panel-1440${port ? "-port" : ""}`);
      if (port) {
        // How many ships takes no room from the button beside it: that stays one line.
        const [ship, raise] = await page.evaluate(() => [".raise-ship", ".raise-button"].map((e) => document.querySelector(`.panel ${e}`)!.getBoundingClientRect().height));
        expect(ship).toBeLessThan(1.4 * raise);
      }
      await page.evaluate((moved) => { for (const [id, province] of moved) window.sandtable.store.division(id)!.province = province; }, moved);
    }
  });

  // A port with a factory has all that can be in the panel. Where divisions stand differs from match to match, and some are
  // dragged from there while the match runs: the two nearest are sent, however many are there already.
  const port = await page.evaluate(() => {
    const s = window.sandtable.store;
    return s.provinces.findIndex((p, id) => p.own && p.factory > 0 && p.hub > 0 && s.isPort(id));
  });
  await test.step("two divisions go to a port", async () => {
    const two = await page.evaluate((port) => {
      const { store: s, session } = window.sandtable;
      const steps = new Map([[port, 0]]);
      for (const [at, n] of steps) for (const next of s.static!.neighbours[at]) {
        if (!steps.has(next) && s.provinces[next].own && s.static!.passable(next)) steps.set(next, n + 1);
      }
      const far = (d: { province: number }) => steps.get(d.province) ?? Infinity;
      const two = s.divisions.filter((d) => d.own && !s.isShip(d) && !d.retreating && far(d) < Infinity).sort((a, b) => far(a) - far(b) || a.id - b.id).slice(0, 2);
      for (const d of two) session.move(d.id, port);
      return two.map((d) => d.id);
    }, port);
    expect(two).toHaveLength(2);
    await resume(page);
    await page.waitForFunction(([port, two]) => two.every((id) => {
      const d = window.sandtable.store.division(id)!;
      return d.province === port && !d.path.length;
    }), [port, two] as const, { timeout: 60_000 });
    await pause(page);
  });

  await test.step("where there is none it ends above the cards, with what the divisions can be told in view", async () => {
    for (const [width, height] of [[1024, 768], [1100, 760], [1280, 720], [1366, 768]]) {
      await show(width, height, port);
      expect(await page.locator(".panel").evaluate((e) => e.scrollHeight - e.clientHeight), `${width}: more than there is room for`).toBeGreaterThan(0);
      const [end, cancel, bar] = await page.evaluate(() => [".panel", ".panel .cancel-orders", ".armybar"].map((e) => document.querySelector(e)!.getBoundingClientRect()).map((b, i) => (i < 2 ? b.bottom : b.top)));
      expect(cancel, `${width}`).toBeLessThan(end);
      expect(end, `${width}`).toBeLessThan(bar);
      // The rest is reached by scrolling.
      await page.locator(".panel-body").evaluate((e) => e.scrollIntoView({ block: "nearest" }));
      const [body, controls] = await page.evaluate(() => [document.querySelector(".panel-body")!.getBoundingClientRect().bottom, document.querySelector(".division-controls")!.getBoundingClientRect().top]);
      expect(body, `${width}`).toBeLessThanOrEqual(controls + 1);
      await shot(page, `panel-${width}`);
    }
  });

  await test.step("while the match runs all of a province go to the cards that the panel reached over", async () => {
    for (const [width, height] of [[1024, 768], [1100, 760]]) {
      for (const place of [7, 8, 9]) {
        await show(width, height, port);
        await resume(page);
        const ids = await dragTo(page, ".pick-here", corps[place - 1]);
        expect(ids.length).toBeGreaterThanOrEqual(2);
        await expect.poll(() => corpsOf(page, ids), `${width}: to the ${place}th`).toEqual(ids.map(() => corps[place - 1]));
        await pause(page);
      }
    }
    expect(await page.evaluate(() => (window as unknown as { cancelled: number }).cancelled)).toBe(0);
  });
});
