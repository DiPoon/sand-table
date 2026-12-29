// The checks in a browser (e2e/, perf/) name their servers through e2e/ports.ts. One that writes an address or a port by itself
// stays there when E2E_PORT_BASE moves the others, and then plays on the server of whoever runs the checks next to it.
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { port, SPAN, url, USUAL } from "../e2e/ports";

const ROOT = resolve(import.meta.dirname, "..");
const ADDRESS = /(?:127\.0\.0\.1|0\.0\.0\.0|localhost|\[::1\]):\d/;
/** What a check may write the usual port into. */
const NAMED = /\b(?:url|port|at|moved)\(\d+\)/g;

/** Why a line of a check would not move with the others. */
function fixed(line: string): string | null {
  if (/^\s*(?:\/\/|\/?\*)/.test(line)) return null;
  if (ADDRESS.test(line)) return "an address";
  const numbers = line.replace(NAMED, "").match(/(?<![\w.])\d{4}(?![\w.])/g) ?? [];
  return numbers.some((n) => Number(n) >= USUAL && Number(n) < USUAL + SPAN) ? "a port" : null;
}

describe("the ports of the browser checks", () => {
  it("are written nowhere but through url() and port()", () => {
    const files = ["e2e", "perf"].flatMap((dir) => readdirSync(resolve(ROOT, dir), { recursive: true, encoding: "utf8" })
      .filter((file) => /\.[cm]?[jt]sx?$/.test(file)).map((file) => `${dir}/${file.replaceAll("\\", "/")}`))
      .filter((file) => file !== "e2e/ports.ts");
    expect(files).toContain("e2e/client.spec.ts");
    expect(files).toContain("perf/late.perf.ts");
    const found = files.flatMap((file) => readFileSync(resolve(ROOT, file), "utf8").split("\n").flatMap((line, i) => {
      const what = fixed(line);
      return what ? [`${file}:${i + 1} writes ${what}: use url(…) or port(…) of e2e/ports.ts instead: ${line.trim()}`] : [];
    }));
    expect(found, "use url(…) or port(…) of e2e/ports.ts, so that E2E_PORT_BASE moves it").toEqual([]);
  });

  it("are seen in whatever way they are written", () => {
    for (const line of [
      'test.use({ baseURL: "http://127.0.0.1:8173" });',
      'await page.goto("http://localhost:9000/");',
      "const PORT = 8173;",
      "const relay = await Relay.open(8173);",
      "test.use({ baseURL: `http://127.0.0.1:${8173}` });",
      "test.use({ baseURL: url(8172) }); const other = 8173;",
    ]) expect(fixed(line), line).not.toBeNull();
    for (const line of [
      "test.use({ baseURL: url(8173), viewport: { width: 1280, height: 760 } });",
      "const PORT = port(8173);",
      "const host = await open(browser, `http://127.0.0.1:${PORT}`);",
      "relay.delayUp(8000);",
      "// on http://127.0.0.1:8173",
    ]) expect(fixed(line), line).toBeNull();
  });

  it("refuses a port outside of the range of one run", () => {
    expect(url(USUAL)).toBe(`http://127.0.0.1:${port(USUAL)}`);
    expect(() => port(USUAL - 1)).toThrow("not among the ports");
    expect(() => port(USUAL + SPAN)).toThrow("not among the ports");
  });
});
