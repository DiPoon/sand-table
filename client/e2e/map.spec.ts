// The generated map, on its own server (see playwright.config.ts).
import { expect, test, type Page } from "@playwright/test";

test.skip(!!process.env.SANDTABLE_URL, "needs the generated map on its own server");
test.use({ baseURL: "http://127.0.0.1:8092" });

/**
 * Waits until the camera has stopped and the frame showing it is drawn: hit
 * tests use the counters as last drawn. Every camera move asks for a frame.
 */
async function viewDrawn(page: Page) {
  await page.waitForFunction(() => {
    const w = window as any;
    const view = `${w.sandtable.cam.x},${w.sandtable.cam.y},${w.sandtable.cam.scale}`;
    w.stillFor = view === w.lastView ? (w.stillFor ?? 0) + 1 : 0;
    w.lastView = view;
    return w.stillFor >= 2 && w.sandtable.drawn;
  });
}

test("the client's cells touch exactly where the server's provinces are adjacent", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("mapper");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);

  const r = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const st = g.store.static;
    const geo = g.geometry;
    const passable = (i: number) => st.terrains[st.provinces[i].terrain].passable;
    const key = (a: number, b: number) => (a < b ? `${a},${b}` : `${b},${a}`);
    const edges = new Set<string>(st.edges.map((e: any) => key(e.a, e.b)));
    const border = new Map<string, number>();
    for (const b of geo.borders) {
      if (b.q >= 0) border.set(key(b.p, b.q), Math.hypot(b.a.x - b.b.x, b.a.y - b.b.y));
    }
    // Every edge is a shared border on screen, and every land border longer
    // than a corner is an edge. The generator's threshold is spacing / 40,
    // 1 km for the committed map's 40 km; these are half and 1.5 times that.
    const missing = [...edges].filter((k) => !((border.get(k) ?? 0) > 0.5));
    const extra = [...border].filter(([k, len]) => {
      const [a, b] = k.split(",").map(Number);
      return passable(a) && passable(b) && len > 1.5 && !edges.has(k);
    });
    return { provinces: st.provinces.length, states: st.states.length, edges: edges.size, missing, extra: extra.map(([k]) => k) };
  });
  console.log(`${r.provinces} provinces, ${r.states} states, ${r.edges} edges`);
  expect(r.provinces).toBeGreaterThan(1000);
  expect(r.missing).toEqual([]);
  expect(r.extra).toEqual([]);
});

test("map modes switch and a province shows its state and victory points", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("mapper");
  await page.locator(`.faction[data-key="${info.factions[1].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
  await page.evaluate(() => ((document.querySelector(".lobby") as HTMLElement).style.display = "none"));

  for (const label of ["지형", "주", "정치"]) {
    await page.locator(".mapmodes button", { hasText: label }).click();
    await expect(page.locator(".mapmodes button", { hasText: label })).toHaveAttribute("aria-pressed", "true");
  }
  // Zoom in on this faction's capital and click a spot in its cell that no
  // counter covers: a click on a counter would select the division instead.
  const capital = await page.evaluate(() => {
    const g = (window as any).sandtable;
    return g.store.static.faction(g.store.factionId).capital as number;
  });
  const c = await page.evaluate((p) => (window as any).sandtable.screenOf(p), capital);
  await page.mouse.move(c.x, c.y);
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -300);
  await viewDrawn(page);
  const at = await page.evaluate((cap) => {
    const g = (window as any).sandtable;
    const s = g.screenOf(cap);
    const cell = g.geometry.spacing[cap] * g.cam.scale;
    for (let r = 0.1; r <= 0.45; r += 0.05) {
      for (let k = 0; k < 16; k++) {
        const p = { x: s.x + Math.cos((k * Math.PI) / 8) * r * cell, y: s.y + Math.sin((k * Math.PI) / 8) * r * cell };
        const hit = g.probe(p.x, p.y);
        if (hit.province === cap && !hit.hit) return p;
      }
    }
    return null;
  }, capital);
  expect(at).not.toBeNull();
  await page.mouse.click(at!.x, at!.y);
  await expect(page.locator(".panel")).toContainText("주");
  await expect(page.locator(".panel")).toContainText("승점");
  await expect(page.locator(".panel")).toContainText("의 수도");
});

test("an unnamed sea cell is called by its terrain, not an internal key", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("sailor");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
  await page.evaluate(() => ((document.querySelector(".lobby") as HTMLElement).style.display = "none"));
  // A sea cell on screen, away from the corners where the panels sit.
  const at = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const st = g.store.static;
    for (let i = 0; i < st.provinces.length; i++) {
      const p = st.provinces[i];
      if (p.name || st.terrains[p.terrain].key !== "sea") continue;
      const s = g.screenOf(i);
      if (s.x > 300 && s.x < 700 && s.y > 120 && s.y < 640 && g.probe(s.x, s.y).province === i) return s;
    }
    return null;
  });
  expect(at).not.toBeNull();
  await page.mouse.click(at!.x, at!.y);
  await expect(page.locator(".panel h2")).toHaveText("Sea");
  // Water is never in sight on a generated map, and has nothing to hide.
  await expect(page.locator(".panel")).not.toContainText("시야 밖");
});

test("zoomed in, only provinces near the screen are labelled and marked", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("zoomer");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  const n = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const r = g.renderer;
    const st = g.store.static;
    // Zoom on the middle until a typical cell is 90 px: names and VP numbers show.
    g.cam.zoomAt({ x: r.width / 2, y: r.height / 2 }, 90 / (r.typical * g.cam.scale));
    // Count, over one frame, the labels measured and the VP squares drawn.
    const proto = CanvasRenderingContext2D.prototype;
    const measure = proto.measureText;
    const rect = proto.rect;
    let labels = 0;
    let squares = 0;
    proto.measureText = function (t: string) {
      labels++;
      return measure.call(this, t);
    };
    proto.rect = function (...a: [number, number, number, number]) {
      squares++;
      return rect.apply(this, a);
    };
    try {
      r.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      proto.measureText = measure;
      proto.rect = rect;
    }
    // Provinces whose site is within two cells of the screen, generously.
    let land = 0;
    let near = 0;
    let vp = 0;
    let vpNear = 0;
    st.provinces.forEach((p: any, i: number) => {
      const cell = g.geometry.spacing[i] * g.cam.scale;
      const s = g.cam.toScreen(g.geometry.sites[i]);
      const pad = 2 * cell + 32;
      const close = s.x > -pad && s.y > -pad && s.x < r.width + pad && s.y < r.height + pad;
      if (st.terrains[p.terrain].passable) {
        land++;
        if (close) near++;
      }
      if (p.vp > 0 && !st.capitalOf(i)) {
        vp++;
        if (close) vpNear++;
      }
    });
    return { cell: r.typical * g.cam.scale, labels, squares, land, near, vp, vpNear };
  });
  expect(n.cell).toBeGreaterThanOrEqual(70);
  // The test means something only if most of the map is off screen.
  expect(n.near).toBeLessThan(n.land / 4);
  expect(n.vpNear).toBeLessThan(n.vp);
  expect(n.labels).toBeGreaterThan(0);
  expect(n.labels).toBeLessThanOrEqual(n.near + 10); // + the few named waters nearby
  expect(n.squares).toBeLessThanOrEqual(n.vpNear);
});

test("railways are drawn by the size of a cell on screen, not by pixels a kilometre", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("railfan");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  const sleepers = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const r = g.renderer;
    const proto = CanvasRenderingContext2D.prototype;
    const setDash = proto.setLineDash;
    // Whether a frame with cells of this many pixels draws sleepers (the [2, 5] dash).
    const at = (cell: number) => {
      g.cam.scale = cell / r.typical;
      let n = 0;
      proto.setLineDash = function (d: number[]) {
        if (d[0] === 2 && d[1] === 5) n++;
        return setDash.call(this, d);
      };
      try {
        r.draw(g.store, g.cam, g.hl, performance.now());
      } finally {
        proto.setLineDash = setDash;
      }
      return n > 0;
    };
    const real = r.typical;
    const out = { small: at(30), big: at(60), wideBig: false };
    // The same cells on screen for a map spaced 2.5 times wider: fewer pixels a kilometre.
    r.typical = real * 2.5;
    out.wideBig = at(60);
    r.typical = real;
    return out;
  });
  expect(sleepers).toEqual({ small: false, big: true, wideBig: true });
});

test("on a map too big for its window, zooming in still reaches cells big enough to name", async ({ page, request }) => {
  // A small window stands in for a large map: the whole map shows cells of a few pixels.
  await page.setViewportSize({ width: 480, height: 360 });
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("squinter");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  const cells = await page.evaluate(() => {
    const g = (window as any).sandtable;
    return { fit: g.cam.scale * g.geometry.typical, max: g.cam.maxScale * g.geometry.typical };
  });
  expect(cells.fit * 12).toBeLessThan(150); // 12 times the whole view would not be enough
  expect(cells.max).toBeGreaterThanOrEqual(150);
});

test("bordering states get clearly different colours", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("cartographer");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  const r = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const st = g.store.static;
    const hue = (id: number) => Number(/hsl\(([\d.]+)/.exec(g.renderer.stateFill(id))![1]);
    let pairs = 0;
    let least = 360;
    for (const b of g.geometry.borders) {
      if (b.q < 0) continue;
      const s = st.provinces[b.p].state;
      const t = st.provinces[b.q].state;
      if (!s || !t || s === t) continue;
      pairs++;
      const d = Math.abs(hue(s) - hue(t)) % 360;
      least = Math.min(least, d, 360 - d);
    }
    return { pairs, least };
  });
  expect(r.pairs).toBeGreaterThan(100);
  expect(r.least).toBeGreaterThanOrEqual(40);
});

test("zoomed out on the state map, state names do not run into each other", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("namer");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  await page.evaluate(() => ((document.querySelector(".lobby") as HTMLElement).style.display = "none"));
  await page.locator(".mapmodes button", { hasText: "주" }).click();
  const r = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const st = g.store.static;
    const names = new Set<string>(st.states.map((s: any) => s.name || s.key));
    // The state names drawn over one frame of the whole map, with their boxes.
    const proto = CanvasRenderingContext2D.prototype;
    const fill = proto.fillText;
    const drawn: { x: number; y: number; w: number; h: number }[] = [];
    proto.fillText = function (t: string, x: number, y: number) {
      if (names.has(t)) {
        const size = Number(/(\d+)px/.exec(this.font)![1]);
        drawn.push({ x, y, w: this.measureText(t).width, h: size });
      }
      return fill.call(this, t, x, y);
    };
    try {
      g.renderer.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      proto.fillText = fill;
    }
    let crossing = 0;
    for (let i = 0; i < drawn.length; i++) {
      for (let j = i + 1; j < drawn.length; j++) {
        const a = drawn[i];
        const b = drawn[j];
        if (Math.abs(a.x - b.x) * 2 < a.w + b.w && Math.abs(a.y - b.y) * 2 < a.h + b.h) crossing++;
      }
    }
    return { cell: g.renderer.typical * g.cam.scale, states: st.states.length, drawn: drawn.length, crossing };
  });
  expect(r.cell).toBeLessThan(70); // the state names, not the province names
  expect(r.drawn).toBeGreaterThan(r.states / 2);
  expect(r.crossing).toBe(0);
});
