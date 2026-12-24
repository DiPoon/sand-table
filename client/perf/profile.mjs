// Reads a trace of late.perf.ts (PERF_TRACE=1 or first) and prints where the time of each thread went:
//
//   node perf/profile.mjs <file.trace.json> [rows]
//
// First what the browser itself says it did (scripts, layout, painting), then the functions by their
// own time and by the time with all they call. The names are those of the build: run
// `npx vite build --minify false --outDir <dir>` and give it as PERF_WEB to read them.

import { readFileSync } from "node:fs";

const [file, rows = "25"] = process.argv.slice(2);
const { traceEvents } = JSON.parse(readFileSync(file, "utf8"));

const names = new Map();
for (const e of traceEvents) if (e.name === "thread_name") names.set(`${e.pid}:${e.tid}`, e.args.name);

/** What the timeline calls the work of a thread, by its own time: what runs inside another is taken off that one. */
const timeline = new Map();
const byThread = Map.groupBy(traceEvents.filter((e) => e.ph === "X" && e.dur), (e) => `${e.pid}:${e.tid}`);
for (const [thread, events] of byThread) {
  events.sort((a, b) => a.ts - b.ts || b.dur - a.dur);
  const own = new Map();
  const stack = [];
  for (const e of events) {
    while (stack.length && stack.at(-1).ts + stack.at(-1).dur <= e.ts) stack.pop();
    if (stack.length) own.set(stack.at(-1).name, (own.get(stack.at(-1).name) ?? 0) - e.dur);
    own.set(e.name, (own.get(e.name) ?? 0) + e.dur);
    stack.push(e);
  }
  timeline.set(thread, own);
}

const print = (title, all, seconds) => {
  console.log(`\n${title}`);
  for (const [name, us] of [...all].sort((a, b) => b[1] - a[1]).slice(0, Number(rows))) {
    if (us > 1000) console.log(`${(us / 1000).toFixed(0).padStart(8)} ms ${((us / 1e4) / seconds).toFixed(1).padStart(5)}%  ${name}`);
  }
};

const times = traceEvents.filter((e) => e.ph === "X").map((e) => e.ts);
const seconds = (times.reduce((a, b) => Math.max(a, b), 0) - times.reduce((a, b) => Math.min(a, b), Infinity)) / 1e6;
console.log(`${file}: ${seconds.toFixed(1)} s`);
for (const [thread, own] of timeline) {
  const total = [...own.values()].reduce((a, b) => a + b, 0);
  if (total > seconds * 1e4) print(`== ${names.get(thread) ?? thread}: ${(total / 1e4 / seconds).toFixed(0)}% busy`, own, seconds);
}

// The samples of each profile come in chunks that share an ID.
const profiles = Map.groupBy(traceEvents.filter((e) => e.name === "ProfileChunk"), (e) => `${e.pid}:${e.id}`);
const started = new Map(traceEvents.filter((e) => e.name === "Profile").map((e) => [`${e.pid}:${e.id}`, `${e.pid}:${e.tid}`]));
for (const [id, chunks] of profiles) {
  const nodes = new Map();
  const own = new Map();
  const total = new Map();
  for (const { args } of chunks) {
    const { cpuProfile = {}, timeDeltas = [] } = args.data;
    for (const n of cpuProfile.nodes ?? []) nodes.set(n.id, n);
    (cpuProfile.samples ?? []).forEach((sample, i) => {
      const seen = new Set();
      for (let n = nodes.get(sample); n; n = nodes.get(n.parent)) {
        const { functionName, url = "", lineNumber = -1 } = n.callFrame;
        const name = `${functionName || "(anonymous)"} ${url.split("/").pop()}${lineNumber >= 0 ? `:${lineNumber + 1}` : ""}`;
        if (!seen.size) own.set(name, (own.get(name) ?? 0) + timeDeltas[i]);
        if (!seen.has(name)) total.set(name, (total.get(name) ?? 0) + timeDeltas[i]);
        seen.add(name);
      }
    });
  }
  const thread = names.get(started.get(id)) ?? id;
  print(`== ${thread}: functions, own time`, own, seconds);
  print(`== ${thread}: functions, with what they call`, total, seconds);
}
