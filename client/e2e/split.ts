// For CI, which runs the browser checks in shards: prints the files of one shard, so that all of them take about as long.
//   node client/e2e/split.ts <list of all> <shard>/<number of shards>
// The list is what the JSON reporter of Playwright writes with --list. Which files go together does not matter: each has
// servers of its own. That none is left out is for shards.ts to see.

import { readFileSync } from "node:fs";

/**
 * What a file takes on CI, in seconds, where that is long. These need not be exact: when they are off one shard takes longer
 * than another, and nothing is left out. To measure again, add up the times behind the checks of a file in the logs of a run.
 */
const SECONDS: Record<string, number> = {
  "together.spec.ts": 300,
  "dissolve-refused.spec.ts": 160,
  "select.spec.ts": 80,
  "guide.spec.ts": 75,
  "escort.spec.ts": 70,
  "late.spec.ts": 65,
  "kept-plans.spec.ts": 60,
  "cut-off.spec.ts": 55,
  "receive.spec.ts": 55,
  "orders-notices.spec.ts": 45,
  "rejoin.spec.ts": 45,
  "building.spec.ts": 45,
  "formation.spec.ts": 40,
  "navy.spec.ts": 40,
  "duel.spec.ts": 35,
  "staff.spec.ts": 30,
  "opponents.spec.ts": 30,
  "history.spec.ts": 30,
  "production.spec.ts": 30,
  "party.spec.ts": 45,
  "crossing.spec.ts": 25,
  "title.spec.ts": 25,
  "client.spec.ts": 25,
  "europe-map.spec.ts": 25,
  "preview.spec.ts": 25,
  "economy.spec.ts": 25,
  "roster.spec.ts": 25,
  "dissolve-two.spec.ts": 20,
  "replay.spec.ts": 20,
  "engage.spec.ts": 20,
  "operations.spec.ts": 20,
  "navy-news.spec.ts": 20,
  "leaving.spec.ts": 20,
  "maps.spec.ts": 30,
  "versus.spec.ts": 25,
};
/** Any other one, and one that is new. */
const OTHERS = 13;

const [list, which] = process.argv.slice(2);
const [shard, shards] = which.split("/").map(Number);
const { suites } = JSON.parse(readFileSync(list, "utf8")) as { suites: { file: string }[] };
const files = [...new Set(suites.map((s) => s.file))];
const gone = Object.keys(SECONDS).filter((file) => !files.includes(file));
if (gone.length) throw new Error(`no such file any more: ${gone.join(", ")}`);
if (!(shard >= 1 && shard <= shards)) throw new Error(`no shard ${which}`);

// The longest first, each to the shard that has the least so far.
const seconds = (file: string) => SECONDS[file] ?? OTHERS;
const parts = Array.from({ length: shards }, () => ({ files: [] as string[], seconds: 0 }));
for (const file of files.sort((a, b) => seconds(b) - seconds(a) || (a < b ? -1 : 1))) {
  const part = parts.reduce((least, p) => (p.seconds < least.seconds ? p : least));
  part.files.push(file);
  part.seconds += seconds(file);
}
console.error(`shard ${which}: about ${parts[shard - 1].seconds} s`);
// With the folder: Playwright looks for the name anywhere in a path, and map.spec.ts is also the end of europe-map.spec.ts.
for (const file of parts[shard - 1].files) console.log(`e2e/${file}`);
