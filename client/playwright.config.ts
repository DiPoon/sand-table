import { defineConfig } from "@playwright/test";
import { port, url } from "./e2e/ports";

// End-to-end checks in a real browser against the real server.
//
// By default this starts its own sandtable-servers with fresh matches that
// serve client/dist (the sample map on 8091, the generated map on 8092 for the
// map checks, on 8094 for the operations, the lifeline map on 8095 and 8096 for
// the economy, and the generated map
// on 8097 for the drawing tools, and the sample map on 8098 for divisions that
// fight inside the province they attack, and the lifeline map on 8099 for corps, on 8100 for building
// and on 8101 for what the player holds down while the match runs, and the symmetric map on 8102
// for a whole match, 8103 for what the game tells the player and 8106 for the staff, and the sample
// map on 8104 for a division that is cut off and on 8111 for what the list says of one on the march,
// and Europe on 8107 for the nations an operation takes, on 8108 for one that is beaten to the end,
// on 8109 and 8110 for the production list, on 8112 for fronts in pieces and the painting tools,
// on 8116 for reading and drawing the map, on 8117 for what the pointer shows of an order,
// on 8118 for picking with a rectangle and moving the map, on 8120
// for opponents and on 8140 for what corps and notices say, the symmetric map on 8121 for
// opponents, the sample map on 8141 for what follows a match, and Europe on 8131 for where new divisions go
// on 8132 and 8133 for corps that are dissolved, on 8134 for what is let go when a page joins again and
// on 8142 for the plans the server keeps, and the symmetric map on 8143 for orders to a match that is over,
// and Europe on 8148 for a match that only opponents are left in, on 8149 for corps that the server does not dissolve and on
// 8151 for what the player is told of the sea, on 8152 for what a crossing shows before it is ordered and on
// 8153 for the first port of an island, on 8154 for fleets, on 8155 for the list of enemies at sea and on 8156 for a front that guards a coast),
// so run `make build` first. E2E_PORT_BASE moves all of these ports (e2e/ports.ts). Set SANDTABLE_URL to
// use a server that is already running instead (it must host a fresh match).
const external = process.env.SANDTABLE_URL;
/** What the servers say gets to the browser so many milliseconds late: finds what counts on a view that is up to date. */
const late = Number(process.env.E2E_LATE || 0);
if (!Number.isInteger(late) || late < 0) throw new Error(`E2E_LATE is no number of milliseconds: ${process.env.E2E_LATE}`);
/** A whole match in half a minute: the last speed ticks fifty times a second. */
const FAST = "1000,500,250,100,20";
/** Nations nobody takes are led by opponents, as on a server started plainly. Elsewhere they stay empty: those checks play alone. */
const OPPONENTS = "opponents";

const SERVERS: [scenario: string, usual: number, speeds?: string, opponents?: string, search?: number][] = [
  ["sample", 8091],
  ["generated", 8092],
  ["europe", 8105],
  ["generated", 8094],
  ["lifeline", 8095],
  ["lifeline", 8096],
  ["generated", 8097],
  ["sample", 8098],
  ["lifeline", 8099],
  ["lifeline", 8100],
  ["lifeline", 8101],
  ["duel", 8102, FAST],
  ["duel", 8103, FAST],
  ["duel", 8106, FAST],
  ["sample", 8104],
  ["europe", 8107, FAST],
  ["europe", 8108, FAST],
  ["sample", 8111],
  ["europe", 8109, FAST],
  ["europe", 8110, FAST],
  ["europe", 8112, FAST],
  ["europe", 8116, FAST],
  ["europe", 8117, FAST],
  ["europe", 8118, FAST],
  ["europe", 8120, FAST, OPPONENTS],
  ["duel", 8121, FAST, OPPONENTS],
  ["lifeline", 8130, FAST],
  ["europe", 8131, FAST],
  ["europe", 8132, FAST],
  ["europe", 8133, FAST],
  ["europe", 8134, FAST],
  ["europe", 8140, FAST],
  ["sample", 8141],
  ["europe", 8142, FAST],
  ["duel", 8143, FAST],
  ["duel", 8144, FAST],
  ["europe", 8145, FAST],
  ["duel", 8146, undefined, OPPONENTS], // a match that is to be won: at FAST the marches of the staff can come some ticks late
  ["duel", 8147, FAST],
  ["duel", 8174, FAST, OPPONENTS],
  ["europe", 8148, FAST, OPPONENTS],
  ["europe", 8149, FAST],
  ["europe", 8151, FAST],
  ["europe", 8152, FAST],
  ["europe", 8153, FAST],
  ["europe", 8154, FAST],
  ["europe", 8155, FAST],
  ["europe", 8156, FAST],
  ["europe", 8157, FAST],
  ["europe", 8158, FAST],
  ["europe", 8171, FAST],
  ["europe", 8172, FAST],
  ["europe", 8173, FAST],
  ["europe", 8181, FAST],
  ["north-africa", 8182, FAST, OPPONENTS],
  ["north-africa", 8183, FAST],
  ["duel", 8184, FAST],
  ["north-africa", 8185, FAST, OPPONENTS],
  ["duel", 8186, FAST],
  ["duel", 8187, FAST],
  ["north-africa", 8188, FAST, OPPONENTS],
  ["duel", 8189, FAST],
  ["duel", 8190, FAST],
  ["north-africa", 8191, FAST, OPPONENTS],
  ["europe", 8192, FAST],
  ["duel", 8193, FAST],
  ["north-africa", 8194, FAST, OPPONENTS],
  ["north-africa", 8196, FAST],
  ["north-africa", 8198, FAST, OPPONENTS],
  ["north-africa", 8199, FAST],
  ["north-africa", 8197, FAST, "", 600],
  ["north-africa", 8180, FAST, "", 4],
];

/** A browser that has been through the first match: only guide.spec.ts is led along. */
const origins = (external ? [new URL(external).origin] : SERVERS.map(([, usual]) => url(usual)))
  .map((origin) => ({ origin, localStorage: [{ name: "sandtable.guide", value: "off" }] }));

export default defineConfig({
  testDir: "e2e",
  timeout: 180_000,
  // A shard on CI takes up to 9 minutes. One that is stuck ends by itself, before the limits in ci.yml: only then does the check
  // that it was in leave a folder in the results, with its screen.
  globalTimeout: process.env.CI ? 12 * 60_000 : 0,
  workers: 1,
  forbidOnly: !!process.env.CI, // a test.only left in would skip all the others
  reporter: "list",
  outputDir: "test-results/e2e",
  use: {
    baseURL: external ?? url(8091),
    viewport: { width: 1100, height: 760 },
    screenshot: "only-on-failure",
    storageState: { cookies: [], origins },
  },
  // The sample map on 8091 for play, the generated map on 8092 for the map checks,
  // Europe on 8105 for the list of divisions (roster.spec.ts), the generated map
  // on 8094 for the operations (operations.spec.ts plays a match there), the
  // lifeline map on 8095 and 8096 for the economy (economy.spec.ts plays a match on
  // each), the generated map on 8097 for the
  // drawing tools, the sample map on 8098 for battles (engage.spec.ts), and the lifeline map on
  // 8099 for corps, queued moves and field armies (formation.spec.ts) and on 8100 for
  // building and new divisions (building.spec.ts), on 8101 (live.spec.ts), and the symmetric
  // map on 8102 (duel.spec.ts), 8103 (news.spec.ts) and 8106 (staff.spec.ts), and the sample map on 8104 (cut-off.spec.ts)
  // and 8111 (roster-walk.spec.ts), and Europe on 8107 (nations.spec.ts), 8108 (defeat.spec.ts),
  // 8109 and 8110 (production.spec.ts), 8112 (fronts.spec.ts), 8116 (europe-map.spec.ts), 8117
  // (preview.spec.ts), 8118 (select.spec.ts) and 8140 (orders-notices.spec.ts), and the sample map on 8141
  // (next-match.spec.ts). opponents.spec.ts plays on Europe on 8120 and on the symmetric map on 8121.
  // supply.spec.ts plays on the lifeline map on 8130, and receive.spec.ts on Europe on 8131,
  // dissolve.spec.ts on 8132, dissolve-two.spec.ts on 8133
  // rejoin.spec.ts on 8134, and kept-plans.spec.ts on Europe on 8142 and on the symmetric map on 8143.
  // replay.spec.ts on the symmetric map on 8144, navy.spec.ts on Europe on 8145, and guide.spec.ts on the
  // symmetric map on 8146, against an opponent, and 8147. next-notices.spec.ts there on 8174, against one too. watch.spec.ts on Europe on 8148, against opponents.
  // dissolve-refused.spec.ts on Europe on 8149, navy-news.spec.ts on 8151, crossing.spec.ts on 8152, and
  // navy-port.spec.ts on 8153. enemy-ships.spec.ts on 8155, coast-front.spec.ts on 8156, lanes.spec.ts on 8157, escort.spec.ts on 8158.
  // leaving.spec.ts on Europe on 8171, commanders.spec.ts on 8172, cards.spec.ts on 8173, and refused-orders.spec.ts on 8181.
  // north-africa.spec.ts on the map of one theater on 8182, against an opponent, and destroyed.spec.ts on 8183.
  // together.spec.ts on the symmetric map on 8184, 8186, 8187 and 8189 for two friends, and on North Africa on 8185 for one who plays alone
  // and 8188 for a friend who comes late.
  // title.spec.ts on the symmetric map on 8190 for the tutorial and on 8193, on North Africa on 8191 for one who plays alone,
  // and on Europe on 8192 for friends. maps.spec.ts on North Africa on 8194. party.spec.ts on North Africa on 8196 for two who lead one nation,
  // and on 8195 on a server that it starts again itself. late.spec.ts on North Africa on 8198 for a friend who comes when the match runs.
  // crew.spec.ts on North Africa on 8199 for three and more who lead one nation.
  // versus.spec.ts on 8197, where an opponent is looked for until one comes, and on 8180, where the computer takes the seat soon.
  webServer: external
    ? undefined
    : SERVERS.map(([scenario, usual, speeds, opponents, search]) => ({
        // From the repository root, where the server finds data/ and client/dist by default.
        // The seed is given, so that every run plays the same matches.
        command: `${late ? `node client/e2e/late.mjs ${port(usual)} ${late} bin/sandtable-server --addr 127.0.0.1:0` : `bin/sandtable-server --addr 127.0.0.1:${port(usual)}`} --in-memory --seed 42${opponents ? "" : " --no-opponents"} --scenario ${scenario}${speeds ? ` --speeds ${speeds}` : ""}${search ? ` --search-seconds ${search}` : ""}`,
        cwd: "..",
        url: `${url(usual)}/api/match?id=default`,
        reuseExistingServer: false,
        stdout: "ignore" as const,
        stderr: "pipe" as const,
      })),
});
