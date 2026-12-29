// The generated map, on its own server (see playwright.config.ts).
import { expect, test, type Page } from "@playwright/test";
import { largestFactory, written } from "./army-match";
import { url } from "./ports";

test.skip(!!process.env.SANDTABLE_URL, "needs the generated map on its own server");
test.use({ baseURL: url(8092) });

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

test("the final shared polygons match all land edges and meet the minimum border length", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("mapper");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);

  const r = await page.evaluate(() => {
    const st = window.sandtable.store.static!;
    const geo = window.sandtable.geometry!;
    if (!st.geometry) throw new Error("generated map has no polygons");
    const { spacing, vertices } = st.geometry;
    const vertexId = new Map(vertices.map((v, i) => [v, i]));
    const key = (a: number, b: number) => a < b ? `${a},${b}` : `${b},${a}`;
    const edges = new Set(st.edges.map((e) => key(e.a, e.b)));
    const land = new Set<string>();
    const sides = new Set<string>();
    const invalid: string[] = [];
    for (const p of st.provinces) {
      const cell = geo.cells[p.id];
      if (p.polygon.length < 3 || p.polygon.length !== cell.length ||
          p.polygon.some((v, k) => vertices[v] !== cell[k])) invalid.push(`polygon ${p.id}`);
      if (geo.find(p) !== p.id) invalid.push(`site ${p.id}`);
      p.polygon.forEach((v, k, ids) => sides.add(`${p.id}:${v}-${ids[(k + 1) % ids.length]}`));
    }
    const { x0, x1, y0, y1 } = geo.bounds;
    for (const { p, q, a, b } of geo.borders) {
      const i = vertexId.get(a), j = vertexId.get(b);
      if (!sides.delete(`${p}:${i}-${j}`)) invalid.push(`side ${p}:${i}-${j}`);
      if (q < 0) {
        if (!(a.x === b.x && (a.x === x0 || a.x === x1)) &&
            !(a.y === b.y && (a.y === y0 || a.y === y1))) invalid.push(`rim ${i}-${j}`);
        continue;
      }
      if (!sides.delete(`${q}:${j}-${i}`)) invalid.push(`side ${q}:${j}-${i}`);
      // The final shared segment, including water, must be at least spacing / 40 km.
      const dx = BigInt((a.x - b.x) * 1024), dy = BigInt((a.y - b.y) * 1024);
      if (40n ** 2n * (dx * dx + dy * dy) < BigInt(spacing * 1024) ** 2n) invalid.push(`short ${i}-${j}`);
      if (st.passable(p) && st.passable(q)) land.add(key(p, q));
    }
    const missing = [...edges].filter((k) => !land.has(k));
    const extra = [...land].filter((k) => !edges.has(k));
    return { provinces: st.provinces.length, edges: edges.size, invalid, sides: [...sides], missing, extra };
  });
  console.log(`${r.provinces} provinces, ${r.edges} edges`);
  expect(r.provinces).toBeGreaterThan(1000);
  expect(r.invalid).toEqual([]);
  expect(r.sides).toEqual([]);
  expect(r.missing).toEqual([]);
  expect(r.extra).toEqual([]);
});

test("map modes switch and a province shows its facilities", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("mapper");
  await page.locator(`.faction[data-key="${info.factions[1].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
  await page.evaluate(() => ((document.querySelector(".lobby") as HTMLElement).style.display = "none"));

  for (const label of ["지형", "경제", "정치"]) {
    const button = page.locator(".mapmodes button", { hasText: label });
    await button.click();
    await expect(button).toHaveAttribute("aria-pressed", "true");
    // The cursor is still on it: the hover must not darken the chosen mode's button.
    await expect(button).not.toHaveCSS("background-color", "rgb(54, 65, 77)");
  }
  // Zoom in on this faction's largest city and click a spot in its cell that no
  // counter covers: a click on a counter would select the division instead.
  const city = await largestFactory(page, await page.evaluate(() => (window as any).sandtable.store.factionId));
  const c = await page.evaluate((p) => (window as any).sandtable.screenOf(p), city);
  await page.mouse.move(c.x, c.y);
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -300);
  await viewDrawn(page);
  const at = await page.evaluate((id) => {
    const g = (window as any).sandtable;
    const s = g.screenOf(id);
    const cell = g.geometry.spacing[id] * g.cam.scale;
    for (let r = 0.1; r <= 0.45; r += 0.05) {
      for (let k = 0; k < 16; k++) {
        const p = { x: s.x + Math.cos((k * Math.PI) / 8) * r * cell, y: s.y + Math.sin((k * Math.PI) / 8) * r * cell };
        const hit = g.probe(p.x, p.y);
        if (hit.province === id && !hit.hit) return p;
      }
    }
    return null;
  }, city);
  expect(at).not.toBeNull();
  await page.mouse.click(at!.x, at!.y);
  await expect(page.locator(".panel")).toContainText("보급 허브");
  await expect(page.locator(".panel")).toContainText("생산 시설");
  await expect(page.locator(".panel")).toContainText("1,500 / 6,000");
  await expect(page.locator(".panel")).not.toContainText(/승점|수도/); // there are none
});

test("an unnamed sea cell is called by the shore it lies off, or by its terrain, not by an internal key", async ({ page, request }) => {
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
  await expect(page.locator(".panel h2")).toHaveText(/^(바다|.+ 앞바다)$/);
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
    r.stamps.clear(); // names are written once and then copied
    // Zoom on the middle until a typical cell is 90 px: names and hubs show.
    g.cam.zoomAt({ x: r.width / 2, y: r.height / 2 }, 90 / (r.typical * g.cam.scale));
    // Count, over one frame, the labels (each has a halo) and the hubs and factories drawn.
    const proto = CanvasRenderingContext2D.prototype;
    const { strokeText, closePath } = proto;
    const lineTo = Path2D.prototype.lineTo;
    let labels = 0;
    let diamonds = 0;
    let lines = 0; // borders, rivers and railways, and the edges of cells
    proto.strokeText = function (t: string, x: number, y: number) {
      labels++;
      return strokeText.call(this, t, x, y);
    };
    proto.closePath = function () {
      diamonds++;
      return closePath.call(this);
    };
    Path2D.prototype.lineTo = function (x: number, y: number) {
      lines++;
      return lineTo.call(this, x, y);
    };
    try {
      r.draw(g.store, g.cam, g.hl, performance.now());
    } finally {
      Object.assign(proto, { strokeText, closePath });
      Path2D.prototype.lineTo = lineTo;
    }
    // Provinces whose site is within two cells of the screen, generously.
    let land = 0;
    let near = 0;
    let marked = 0;
    let markedNear = 0;
    st.provinces.forEach((p: any, i: number) => {
      const cell = g.geometry.spacing[i] * g.cam.scale;
      const s = g.cam.toScreen(g.geometry.sites[i]);
      const pad = 2 * cell + 32;
      const close = s.x > -pad && s.y > -pad && s.x < r.width + pad && s.y < r.height + pad;
      if (st.terrains[p.terrain].passable) {
        land++;
        if (close) near++;
      }
      // A factory is drawn with one closed line too, like a hub.
      const marks = Number(g.store.provinces[i].hub > 0) + Number(g.store.provinces[i].factory > 0);
      marked += marks;
      if (close) markedNear += marks;
    });
    return { cell: r.typical * g.cam.scale, labels, diamonds, land, near, marked, markedNear, lines, borders: g.geometry.borders.length };
  });
  expect(n.cell).toBeGreaterThanOrEqual(70);
  // The test means something only if most of the map is off screen.
  expect(n.near).toBeLessThan(n.land / 4);
  expect(n.markedNear).toBeLessThan(n.marked);
  expect(n.labels).toBeGreaterThan(0);
  expect(n.labels).toBeLessThanOrEqual(n.near + 10); // + the few named waters nearby
  expect(n.diamonds).toBeGreaterThan(0);
  expect(n.diamonds).toBeLessThanOrEqual(n.markedNear);
  // Nor are the lines off screen built: the map's borders alone are more.
  expect(n.lines).toBeLessThan(n.borders);
});

test("the browser is not made to measure a path of many cells again for every cell", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("tracer");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  const n = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const r = g.renderer;
    const st = g.store.static;
    // Everything on screen, painted anew, with an order that covers all land.
    const targets = st.provinces.map((_: unknown, i: number) => i).filter((i: number) => st.passable(i));
    const mission = { kind: 2, borders: [], targets, territory: targets, nations: [], everyone: false, ports: [], coast: [], shore: false };
    const hl = { ...g.hl, stroke: { mission, invalid: false, index: -1 } };
    r.ground.forget();
    // closePath goes over the whole path it is on: many of them on one path take the square of their number.
    const proto = Path2D.prototype;
    const { closePath, addPath } = proto;
    const closed = new Map<Path2D, number>();
    let added = 0;
    proto.closePath = function () {
      closed.set(this, (closed.get(this) ?? 0) + 1);
      return closePath.call(this);
    };
    proto.addPath = function (path: Path2D) {
      added++;
      return addPath.call(this, path);
    };
    try {
      r.draw(g.store, g.cam, hl, performance.now());
    } finally {
      Object.assign(proto, { closePath, addPath });
    }
    return { most: Math.max(0, ...closed.values()), added, land: targets.length, blocks: r.ground.painted.blocks };
  });
  expect(n.blocks).toBeGreaterThan(0);
  expect(n.most).toBeLessThanOrEqual(1);
  expect(n.added).toBeGreaterThan(n.land / 2); // the order was drawn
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
        r.ground.stale = true; // paint the railways again, at any zoom
        r.draw(g.store, g.cam, g.hl, performance.now());
      } finally {
        proto.setLineDash = setDash;
      }
      return n > 0;
    };
    const real = r.typical;
    const out = { small: at(30), big: at(60), wideBig: false };
    // The same cells on screen for a map spaced 2.5 times wider: fewer pixels a kilometre.
    // The ground goes by the geometry.
    r.typical = g.geometry.typical = real * 2.5;
    out.wideBig = at(60);
    r.typical = g.geometry.typical = real;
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

test("rivers show along the front", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("rafter");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.provinces.length > 0);
  await page.evaluate(() => ((document.querySelector(".lobby") as HTMLElement).style.display = "none"));
  const r = await page.evaluate(() => {
    const g = (window as any).sandtable;
    const st = g.store.static;
    const cam = g.cam;
    const ren = g.renderer;
    const busy = new Set(g.store.divisions.map((d: any) => d.province));
    const holder = (p: number) => g.store.provinces[p].controller;
    // The borders along a river of that size, longest first, away from divisions.
    const borders = (river: number, pick: (b: any) => boolean) =>
      g.geometry.borders
        .filter((b: any) => b.q >= 0 && !busy.has(b.p) && !busy.has(b.q) && st.edge(b.p, b.q)?.river === river && pick(b))
        .sort((a: any, b: any) => Math.hypot(b.a.x - b.b.x, b.a.y - b.b.y) - Math.hypot(a.a.x - a.b.x, a.a.y - a.b.y));
    // One side changes hands, on the client only: the border becomes a front.
    const front = (b: any) => {
      g.store.provinces[b.p] = { ...g.store.provinces[b.p], controller: holder(b.q) === 1 ? 2 : 1 };
      return b;
    };
    // The pixels between lo and hi px beside the middle of the border, in one frame.
    const beside = (b: any, lo: number, hi: number) => {
      ren.draw(g.store, cam, g.hl, performance.now());
      const k = ren.dpr;
      const a = cam.toScreen(b.a);
      const z = cam.toScreen(b.b);
      const len = Math.hypot(z.x - a.x, z.y - a.y);
      const x0 = Math.floor((Math.min(a.x, z.x) - hi) * k);
      const y0 = Math.floor((Math.min(a.y, z.y) - hi) * k);
      const w = Math.ceil((Math.max(a.x, z.x) + hi) * k) - x0;
      const h = Math.ceil((Math.max(a.y, z.y) + hi) * k) - y0;
      const img = ren.ctx.getImageData(x0, y0, w, h).data;
      const out: number[][] = [];
      for (let y = 0; y < h; y++) {
        for (let x = 0; x < w; x++) {
          const px = (x0 + x + 0.5) / k - a.x;
          const py = (y0 + y + 0.5) / k - a.y;
          const t = (px * (z.x - a.x) + py * (z.y - a.y)) / (len * len);
          const d = Math.abs(px * (z.y - a.y) - py * (z.x - a.x)) / len;
          if (t > 0.2 && t < 0.8 && d >= lo && d <= hi) out.push([...img.slice(4 * (y * w + x), 4 * (y * w + x) + 3)]);
        }
      }
      return out;
    };
    // The share of those pixels that the river changes, with the border in
    // the middle of the screen at a cell of that size.
    const shows = (b: any, cell: number, lo: number, hi: number) => {
      cam.zoomAt({ x: ren.width / 2, y: ren.height / 2 }, cell / (ren.typical * cam.scale));
      const mid = cam.toScreen({ x: (b.a.x + b.b.x) / 2, y: (b.a.y + b.b.y) / 2 });
      cam.x += (mid.x - ren.width / 2) / cam.scale;
      cam.y += (mid.y - ren.height / 2) / cam.scale;
      const e = st.edge(b.p, b.q);
      const river = e.river;
      const on = beside(b, lo, hi);
      // The ground takes the rivers from the map once.
      const paint = (river: number) => {
        e.river = river;
        ren.ground.setMap(g.geometry, st);
      };
      paint(0);
      const off = beside(b, lo, hi);
      paint(river);
      const changed = on.filter((c, i) => Math.hypot(c[0] - off[i][0], c[1] - off[i][1], c[2] - off[i][2]) > 40);
      return changed.length / on.length;
    };
    const small = front(borders(1, () => true)[0]);
    const smallBeside = shows(small, 60, 1.8, 2.6); // just outside the front's 3 px
    const smallFar = shows(small, 60, 3.5, 4.2);
    const largeFar = shows(front(borders(2, () => true)[0]), 60, 3.5, 4.2);
    return { smallBeside, smallFar, largeFar };
  });
  expect(r.smallBeside).toBeGreaterThan(0.6);
  expect(r.largeFar).toBeGreaterThan(0.6); // a large river is wider
  expect(r.smallFar).toBeLessThan(0.2);
});

test("the largest cities are named at every zoom, and nothing is numbered", async ({ page, request }) => {
  const info = await (await request.get("/api/match?id=default")).json();
  await page.goto("/");
  await page.getByLabel("이름").fill("reader");
  await page.locator(`.faction[data-key="${info.factions[0].key}"]`).click();
  await page.getByRole("button", { name: "참가하기" }).click();
  await page.waitForFunction(() => (window as any).sandtable?.store.joined);
  await page.evaluate(() => ((document.querySelector(".lobby") as HTMLElement).style.display = "none"));
  const largest = [await largestFactory(page, 1), await largestFactory(page, 2)];
  /** The names of provinces and the numbers drawn in one frame, with the zoom multiplied about a province. */
  const read = async (about: number, factor: number) => {
    await page.evaluate(([about, factor]) => {
      const g = (window as any).sandtable;
      g.cam.zoomAt(g.screenOf(about), factor);
    }, [about, factor]);
    const ids = new Map(await page.evaluate(() => (window as any).sandtable.store.static.provinces.map((p: any, id: number) => [p.name, id]) as [string, number][]));
    const texts = await written(page);
    // From far the names come after the markers of the divisions, which have their number. Close up
    // a factory has its level. Nothing else has one.
    const marker = texts.findLastIndex(({ of }) => of === "stack");
    const first = texts.findIndex(({ text }) => ids.has(text));
    return {
      named: texts.flatMap(({ text }) => ids.get(text) ?? []),
      over: marker >= 0 && first > marker,
      numbers: texts.filter(({ text, of }) => !of && /^\d+$/.test(text)).map(({ text }) => text),
    };
  };
  const levels = await page.evaluate(() => (window as any).sandtable.store.provinces.map((p: any) => p.factory) as number[]);

  const whole = await read(largest[0], 1);
  expect(whole.named).toEqual(expect.arrayContaining(largest));
  expect(whole.named.length).toBeGreaterThan(4);
  expect(whole.named.length).toBeLessThanOrEqual(12);
  expect(whole.named.every((id) => levels[id] > 1)).toBe(true); // a few large ones, not the towns
  expect(whole.numbers).toEqual([]);
  expect(whole.over, "names are written over the counters").toBe(true);
  await viewDrawn(page);
  await page.screenshot({ path: "test-results/screens/map-cities.png" });
  // The name does not go on the way in, where the cells are still too small for theirs.
  for (const factor of [1.5, 1.5, 1.5, 1.5]) {
    const closer = await read(largest[0], factor);
    expect(closer.named).toContain(largest[0]);
    expect(closer.numbers).toEqual([]);
  }
});
