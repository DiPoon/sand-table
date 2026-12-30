// Where the servers of these checks listen. In the files each has its usual port, from 8091 on. With E2E_PORT_BASE all of them
// move together, so that the checks of two working folders can run at the same time on one machine. No check writes an address
// or a port in another way (src/ports.test.ts).

export const USUAL = 8091;
/** So many ports from the first one on belong to one run. Those of `make perf` and `make client-sync` are among them. */
export const SPAN = 109;

const base = Number(process.env.E2E_PORT_BASE || USUAL);
if (!Number.isInteger(base) || base < 1024 || base + SPAN > 65_536) throw new Error(`E2E_PORT_BASE is no port to start from: ${process.env.E2E_PORT_BASE}`);

/** The port of the server that usually listens on `usual`. */
export function port(usual: number): number {
  if (usual < USUAL || usual >= USUAL + SPAN) throw new Error(`${usual} is not among the ports of the checks, ${USUAL} to ${USUAL + SPAN - 1}`);
  return base + usual - USUAL;
}

/** The address of that server. */
export const url = (usual: number) => address(port(usual));

/** The address of a port as it is: one that port() gave, or that was found while the check runs. */
export const address = (real: number) => `http://127.0.0.1:${real}`;
