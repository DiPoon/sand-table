// The attack lines in the browser (docs/attack-lines-plan.md section 7, and the
// scene of issue #29's comment): on the generated map, an offensive line from
// the front to the sea fills the ground it will take while it is drawn; a line
// ending in enemy land is refused with an alert; the line is taken and the
// front ends on it; a road out to the sea and back, with the pocket beside it
// set to follow, runs on by itself; "cancel all" stops an army; a division's
// own order is taken back; the other side sees none of it; a line whose end
// the enemy cut before its turn is called off and says so; a line whose
// end lies on ground another army has yet to take waits for it; and the
// enemy's mainland is pointed at and pushed into. Screenshots go to
// test-results/screens.

import { expect, type Page, test } from "@playwright/test";

test.use({ baseURL: "http://127.0.0.1:8097" });

type Pt = { x: number; y: number };

const SHOTS = "test-results/screens";

function g<T>(page: Page, expr: string): Promise<T> {
  return page.evaluate(`(() => { const g = window.sandtable; const A = window.sandtableArea; return ${expr}; })()`) as Promise<T>;
}

async function shot(page: Page, name: string) {
  await page.waitForFunction(() => (window as any).sandtable.drawn);
  await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

/** Removes the toasts already shown, so that a screenshot shows only what the scene is about. */
async function clearToasts(page: Page) {
  await page.evaluate(() => document.querySelectorAll(".toast").forEach((t) => t.remove()));
}

/**
 * Shows these provinces, a few cells around them, as large as the map allows:
 * the camera fits their box, as the map fits the whole map at the start.
 */
async function focus(page: Page, provinces: number[]) {
  await page.evaluate((ids) => {
    const g = (window as any).sandtable;
    const geo = g.geometry;
    const pad = geo.typical * 3;
    const xs = ids.map((p: number) => geo.sites[p].x);
    const ys = ids.map((p: number) => geo.sites[p].y);
    const rect = { x0: Math.min(...xs) - pad, y0: Math.min(...ys) - pad, x1: Math.max(...xs) + pad, y1: Math.max(...ys) + pad };
    g.cam.fit(rect, g.renderer.width, g.renderer.height, 40, geo.typical);
    g.requestDraw();
  }, provinces);
  await page.waitForFunction(() => (window as any).sandtable.drawn);
}

async function joinAs(page: Page, name: string, faction: string) {
  await page.goto("/");
  const button = page.locator(`.faction[data-key="${faction}"]`);
  await expect(button).toBeEnabled();
  await page.getByLabel("이름").fill(name);
  await button.click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
}

async function settled(page: Page, paused: boolean) {
  await page.waitForFunction((v) => {
    const s = (window as any).sandtable.store;
    return s.status?.paused === v && (!v || s.tick === s.status.tick);
  }, paused);
  if (paused) await page.waitForFunction(() => (window as any).sandtable.drawn);
}

async function setPaused(page: Page, paused: boolean) {
  if ((await g<boolean>(page, "g.store.status.paused")) !== paused) await page.keyboard.press("Space");
  await settled(page, paused);
}

async function sitesOf(page: Page, provinces: number[]): Promise<Pt[]> {
  return g<Pt[]>(page, `${JSON.stringify(provinces)}.map(p => g.screenOf(p))`);
}

/** Moves the pointer through the points with steps in between, like a hand. */
async function moveThrough(page: Page, points: Pt[]) {
  for (const p of points) await page.mouse.move(p.x, p.y, { steps: 6 });
}

async function drag(page: Page, points: Pt[]) {
  await page.mouse.move(points[0].x, points[0].y);
  await page.mouse.down();
  await moveThrough(page, points.slice(1));
  await page.mouse.up();
}

/** Orders provinces into a chain: start at one end, then always the nearest one left. */
function chain(pts: Pt[], ids: number[]): number[] {
  const left = ids.map((id, k) => ({ id, p: pts[k] }));
  left.sort((a, b) => a.p.y - b.p.y || a.p.x - b.p.x);
  const out = [left.shift()!];
  while (left.length > 0) {
    const last = out[out.length - 1].p;
    left.sort((a, b) => Math.hypot(a.p.x - last.x, a.p.y - last.y) - Math.hypot(b.p.x - last.x, b.p.y - last.y));
    out.push(left.shift()!);
  }
  return out.map((o) => o.id);
}

/** Selects an army on the bar and draws its front along the contact provinces its divisions stand on. */
async function drawFront(page: Page, army: number) {
  await page.locator(`.army[data-army="${army}"]`).click();
  await page.keyboard.press("f");
  const stand = await g<number[]>(
    page,
    `[...new Set(g.store.armyDivisions(${army}).filter(d => g.store.isContact(1, d.province)).map(d => d.province))]`,
  );
  expect(stand.length).toBeGreaterThan(1);
  await focus(page, stand);
  await drag(page, await sitesOf(page, chain(await sitesOf(page, stand), stand)));
  await page.keyboard.press("f");
}

/**
 * The other side pulls its divisions out of these provinces, back to its
 * capital, and the game runs until none stands in them: the scenes are about the
 * lines, not the fights, and end in a few game days this way.
 */
async function withdraw(a: Page, b: Page, cells: number[]) {
  const moved = await b.evaluate((cells) => {
    const g = (window as any).sandtable;
    const capital = g.store.static.factions[g.store.factionId - 1].capital;
    let n = 0;
    for (const d of g.store.divisions) {
      if (d.own && cells.includes(d.province) && !d.retreating) {
        g.session.move(d.id, capital);
        n++;
      }
    }
    return n;
  }, cells);
  if (moved === 0) return;
  await setPaused(a, false);
  await b.waitForFunction(
    (cells) => (window as any).sandtable.store.divisions.every((d: any) => !d.own || !cells.includes(d.province)),
    cells,
    { timeout: 120_000 },
  );
  await setPaused(a, true);
  await settled(b, true);
}

/** Runs until the condition holds in the page, then pauses both tabs. */
async function runUntil(a: Page, b: Page, condition: string, timeout = 150_000) {
  await setPaused(a, false);
  await a.waitForFunction(`(() => { const g = window.sandtable; return ${condition}; })()`, undefined, { timeout });
  await setPaused(a, true);
  await settled(b, true);
}

// Page-side helpers, defined once per page: the shortest way from a province through ground that
// is not ours to the nearest coast, and the ground a line or pocket would take.
const HELPERS = `
window.t = {
  st: () => window.sandtable.store.static,
  control: () => window.sandtable.store.provinces.map(p => p.controller),
  toSea(from, control) {
    const st = this.st(), f = window.sandtable.store.factionId;
    const prev = new Map([[from, -1]]), queue = [from];
    for (let h = 0; h < queue.length; h++) {
      const here = queue[h];
      if (here !== from && st.provinces[here].coast) {
        const path = [];
        for (let at = here; at !== -1; at = prev.get(at)) path.push(at);
        return path.reverse();
      }
      for (const n of st.neighbours[here]) {
        if (!st.passable(n) || control[n] === f || prev.has(n)) continue;
        prev.set(n, here);
        queue.push(n);
      }
    }
    return null;
  },
  capitals() {
    return this.st().factions.filter(x => x.id !== window.sandtable.store.factionId).map(x => x.capital);
  },
};`;

test.describe.serial("attack lines", () => {
  test("lines that shape the front, roads, pockets, cancel all, and the other side sees nothing", async ({ context }) => {
    test.setTimeout(300_000); // ten scenes on one match
    const a = await context.newPage();
    const b = await context.newPage();
    await joinAs(a, "alice", "bragiatum");
    await joinAs(b, "bob", "zekrildsta");
    await a.locator(".lobby button.primary").click();
    await expect(a.locator(".lobby")).toBeHidden();
    await setPaused(a, true);
    await settled(b, true);
    await a.evaluate(HELPERS);
    await a.locator(".speed", { hasText: "5" }).click();
    // Where the enemy's divisions stand (the other tab sees its own): lines are picked around them,
    // so that every scene ends in a few game days.
    const enemy = async () => b.evaluate(() => (window as any).sandtable.store.divisions.filter((d: any) => d.own).map((d: any) => d.province));
    /** How many of these provinces hold an enemy division. */
    const blockedIn = (cells: number[], blocked: number[]) => cells.filter((p) => blocked.includes(p)).length;

    // ---- 1. A line from the front to the sea fills the ground it will take while it is drawn ----
    await drawFront(a, 1);
    await runUntil(a, b, "g.store.army(1).front.length > 0 && g.store.armyDivisions(1).every(d => d.post >= 0 && d.post === d.province)");
    const blocked1 = await enemy();
    const first = await a.evaluate((blocked) => {
      const w = window as any;
      const g = w.sandtable;
      const control = w.t.control();
      let best: { line: number[]; area: number[]; score: number } | null = null;
      for (const c of g.store.army(1).front) {
        const line = w.t.toSea(c, control);
        if (!line) continue;
        const area = g.previewLine(1, line, false);
        if (!area || area.length < 4 || area.some((p: number) => w.t.capitals().includes(p))) continue;
        const score = area.filter((p: number) => blocked.includes(p)).length * 1000 + area.length;
        if (!best || score < best.score) best = { line, area, score };
      }
      return best;
    }, blocked1);
    expect(first, "a line to the sea").not.toBeNull();
    expect(blockedIn(first!.area, blocked1)).toBeLessThanOrEqual(6);
    await withdraw(a, b, first!.area);
    await focus(a, first!.area);
    await a.keyboard.press("g");
    const firstSites = await sitesOf(a, first!.line);
    await a.mouse.move(firstSites[0].x, firstSites[0].y);
    await a.mouse.down();
    await moveThrough(a, firstSites.slice(1));
    // Still held down: the ground is filled (the preview), not yet sent.
    expect(await g<number[] | null>(a, "g.hl.stroke.area")).not.toBeNull();
    await shot(a, "attack-1-line-preview");
    await a.mouse.up();
    const sent1 = await g<number[]>(a, "g.linesOf(1).stages[0].provinces");
    expect(sent1[0]).toBe(first!.line[0]);
    expect(sent1[sent1.length - 1]).toBe(first!.line[first!.line.length - 1]);

    // ---- 2. A line that ends in enemy land is not drawn, and the alert says why ----
    const open = await a.evaluate(() => {
      const w = window as any;
      const g = w.sandtable;
      const st = w.t.st();
      const control = w.t.control();
      const ours = (p: number) => control[p] === g.store.factionId;
      for (const c of g.store.army(1).front) {
        const line = w.t.toSea(c, control);
        if (!line) continue;
        const k = line.findIndex((p: number, i: number) => i > 0 && !st.provinces[p].coast && !st.neighbours[p].some(ours));
        if (k > 0) return line.slice(0, k + 1);
      }
      return null;
    });
    expect(open).not.toBeNull();
    await focus(a, [...open!, ...first!.area]);
    const openSites = await sitesOf(a, open!);
    await a.mouse.move(openSites[0].x, openSites[0].y);
    await a.mouse.down();
    await moveThrough(a, openSites.slice(1));
    expect(await g<number[] | null>(a, "g.hl.stroke.area")).toBeNull(); // dashed, nothing filled
    await shot(a, "attack-2a-open-line-dragging");
    await a.mouse.up();
    await expect(a.locator(".toast", { hasText: "공세가 끝난 뒤 전선이 끊깁니다" })).toBeVisible();
    expect(await g<number[]>(a, "g.linesOf(1).stages[0].provinces")).toEqual(sent1);
    await shot(a, "attack-2b-open-line-refused");

    // ---- 3. The offensive takes the ground front row by front row; the front ends on the line ----
    await a.keyboard.press("Escape");
    await a.getByRole("button", { name: "공세 시작" }).click();
    await runUntil(a, b, "g.store.army(1).area !== null && g.store.armyDivisions(1).some(d => d.path.length > 0)");
    const area1 = await g<number[]>(a, "g.store.army(1).area");
    await clearToasts(a);
    await focus(a, area1);
    await shot(a, "attack-3a-offensive-running");
    await runUntil(a, b, "g.store.army(1).executing === 1");
    expect(await g<boolean>(a, `${JSON.stringify(area1)}.every(p => g.store.provinces[p].controller === 1)`)).toBe(true);
    expect(await g<number>(a, "g.store.army(1).stages.length")).toBe(0);
    // The front is on the line now: every cell of the line still touching enemy ground is in it.
    expect(
      await g<boolean>(
        a,
        `${JSON.stringify(sent1)}.filter(p => g.store.isContact(1, p)).every(p => g.store.army(1).front.includes(p))`,
      ),
    ).toBe(true);
    await shot(a, "attack-3b-ground-taken");

    // ---- 4. A road out to the sea and back, and the pocket beside it set to follow ----
    await drawFront(a, 2);
    await runUntil(a, b, "g.store.army(2).front.length > 0");
    const blocked4 = await enemy();
    const plan4 = await a.evaluate((blocked) => {
      const w = window as any;
      const g = w.sandtable;
      const A = w.sandtableArea;
      const st = w.t.st();
      const f = g.store.factionId;
      const control = w.t.control();
      let best: { road: number[]; pocket: number; size: number; cells: number[] } | null = null;
      for (const c of g.store.army(2).front) {
        const out = w.t.toSea(c, control);
        if (!out || out.length < 3) continue;
        const road = [...out, ...out.slice(0, -1).reverse()];
        const taken = A.lineArea(st, control, f, road);
        const after = control.slice();
        for (const p of taken) after[p] = f;
        for (const p of out) {
          for (const q of st.neighbours[p]) {
            if (!st.passable(q) || after[q] === f) continue;
            const found = A.pocket(st, after, f, q);
            if (found.kind !== "trapped" || found.area.length < 2 || found.area.length > 30) continue;
            const cells = [...taken, ...found.area];
            const size = cells.filter((x: number) => blocked.includes(x)).length * 1000 + cells.length;
            if (!best || size < best.size) best = { road, pocket: q, size, cells };
          }
        }
      }
      return best;
    }, blocked4);
    expect(plan4, "a road to the sea with a pocket beside it").not.toBeNull();
    await withdraw(a, b, plan4!.cells);
    await clearToasts(a);
    await focus(a, plan4!.cells);
    await a.keyboard.press("g");
    const roadSites = await sitesOf(a, plan4!.road);
    await a.mouse.move(roadSites[0].x, roadSites[0].y);
    await a.mouse.down();
    await moveThrough(a, roadSites.slice(1));
    expect(await g<number[] | null>(a, "g.hl.stroke.area")).not.toBeNull();
    await shot(a, "attack-4a-road-preview");
    await a.mouse.up();
    // The pocket: not trapped yet, but it will be once the road is taken; the tool fills it.
    await a.keyboard.press("r");
    expect(await g<string>(a, `g.pocketPreview(${plan4!.pocket}).kind`)).toBe("trapped");
    const pocketSite = (await sitesOf(a, [plan4!.pocket]))[0];
    await a.mouse.move(pocketSite.x, pocketSite.y, { steps: 4 });
    await shot(a, "attack-4b-pocket-hover");
    await a.mouse.click(pocketSite.x, pocketSite.y);
    expect(await g<string[]>(a, "g.linesOf(2).stages.map(s => s.kind)")).toEqual(["line", "pocket"]);
    await a.keyboard.press("Escape");
    await shot(a, "attack-4c-road-and-pocket-set");

    // ---- 5. The road is taken, then the pocket, without pressing start again ----
    await a.getByRole("button", { name: "공세 시작" }).click();
    await runUntil(a, b, "g.store.army(2).stages.length === 1 && g.store.army(2).stages[0].kind === 'pocket'");
    expect(await g<number>(a, "g.store.army(2).executing")).toBe(2); // still attacking: it goes on by itself
    await expect(a.locator('.army[data-army="2"] .army-exec')).toHaveText("지역 점령");
    await shot(a, "attack-5a-road-taken");
    await runUntil(a, b, "g.store.army(2).executing === 1 && g.store.army(2).stages.length === 0");
    // The road and the whole pocket are ours, and nothing was called off on the way.
    expect(await g<boolean>(a, `${JSON.stringify(plan4!.cells)}.every(p => g.store.provinces[p].controller === 1)`)).toBe(true);
    expect(await g<number>(a, "g.store.army(2).notice")).toBe(0);
    await shot(a, "attack-5b-pocket-taken");

    // ---- 6. Cancel all while it runs: the lines go at once, the divisions stop after the delay ----
    await drawFront(a, 3);
    await runUntil(a, b, "g.store.army(3).front.length > 0 && g.store.armyDivisions(3).every(d => d.post >= 0 && d.post === d.province)");
    const next = await a.evaluate(() => {
      const w = window as any;
      const g = w.sandtable;
      const control = w.t.control();
      let best: { line: number[]; area: number[] } | null = null;
      for (const c of g.store.army(3).front) {
        const line = w.t.toSea(c, control);
        if (!line || line.length < 3) continue;
        const area = g.previewLine(3, line, false);
        if (area && area.length >= 3 && (!best || area.length < best.area.length)) best = { line, area };
      }
      return best;
    });
    expect(next, "a line for army 3").not.toBeNull();
    await withdraw(a, b, next!.area);
    await clearToasts(a);
    await focus(a, [...next!.line, ...next!.area]);
    await a.keyboard.press("g");
    await drag(a, await sitesOf(a, next!.line));
    await a.keyboard.press("Escape");
    await a.getByRole("button", { name: "공세 시작" }).click();
    await runUntil(a, b, "g.store.army(3).area !== null && g.store.armyDivisions(3).some(d => d.path.length > 0)");
    await setPaused(a, false);
    await a.getByRole("button", { name: "전부 취소" }).click();
    expect(await g<number[]>(a, "[g.linesOf(3).front, g.linesOf(3).stages, g.linesOf(3).fallback].map(x => x.length)")).toEqual([0, 0, 0]);
    await setPaused(a, true);
    await settled(b, true);
    await shot(a, "attack-6a-cancelled");
    await runUntil(a, b, "g.store.tick >= g.store.army(3).readyTick && g.store.army(3).front.length === 0");
    expect(await g<boolean>(a, "g.store.armyDivisions(3).every(d => d.retreating || (d.path.length === 0 && d.post === -1))")).toBe(true);
    await shot(a, "attack-6b-stopped");

    // ---- 7. A division's own order taken back: it goes back to its army's post ----
    // The 1st Army still holds its front.
    const d1 = await g<{ id: number; post: number }>(a, "(d => ({ id: d.id, post: d.post }))(g.store.armyDivisions(1).find(d => d.post >= 0))");
    const far = await g<number>(
      a,
      `g.store.provinces.map((p, i) => i).filter(i => g.store.static.passable(i) && g.store.provinces[i].controller === 1 && !g.store.isContact(1, i)).sort((x, y) => Math.hypot(g.store.static.provinces[y].x - g.store.static.provinces[${d1.post}].x, g.store.static.provinces[y].y - g.store.static.provinces[${d1.post}].y) - Math.hypot(g.store.static.provinces[x].x - g.store.static.provinces[${d1.post}].x, g.store.static.provinces[x].y - g.store.static.provinces[${d1.post}].y))[0]`,
    );
    await clearToasts(a);
    await focus(a, [d1.post, far]);
    await a.evaluate((id) => (window as any).sandtable.selectOnly(id), d1.id);
    const farSite = (await sitesOf(a, [far]))[0];
    await a.mouse.click(farSite.x, farSite.y, { button: "right" });
    await runUntil(a, b, `g.store.division(${d1.id}).path.length > 0 && g.store.division(${d1.id}).path[g.store.division(${d1.id}).path.length - 1] === ${far}`);
    await expect(a.locator(".panel .cancel-orders")).toBeVisible();
    await shot(a, "attack-7a-division-sent-away");
    await a.keyboard.press("s");
    await runUntil(a, b, `(d => d.post >= 0 && (d.province === d.post || d.path[d.path.length - 1] === d.post))(g.store.division(${d1.id}))`);
    await shot(a, "attack-7b-division-back-to-post");

    // ---- The other side sees none of it: no army, line, order or ground of ours ----
    expect(await g<number[]>(b, "g.store.armies.map(x => x.id)")).toEqual([4, 5, 6]);
    expect(await g<boolean>(b, "g.store.divisions.filter(d => d.faction === 1).every(d => !d.own && d.army === 0 && d.post === -1)")).toBe(true);
    expect(await g<number>(b, "g.areasOf(1).length + g.areasOf(2).length + g.areasOf(3).length")).toBe(0);
    await shot(b, "attack-7c-other-side");

    // ---- 9. The enemy pushes the cell beside a set line's end: started, the line is called off (issue #29) ----
    // A cell X of ours on the 2nd Army's front with no division of ours in it, an enemy cell S whose
    // only neighbour of ours is X, and an enemy division next to X. The line goes from S to the
    // sea. Before it is started, that enemy division takes X: S's end now lies in enemy land.
    const theirs = await b.evaluate(() =>
      (window as any).sandtable.store.divisions.filter((d: any) => d.own && !d.retreating).map((d: any) => ({ id: d.id, at: d.province })),
    );
    await a.locator('.army[data-army="2"]').click();
    const push = await a.evaluate((theirs: { id: number; at: number }[]) => {
      const w = window as any;
      const g = w.sandtable;
      const A = w.sandtableArea;
      const st = w.t.st();
      const f = g.store.factionId;
      const control = w.t.control();
      const ours = (p: number) => control[p] === f;
      const occupied = new Set(g.store.divisions.filter((d: any) => d.own).flatMap((d: any) => [d.province, ...d.path]));
      for (const x of g.store.army(2).front) {
        if (occupied.has(x)) continue;
        const enemy = theirs.find((d) => st.neighbours[x].includes(d.at) && !ours(d.at));
        if (!enemy) continue;
        for (const sCell of st.neighbours[x]) {
          if (ours(sCell) || !st.passable(sCell) || st.provinces[sCell].coast) continue;
          if (st.neighbours[sCell].filter(ours).length !== 1) continue;
          const line = w.t.toSea(sCell, control);
          if (!line || line.length < 3 || A.checkLine(st, control, f, line)) continue;
          return { x, enemy: enemy.id, line };
        }
      }
      return null;
    }, theirs);
    expect(push, "a cell beside a line's end for the enemy to take").not.toBeNull();
    await clearToasts(a);
    await focus(a, [push!.x, ...push!.line]);
    await a.keyboard.press("g");
    await drag(a, await sitesOf(a, push!.line));
    await a.keyboard.press("Escape");
    await runUntil(a, b, "g.store.army(2).stages.length === 1", 30_000);
    await shot(a, "attack-9a-line-set");
    await b.evaluate(([id, x]) => (window as any).sandtable.session.move(id, x), [push!.enemy, push!.x]);
    await runUntil(a, b, `g.store.provinces[${push!.x}].controller !== 1`, 60_000);
    await shot(a, "attack-9b-enemy-pushed");
    await a.getByRole("button", { name: "공세 시작" }).click();
    await runUntil(a, b, "g.store.army(2).notice === 1", 30_000);
    expect(await g<number>(a, "g.store.army(2).stages.length")).toBe(0);
    expect(await g<number>(a, "g.store.army(2).executing")).toBe(1);
    await expect(a.locator(".toast", { hasText: "계획이 틀어졌습니다" })).toBeVisible();
    await expect(a.locator('.army[data-army="2"] .army-wait')).toHaveText("공세 취소됨: 끝이 떨어짐");
    await shot(a, "attack-9c-called-off");

    // ---- 8. A line whose end lies on ground another army has yet to take waits for it (issue #29) ----
    // Army 2 sets a line to the sea; army 1 sets one that starts inside the ground army 2 will take
    // (taken: the end joins once army 2's line is done). Army 1 alone is started: its end still lies
    // in enemy land, so it holds its front and waits, and says so. Once army 2 has taken the ground,
    // army 1 goes by itself.
    await a.locator('.army[data-army="2"]').click();
    const pair = await a.evaluate(() => {
      const w = window as any;
      const g = w.sandtable;
      const A = w.sandtableArea;
      const st = w.t.st();
      const f = g.store.factionId;
      const control = w.t.control();
      const ours = (p: number) => control[p] === f;
      for (const c of g.store.army(2).front) {
        const line = w.t.toSea(c, control);
        if (!line) continue;
        const area = A.lineArea(st, control, f, line);
        if (A.checkLine(st, control, f, line)) continue;
        const after = control.slice();
        for (const p of area) after[p] = f;
        for (const e of area) {
          if (st.provinces[e].coast || st.neighbours[e].some(ours)) continue;
          const reach = w.t.toSea(e, after);
          if (reach && reach.length >= 2 && !A.checkLine(st, after, f, [e, ...reach.slice(1)])) {
            return { line, area, reach: [e, ...reach.slice(1)] };
          }
        }
      }
      return null;
    });
    expect(pair, "a line for army 2 and one for army 1 that starts in its ground").not.toBeNull();
    await withdraw(a, b, pair!.area);
    await clearToasts(a);
    await focus(a, [...pair!.line, ...pair!.reach]);
    await a.keyboard.press("g");
    await drag(a, await sitesOf(a, pair!.line));
    // Paused, army 2's line is on its way but not applied: what it changes can not be pointed at yet.
    await a.locator('.army[data-army="1"]').click();
    expect(await g<string>(a, `g.pocketPreview(${pair!.reach[0]}).kind`)).toBe("unsettled");
    await runUntil(a, b, "g.store.army(2).stages.length === 1", 30_000);
    await drag(a, await sitesOf(a, pair!.reach));
    await a.keyboard.press("Escape");
    expect(await g<number>(a, "g.linesOf(1).stages.length")).toBe(1);
    await shot(a, "attack-8a-line-set-on-the-other-armys-ground");
    await a.getByRole("button", { name: "공세 시작" }).click();
    await runUntil(a, b, "g.store.army(1).notice === 4", 30_000);
    expect(await g<number>(a, "g.store.army(1).stages.length")).toBe(1);
    await expect(a.locator(".toast", { hasText: "다른 군이 아직 차지하지 않은 땅" })).toBeVisible();
    // The card names the army it waits on (issue #29, "waits that cannot end").
    const other = await g<string>(a, "g.store.army(2).name");
    await expect(a.locator('.army[data-army="1"] .army-wait')).toHaveText(`${other}의 공세를 기다림`);
    await shot(a, "attack-8b-waits-for-the-other-army");
    // Army 2 goes; once its ground reaches army 1's end, army 1 starts by itself.
    await a.locator('.army[data-army="2"]').click();
    await a.getByRole("button", { name: "공세 시작" }).click();
    await runUntil(a, b, "g.store.army(1).notice === 0 && g.store.army(1).area !== null", 150_000);
    await shot(a, "attack-8c-goes-once-joined");

    // ---- 10. The enemy's mainland is pointed at: the whole lump is filled, and the army pushes into it ----
    await drawFront(a, 3);
    await runUntil(a, b, "g.store.army(3).front.length > 0 && g.store.armyDivisions(3).every(d => d.post >= 0 && d.post === d.province)");
    await clearToasts(a);
    await a.keyboard.press("r");
    const capital = await g<number>(a, "window.t.capitals()[0]");
    const lump = await g<{ kind: string; area: number[] }>(a, `g.pocketPreview(${capital})`);
    expect(lump.kind).toBe("mainland");
    expect(lump.area.length).toBeGreaterThan(100);
    await focus(a, lump.area);
    // The province of the lump nearest the capital that no panel covers.
    const at10 = await a.evaluate(
      ([area, capital]) => {
        const g = (window as any).sandtable;
        const sites = g.geometry.sites;
        const far = (p: number) => Math.hypot(sites[p].x - sites[capital as number].x, sites[p].y - sites[capital as number].y);
        for (const p of [...(area as number[])].sort((x, y) => far(x) - far(y))) {
          const s = g.screenOf(p);
          if (document.elementFromPoint(s.x, s.y)?.tagName === "CANVAS") return s as { x: number; y: number };
        }
        return null;
      },
      [lump.area, capital] as [number[], number],
    );
    await a.mouse.move(at10!.x, at10!.y, { steps: 4 });
    expect(await g<number>(a, "g.hl.pocket.area.length")).toBe(lump.area.length);
    await shot(a, "attack-10a-mainland-hover");
    await a.mouse.click(at10!.x, at10!.y);
    expect(await g<string[]>(a, "g.linesOf(3).stages.map(s => s.kind)")).toEqual(["mainland"]);
    await expect(a.locator(".toast.error")).toHaveCount(0);
    await a.keyboard.press("Escape");
    await a.getByRole("button", { name: "점령 시작" }).click();
    // It starts as soon as the order is through: there is nothing to wait for.
    await runUntil(a, b, "g.store.army(3).area !== null", 30_000);
    expect(await g<number>(a, "g.store.army(3).notice")).toBe(0);
    const ground = await g<number[]>(a, "g.store.army(3).area");
    expect(ground).toContain(capital);
    await withdraw(a, b, await g<number[]>(a, "g.store.army(3).front.flatMap(p => g.store.static.neighbours[p]).filter(p => g.store.provinces[p].controller !== 1)"));
    const held = `${JSON.stringify(ground)}.filter(p => g.store.provinces[p].controller === 1).length`;
    await runUntil(a, b, `${held} >= 15`);
    expect(await g<number>(a, "g.store.army(3).executing")).toBe(2);
    await shot(a, "attack-10b-pushes-into-the-mainland");
  });
});
