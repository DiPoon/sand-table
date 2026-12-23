// For CI, which runs the browser checks in shards: fails unless the shards together ran every check once.
//   node client/e2e/shards.ts <list of all> <report of a shard>...
// All are what the JSON reporter of Playwright writes, the first with --list.

import { readFileSync } from "node:fs";

interface Suite {
  suites?: Suite[];
  specs: { id: string; title: string; file: string; line: number; tests: { expectedStatus: string; status: string }[] }[];
}

/** The checks of a report by their IDs, each with its name and whether it ran. One that is skipped on purpose counts as run. */
function checks(file: string): Map<string, { name: string; ran: boolean }> {
  const found = new Map<string, { name: string; ran: boolean }>();
  const visit = ({ suites, specs }: Suite) => {
    for (const { id, title, file, line, tests } of specs) {
      const ran = tests.every((t) => t.status !== "skipped" || t.expectedStatus === "skipped");
      found.set(id, { name: `${file}:${line} ${title}`, ran });
    }
    suites?.forEach(visit);
  };
  visit({ specs: [], suites: (JSON.parse(readFileSync(file, "utf8")) as { suites: Suite[] }).suites });
  return found;
}

const [list, ...reports] = process.argv.slice(2);
const all = checks(list);
const times = new Map<string, number>();
const wrong: string[] = [];
for (const report of reports) {
  const shard = checks(report);
  console.log(`${report}: ${shard.size} checks`);
  for (const [id, { name, ran }] of shard) {
    times.set(id, (times.get(id) ?? 0) + 1);
    if (!all.has(id)) wrong.push(`not in the list of all: ${name}`);
    if (!ran) wrong.push(`did not run: ${name}`);
  }
}
for (const [id, { name }] of all) {
  const n = times.get(id) ?? 0;
  if (n !== 1) wrong.push(`in ${n} shards: ${name}`);
}
if (!all.size) wrong.push("the list of all is empty");
console.log(`${times.size} of ${all.size} checks in ${reports.length} shards`);
for (const line of wrong) console.error(line);
process.exit(wrong.length ? 1 : 0);
