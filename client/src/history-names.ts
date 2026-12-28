// What the units of the record are called: short on the map, in full under the pointer.

import type { Corps, HistoryDivision } from "./history";
import { S } from "./strings";

/** Divisions that go by a name. Their codes are those of the tables (data/history/README.md). */
const NAMED = S.history.named;

/** A corps as the tables write it: a number, what kind it is, and whether the source has doubts. */
export function corpsName(number: string): { roman: string; kind: string; doubt: boolean } {
  const doubt = number.endsWith("?");
  const bare = doubt ? number.slice(0, -1) : number;
  const m = /^([IVXL]*)(PZ|GEB|SCHN|KAV|NORW|P|K|M)?$/.exec(bare);
  if (!m) return { roman: bare, kind: "", doubt };
  return { roman: m[1], kind: m[2] ? S.history.corpsKinds[m[2]] : "", doubt };
}

export function corpsLabel(number: string): string {
  const { roman, kind, doubt } = corpsName(number);
  return (roman || kind) + (doubt ? "?" : "");
}

export function corpsTitle({ nation, number }: Pick<Corps, "nation" | "number">): string {
  const { roman, kind, doubt } = corpsName(number);
  return S.history.corps(S.history.nations[nation] ?? nation, roman, kind) + (doubt ? "?" : "");
}

/** The number on the map: "?" where there is one that could not be read, and nothing where the source has none. */
export function divisionLabel({ number, states }: Pick<HistoryDivision, "number" | "states">): string {
  if (states.includes("unread")) return "?";
  return NAMED[number]?.[0] ?? number;
}

export function divisionTitle(d: HistoryDivision): string {
  const { nations, kinds, numbered, unnumbered, unread } = S.history;
  const nation = nations[d.nation] ?? d.nation;
  const size = S.history.sizes[d.brigade ? "brigade" : "division"];
  if (d.states.includes("unread")) return unread(nation, kinds[d.kind], size);
  if (!d.number || d.number === "X") return unnumbered(nation, kinds[d.kind], size);
  const named = NAMED[d.number];
  return named ? `${nation} ${named[1]}` : numbered(nation, d.number, kinds[d.kind], size);
}

/** Short on the map, where the colour tells whose it is. */
export const formationLabel = (name: string) => name.replace(/^소련 |\((?:독일|핀란드|소련)\)$/g, "");
