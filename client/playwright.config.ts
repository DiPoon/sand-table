import { defineConfig } from "@playwright/test";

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
// and Europe on 8107 for the nations an operation takes, on 8108 for one that is beaten to the end
// map on 8104 for a division that is cut off and on 8111 for what the list says of one on the march,
// and Europe on 8107 for the nations an operation takes, on 8108 for one that is beaten to the end,
// on 8109 and 8110 for the production list, on 8112 for fronts in pieces and the painting tools and
// on 8140 for what corps and notices say, and the sample map on 8141 for what follows a match),
// so run `make build` first. Set SANDTABLE_URL to
// use a server that is already running instead (it must host a fresh match).
const external = process.env.SANDTABLE_URL;
/** A whole match in half a minute: the last speed ticks fifty times a second. */
const FAST = "1000,500,250,100,20";

export default defineConfig({
  testDir: "e2e",
  timeout: 180_000,
  workers: 1,
  forbidOnly: !!process.env.CI, // a test.only left in would skip all the others
  reporter: "list",
  outputDir: "test-results/e2e",
  use: {
    baseURL: external ?? "http://127.0.0.1:8091",
    viewport: { width: 1100, height: 760 },
    screenshot: "only-on-failure",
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
  // and 8111 (roster-walk.spec.ts), and Europe on 8107 (nations.spec.ts), 8108 (defeat.spec.ts)
  // map on 8102 (duel.spec.ts), 8103 (news.spec.ts) and 8106 (staff.spec.ts), and the sample map on 8104 (cut-off.spec.ts)
  // and 8111 (roster-walk.spec.ts), and Europe on 8107 (nations.spec.ts), 8108 (defeat.spec.ts),
  // 8109 and 8110 (production.spec.ts), 8112 (fronts.spec.ts) and 8140 (orders-notices.spec.ts),
  // and the sample map on 8141 (next-match.spec.ts).
  webServer: external
    ? undefined
    : [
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
        ["europe", 8140, FAST],
        ["sample", 8141],
      ].map(([scenario, port, speeds]) => ({
        // From the repository root, where the server finds data/ and client/dist by default.
        command: `bin/sandtable-server --addr 127.0.0.1:${port} --in-memory --scenario ${scenario}${speeds ? ` --speeds ${speeds}` : ""}`,
        cwd: "..",
        url: `http://127.0.0.1:${port}/api/match?id=default`,
        reuseExistingServer: false,
        stdout: "ignore" as const,
        stderr: "pipe" as const,
      })),
});
