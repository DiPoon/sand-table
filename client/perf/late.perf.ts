// Plays one nation of Europe early, halfway and late in a match and measures where the time goes
// (docs/late-game.md). `make perf` writes the scenarios and runs this. What it reads:
//
//   PERF_DATA    the data directory with the scenarios of crates/data/examples/late.rs
//   PERF_SIZES   which of them, "early,middle,late" at first
//   PERF_NATION  the nation that has grown, iberia at first
//   PERF_ORDERS  "stand": every corps holds the border. "attack": every corps conquers the nation next to it
//   PERF_SCENES  which scenes, all at first: see SCENES
//   PERF_PORT    where its server listens, 8070 at first, or with E2E_PORT_BASE the last port of that run (e2e/ports.ts)
//   PERF_WEB     the built client, client/dist at first
//   PERF_WARM    ticks before the first scene, 150 at first
//   PERF_OUT     where the numbers go as JSON, one file for each match
//   PERF_TRACE   "1": also a CPU profile of each scene (read it with perf/profile.mjs). "first": of the change to
//                it instead, with its first drawing
//   PERF_SHOT    "1": also a picture of the last scene

import { type ChildProcess, spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { loadavg } from "node:os";
import { resolve } from "node:path";
import { type Page, test } from "@playwright/test";
import { TaskKind } from "../src/gen/sandtable/v1/staff_pb";
import type { Game } from "../src/ui/game";
import { arrive, seatButton } from "../e2e/army-match";
import { address, port as moved } from "../e2e/ports";
import type { Taken } from "../src/counter";
import type { Perf } from "../src/ui/perf";

declare global {
  interface Window {
    sandtable: Game;
    sandtablePerf: Perf;
  }
}

const env = (name: string, standard: string) => process.env[name] || standard;
const port = Number(env("PERF_PORT", process.env.E2E_PORT_BASE ? `${moved(8199)}` : "8070"));
const root = resolve(import.meta.dirname, "../..");
const out = resolve(env("PERF_OUT", "test-results/perf"));
const trace = process.env.PERF_TRACE;
const NATION = env("PERF_NATION", "iberia");

interface Scene {
  name: string;
  speed: number;
  seconds: number;
  /** Pixels across a cell at the border, 0 for the whole map. */
  cell?: number;
  economy?: boolean;
  /** The first corps is selected, with the list of its divisions. */
  corps?: boolean;
  /** The map is dragged to and fro all the while. */
  drag?: boolean;
}

/** The whole map is what the screen shows at first. */
const SCENES: Scene[] = [
  { name: "speed1", speed: 1, seconds: 12 },
  { name: "speed2", speed: 2, seconds: 10 },
  { name: "speed3", speed: 3, seconds: 8 },
  { name: "speed4", speed: 4, seconds: 8 },
  { name: "speed5", speed: 5, seconds: 10 },
  { name: "drag", speed: 5, seconds: 8, drag: true },
  { name: "border", speed: 5, seconds: 8, cell: 60 },
  { name: "border-drag", speed: 5, seconds: 8, cell: 60, drag: true },
  { name: "corps", speed: 5, seconds: 8, corps: true },
  { name: "economy", speed: 5, seconds: 8, economy: true },
  { name: "economy-corps", speed: 5, seconds: 8, economy: true, corps: true },
];

const sizes = env("PERF_SIZES", "early,middle,late").split(",");
const orders = env("PERF_ORDERS", "stand,attack").split(",");
const wanted = env("PERF_SCENES", SCENES.map((s) => s.name).join(",")).split(",");

const START_MS = 30_000;

/**
 * Starts a server of our own. With the port taken it ends at once, and so do we: the one that answers there is somebody
 * else's. Its last words then name the port too, so what counts is the line that it writes once it has it.
 */
async function serve(scenario: string): Promise<{ server: ChildProcess; log: () => string }> {
  const server = spawn("bin/sandtable-server", [
    "--addr", `127.0.0.1:${port}`, "--in-memory", "--seed", "42", "--data", env("PERF_DATA", ""), "--scenario", scenario, "--web", env("PERF_WEB", "client/dist"),
  ], { cwd: root, stdio: ["ignore", "ignore", "pipe"] });
  const kill = () => void server.kill("SIGKILL");
  process.once("exit", kill); // whatever becomes of us
  server.once("exit", () => process.off("exit", kill));
  let log = "";
  let failed = "";
  server.once("error", (e) => (failed = `${e.message} (make build?)`));
  server.stderr!.on("data", (d) => (log += d));
  const until = Date.now() + START_MS;
  while (!log.includes(`listening addr=127.0.0.1:${port}`)) {
    if (server.exitCode !== null) failed = "it ended";
    else if (Date.now() > until) failed = "it took too long";
    if (failed) {
      kill();
      throw new Error(`the server did not start: ${failed}\n${log}`);
    }
    await new Promise((r) => setTimeout(r, 50));
  }
  return { server, log: () => log };
}

const stop = (server: ChildProcess) => new Promise<void>((done) => {
  if (server.exitCode !== null) return done();
  server.once("exit", () => done());
  server.kill("SIGTERM");
});

const ticks = (page: Page, n: number) => page.evaluate((n) => new Promise<void>((done) => {
  const { store } = window.sandtable;
  const until = store.tick + n;
  const off = store.subscribe(() => {
    if (store.tick < until && store.status?.phase !== 3) return;
    off();
    done();
  });
}), n);

/**
 * Pauses until the page has worked off all that waits, and goes on. The match may stand still already:
 * a page that falls too far behind joins again, and the server waits for it. That is counted in `says`.
 */
async function settle(page: Page) {
  const pause = (paused: boolean) => page.evaluate((paused) => window.sandtable.session.send({ case: "setPause", value: { paused } }), paused);
  await pause(true);
  await page.waitForFunction(() => {
    const { store, drawn } = window.sandtable;
    return store.joined && store.status?.paused && store.tick === store.status.tick && drawn;
  });
  await pause(false);
  await page.waitForFunction(() => !window.sandtable.store.status!.paused);
}

/** Six of the corps in two field armies, all production on, and something to do for everyone. */
async function command(page: Page, attack: boolean) {
  await page.evaluate(() => {
    const g = window.sandtable;
    const corps = g.store.corps().map((a) => a.id);
    if (corps.length >= 6) for (const first of [0, 3]) g.session.order({ case: "createField", value: { armyId: corps[first] } });
  });
  await ticks(page, 3);
  await page.evaluate(({ attack, FRONT, DESTROY }) => {
    const g = window.sandtable;
    const { store } = g;
    const { static: st, provinces, factionId } = store;
    const corps = store.corps().map((a) => a.id);
    if (corps.length >= 6) {
      for (const first of [0, 3]) {
        const field = store.army(corps[first])!.parent;
        for (const armyId of corps.slice(first + 1, first + 3)) g.session.order({ case: "attachCorps", value: { armyId, field } });
      }
    }
    const list = store.building.list();
    g.session.order({ case: "setProduction", value: { list: { ...list, lines: list.lines.map((l) => ({ ...l, on: true })) } } });
    const heads = store.armies.filter((a) => a.field || (corps.length < 6 || corps.indexOf(a.id) >= 6));
    for (const army of heads) {
      const members = army.field ? corps.slice(corps.indexOf(store.armies.find((a) => a.parent === army.id)!.id)).slice(0, 3) : [army.id];
      const start = store.divisions.find((d) => d.own && members.includes(d.army))!.province;
      // The nearest foreign land on foot.
      const seen = new Set([start]);
      let goal = -1;
      for (const p of seen) {
        const { controller } = provinces[p];
        if (controller && controller !== factionId) {
          goal = p;
          break;
        }
        for (const q of st!.neighbours[p]) if (st!.passable(q)) seen.add(q);
      }
      const task = attack ? { kind: DESTROY, provinces: [goal] } : { kind: FRONT, provinces: [start] };
      g.session.order({ case: "queueOrder", value: { armyId: army.id, orderId: 1n, task } });
      g.session.order({ case: "startOperations", value: { armyId: army.id } });
    }
  }, { attack, FRONT: TaskKind.FRONT, DESTROY: TaskKind.DESTROY });
}

/** How much there is of everything, to compare with a match that was played. */
const census = (page: Page) => page.evaluate(() => {
  const { store } = window.sandtable;
  const own = store.divisions.filter((d) => d.own);
  const count = <T>(of: readonly T[], is: (x: T) => boolean) => of.filter(is).length;
  return {
    tick: store.tick,
    provinces: count(store.provinces, (p) => p.controller === store.factionId),
    hubs: count(store.provinces, (p) => !!p.own && p.hub > 0),
    factories: store.provinces.reduce((n, p) => n + (p.own ? p.factory : 0), 0),
    visible: count(store.provinces, (p) => p.visible),
    divisions: own.length,
    walking: count(own, (d) => d.path.length > 0),
    worn: count(own, (d) => d.strength < store.static!.unitTypes[d.type].maxStrength),
    others: store.divisions.length - own.length,
    battles: count(store.provinces, (p) => p.inBattle),
    corps: store.corps().length,
    fields: count(store.armies, (a) => a.field),
    running: count(store.armies, (a) => a.running),
    targets: store.armies.reduce((n, a) => n + (a.queue[0]?.targets.length ?? 0), 0),
    borders: store.armies.reduce((n, a) => n + (a.queue[0]?.borders.length ?? 0), 0),
    sends: store.sends.length,
    works: store.works.length,
    rails: store.rails.length,
    marches: window.sandtable.measured.marches,
    refused: { ...window.sandtable.measured.refused },
    paused: !!store.status?.paused,
  };
});

async function look(page: Page, { cell = 0, economy, corps }: Scene) {
  await page.evaluate(({ cell, economy, corps }) => {
    const g = window.sandtable;
    g.setMode(economy ? "economy" : "political");
    g.selectArmy(corps ? g.store.corps()[0].id : 0);
    const { bounds, typical, sites } = g.geometry!;
    const { width, height } = document.querySelector("canvas.map")!.getBoundingClientRect();
    g.cam.fit(bounds, width, height, 16, typical);
    if (cell) {
      // Where most of our divisions stand close together: at the border.
      const by = new Map<number, number>();
      for (const d of g.store.divisions) if (d.own) by.set(d.province, (by.get(d.province) ?? 0) + 1);
      const [at] = [...by].reduce((a, b) => (b[1] > a[1] ? b : a));
      g.cam.zoomAt({ x: 0, y: 0 }, cell / (typical * g.cam.scale));
      const s = g.cam.toScreen(sites[at]);
      g.cam.pan(width / 2 - s.x, height / 2 - s.y);
    }
    g.requestDraw();
  }, { cell, economy, corps });
}

async function drag(page: Page, seconds: number) {
  const until = Date.now() + seconds * 1000;
  await page.mouse.move(700, 450);
  await page.mouse.down({ button: "middle" });
  for (let i = 0; Date.now() < until; i++) {
    const at = (i / 40) * 2 * Math.PI;
    await page.mouse.move(700 + 250 * Math.sin(at), 450 + 150 * Math.sin(2 * at));
    await page.waitForTimeout(16);
  }
  await page.mouse.up({ button: "middle" });
}

const sum = (all: readonly number[]) => all.reduce((n, x) => n + x, 0);
const mean = (all: readonly number[]) => (all.length ? sum(all) / all.length : 0);
const rank = (all: readonly number[], share: number) => [...all].sort((a, b) => a - b)[Math.max(0, Math.ceil(all.length * share) - 1)] ?? 0;
const ms = (x: number) => x.toFixed(x < 9.95 ? 1 : 0);

const HEAD = ["scene", "ticks", "gap", "staff 50/95/max", "page/tick 50/95", ...["decode", "store", "notices", "panel", "chrome", "armies", "works"],
  "draw", "paint", "draw+paint 50/95", "draws/s", "undrawn", "behind 50/95", ">50ms", "busy", "MB", "first", "walking", "marches/tick"];

function row(name: string, t: Taken): string[] {
  const n = Math.max(1, t.ticks.length);
  const drawn = Math.max(1, t.draws.length);
  const { draw, paint, ...parts } = t.parts;
  return [
    name, String(t.ticks.length), ms(mean(t.gaps)), [0.5, 0.95, 1].map((q) => ms(rank(t.staff, q))).join("/"),
    [0.5, 0.95].map((q) => ms(rank(t.ticks, q))).join("/"), ...Object.values(parts).map((x) => ms(x / n)), ms(draw / drawn), ms(paint / drawn),
    [0.5, 0.95].map((q) => ms(rank(t.draws, q))).join("/"), ((1000 * t.draws.length) / t.ms).toFixed(0), String(t.undrawn),
    [0.5, 0.95].map((q) => ms(rank(t.waited, q))).join("/"), String(t.long.length),
    `${Math.round((100 * sum(Object.values(t.parts))) / t.ms)}%`, (t.heap / 2 ** 20).toFixed(0),
  ];
}

/**
 * An attack changes the match while it is measured: it is won sooner or later, and what comes last
 * would look light. So each scene has a match of its own, begun at about the same tick. Where the corps stand,
 * one match does for all.
 */
const chosen = SCENES.filter((s) => wanted.includes(s.name));
const matches = (order: string) => (order === "attack" ? chosen.map((s) => ({ name: `-${s.name}`, scenes: [s] })) : [{ name: "", scenes: chosen }]);

for (const size of sizes) {
  for (const { order, name, scenes } of orders.flatMap((order) => matches(order).map((m) => ({ order, ...m })))) {
    test(`${size}, ${order}${name}`, async ({ browser, page, context }) => {
      mkdirSync(out, { recursive: true });
      const { server, log } = await serve(size);
      const says: string[] = [];
      page.on("console", (m) => m.type() === "warning" && says.push(m.text()));
      try {
        await arrive(page, `${address(port)}/?perf=1`);
        await page.getByLabel("이름").fill("perf");
        await page.locator(`.faction[data-key="${NATION}"]`).click();
        await seatButton(page).click();
        await page.waitForFunction(() => window.sandtable?.store.joined && window.sandtablePerf);
        await page.locator(".lobby button.primary").click();
        await page.waitForFunction(() => window.sandtable.store.status?.phase === 2 && !window.sandtable.store.status.paused);
        await ticks(page, 2);
        await command(page, order === "attack");
        await page.evaluate(() => window.sandtable.session.send({ case: "setSpeed", value: { speed: 5 } }));
        await ticks(page, Number(env("PERF_WARM", "150")));
        const cdp = await context.newCDPSession(page);
        const results = [];
        const rows = [HEAD];
        for (const scene of scenes) {
          await settle(page);
          await page.evaluate((speed) => window.sandtable.session.send({ case: "setSpeed", value: { speed } }), scene.speed);
          await page.evaluate(() => void window.sandtablePerf.take());
          const startTracing = () => browser.startTracing(page, {
            path: `${out}/${size}-${order}-${scene.name}.trace.json`,
            categories: ["devtools.timeline", "disabled-by-default-v8.cpu_profiler", "v8.execute", "blink.user_timing", "toplevel", "cc", "gpu"],
          });
          if (trace === "first") await startTracing();
          await look(page, scene);
          await page.waitForTimeout(1500); // the first drawing at another zoom is a number of its own
          const opening = await page.evaluate(() => window.sandtablePerf.take());
          if (trace === "first") await browser.stopTracing();
          await cdp.send("HeapProfiler.collectGarbage");
          if (trace === "1") await startTracing();
          const before = await census(page);
          await page.evaluate(() => void window.sandtablePerf.take());
          if (scene.drag) await drag(page, scene.seconds);
          else await page.waitForTimeout(scene.seconds * 1000);
          const taken = await page.evaluate(() => window.sandtablePerf.take());
          if (trace === "1") await browser.stopTracing();
          const after = await census(page);
          results.push({ scene, before, after, load: loadavg()[0], opening, taken });
          rows.push([...row(scene.name, taken), ms(Math.max(0, ...opening.draws, ...opening.long)),
            `${before.walking}>${after.walking}`, ((after.marches - before.marches) / Math.max(1, after.tick - before.tick)).toFixed(0)]);
        }
        if (process.env.PERF_SHOT) await page.screenshot({ path: `${out}/${size}-${order}${name}.png` });
        const timing = log().split("\n").filter((l) => l.includes("tick timing"));
        writeFileSync(`${out}/${size}-${order}${name}.json`, JSON.stringify({ size, order, results, timing, says }));
        const widths = HEAD.map((_, i) => Math.max(...rows.map((r) => r[i].length)));
        const [{ before }] = results;
        const last = results[results.length - 1].after;
        console.log(`\n== ${size}, ${order}${name} (load ${loadavg().map((n) => n.toFixed(1)).join(" ")})`);
        console.log(`first: ${JSON.stringify(before)}\nlast:  ${JSON.stringify(last)}`);
        for (const r of rows) console.log(r.map((c, i) => (i ? c.padStart(widths[i]) : c.padEnd(widths[i]))).join("  "));
        for (const text of says) console.log(`the page: ${text}`);
        for (const line of timing.slice(-3)) console.log(line.replace(/^.*tick timing/, "server"));
      } finally {
        await stop(server);
      }
    });
  }
}
