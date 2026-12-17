// How long the staff takes in WebAssembly, on a tape that timing.rs wrote:
//   node crates/staff-client/examples/timing.mjs client/src/staff.wasm <tape>
import { readFileSync } from "node:fs";

const [wasmFile, tapeFile] = process.argv.slice(2);
const tape = readFileSync(tapeFile);
const { instance } = await WebAssembly.instantiate(readFileSync(wasmFile));
const { memory, input, output, receive, order, commands } = instance.exports;
const times = { receive: [], commands: [] };
let at = 4;
for (let n = tape.readUInt32LE(0); n > 0; n--) {
  const kind = tape.readUInt8(at);
  const length = tape.readUInt32LE(at + 5);
  const bytes = tape.subarray(at + 9, at + 9 + length);
  at += 9 + length;
  if (kind === 3) {
    const start = performance.now();
    const given = commands();
    times.commands.push(performance.now() - start);
    const same = Buffer.compare(new Uint8Array(memory.buffer, output(), given), bytes) === 0;
    if (!same) throw new Error("not what the native build answered");
    continue;
  }
  const to = input(length);
  new Uint8Array(memory.buffer, to, length).set(bytes);
  const start = performance.now();
  const result = kind === 1 ? receive() : order();
  if (kind === 1) times.receive.push(performance.now() - start);
  if (result < 0 || (kind === 2 && result !== 0)) throw new Error(`call failed: ${result}`);
}
for (const [what, all] of Object.entries(times)) {
  all.sort((a, b) => a - b);
  const ms = (x) => `${x.toFixed(2)}ms`;
  const mean = all.reduce((a, b) => a + b, 0) / all.length;
  const rank = (q) => ms(all[Math.floor((all.length - 1) * q)]);
  console.log(`  wasm ${what}: mean ${ms(mean)}, median ${rank(0.5)}, 99% ${rank(0.99)}, longest ${rank(1)}`);
}
console.log(`  wasm memory: ${(memory.buffer.byteLength / 1048576).toFixed(1)}MiB`);
