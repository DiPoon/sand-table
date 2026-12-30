// late.mjs <port> <ms> <server on a free port…>: starts the server, which is to find a port itself, and stands before it on <port>. What the
// server says gets to the browser so much later, and what the browser says goes through at once: the page always looks at a match
// that is some ticks further already. With E2E_LATE=300 every server of the checks is started this way (playwright.config.ts).
// It learns the port from the line "listening addr=…" in the log of the server: without that line nothing is served.
import { spawn } from "node:child_process";
import { connect, createServer } from "node:net";

const [port, ms, command, ...args] = process.argv.slice(2);
const server = spawn(command, args, { stdio: ["ignore", "ignore", "pipe"] });
const stop = () => {
  server.kill("SIGTERM");
  process.exit(0);
};
process.on("SIGTERM", stop);
process.on("SIGINT", stop);
server.on("error", (e) => {
  console.error(`${command}: ${e.message}`);
  process.exit(1);
});
server.on("exit", (code) => process.exit(code ?? 1));

let said = "";
let open = false;
server.stderr.on("data", (data) => {
  process.stderr.write(data);
  if (open) return;
  said += data;
  const at = /listening addr=[\d.]+:(\d+)/.exec(said);
  if (!at) return;
  open = true;
  createServer((near) => {
    const far = connect(Number(at[1]), "127.0.0.1");
    near.setNoDelay(true);
    far.setNoDelay(true);
    near.pipe(far);
    // Each waits as long as the one before it, so that none overtakes another.
    far.on("data", (chunk) => setTimeout(() => near.writable && near.write(chunk), Number(ms)));
    far.on("end", () => setTimeout(() => near.end(), Number(ms)));
    near.on("error", () => far.destroy());
    far.on("error", () => near.destroy());
    near.on("close", () => far.destroy());
  }).listen(Number(port), "127.0.0.1");
});
