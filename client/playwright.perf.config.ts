import { defineConfig } from "@playwright/test";

// How long the page, the staff and the server take early and late in a match: `make perf`
// (docs/late-game.md). It starts its own server, one for each match. Not part of `npm run e2e`:
// the numbers say something only on a quiet machine, and nothing here fails when they are bad.
export default defineConfig({
  testDir: "perf",
  testMatch: "*.perf.ts",
  timeout: 600_000,
  workers: 1,
  reporter: "list",
  outputDir: "test-results/perf-run", // emptied at each start, so not where the numbers go
  // Without the flag the browser rounds the memory in use to steps too coarse to compare.
  use: { viewport: { width: 1600, height: 900 }, launchOptions: { args: ["--enable-precise-memory-info"] } },
});
