import { defineConfig } from "@playwright/test";

// End-to-end checks in a real browser against the real server.
//
// By default this starts its own sandtable-servers with fresh matches that
// serve client/dist (the sample map on 8091, the generated map on 8092 for the
// map checks, on 8094 for the operations, and the generated map on 8095 and
// the sample map on 8096 for the types and the daily refill, and the generated map
// on 8097 for the drawing tools, and the sample map on 8098 for divisions that
// fight inside the province they attack), so run `make build` first. Set SANDTABLE_URL to
// use a server that is already running instead (it must host a fresh match).
const external = process.env.SANDTABLE_URL;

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
  // on 8094 for the operations (operations.spec.ts plays a match there), the
  // generated map on 8095 and the sample map on 8096 for the types and the daily refill
  // (reinforce.spec.ts plays a match on each), the generated map on 8097 for the
  // drawing tools, and the sample map on 8098 for battles (engage.spec.ts).
  webServer: external
    ? undefined
    : [
        ["sample", 8091],
        ["generated", 8092],
        ["generated", 8094],
        ["generated", 8095],
        ["sample", 8096],
        ["generated", 8097],
        ["sample", 8098],
      ].map(([scenario, port]) => ({
        // From the repository root, where the server finds data/ and client/dist by default.
        command: `bin/sandtable-server --addr 127.0.0.1:${port} --in-memory --scenario ${scenario}`,
        cwd: "..",
        url: `http://127.0.0.1:${port}/api/match?id=default`,
        reuseExistingServer: false,
        stdout: "ignore" as const,
        stderr: "pipe" as const,
      })),
});
