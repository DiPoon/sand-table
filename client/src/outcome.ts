// How the end of a match, or of one faction, reads to one player. Knows the status, not the DOM.

import type { Defeat, Status } from "./store";
import { S } from "./strings";

/** What became of a faction that fell: who, why, and where the land it had left went. */
export function fallText(fall: Defeat, mine: number, name: (id: number) => string): string {
  return S.end.fell(name(fall.factionId), fallStory(fall, mine, name));
}

/** The same without its name, for a place that has it already. */
export function fallStory({ cause, heir, left }: Defeat, mine: number, name: (id: number) => string): string {
  if (left === 0) return S.end.why[cause];
  const land = heir === 0 ? S.end.unclaimed(left) : heir === mine ? S.end.inherited(left) : S.end.heir(name(heir), left);
  return `${S.end.why[cause]} ${land}`;
}

/** What became of several that fell at once. With one it is the whole story. */
export function fallsText(falls: readonly Defeat[], mine: number, name: (id: number) => string): string {
  if (falls.length === 1) return fallText(falls[0], mine, name);
  const inherited = falls.reduce((n, f) => n + (f.heir === mine ? f.left : 0), 0);
  return [S.end.fellMany(falls.map((f) => name(f.factionId))), inherited ? S.end.inherited(inherited) : ""].filter(Boolean).join(" ");
}

/** Why a match is over: the time was up, or one side or none is left. */
export function ending({ result, defeats }: Status): "time" | "last" | "nobody" | null {
  if (!result) return null;
  const standing = result.factions.length - defeats.length;
  return standing <= 0 ? "nobody" : standing === 1 && result.winner ? "last" : "time";
}

/** A faction that fell before the end has lost, even when the others end in a draw. */
export function verdict({ result, defeats }: Status, mine: number): "won" | "lost" | "draw" {
  if (!result) return "lost"; // out, while the others play on
  if (result.winner === mine) return "won";
  const allFell = defeats.length >= result.factions.length;
  return result.winner === 0 && (allFell || !defeats.some((d) => d.factionId === mine)) ? "draw" : "lost";
}

/** What each side gathers, with the decimals that tell different amounts apart. */
export function gatherings(gathered: readonly number[]): string[] {
  const amounts = gathered.map((n) => Math.round(n * 1000));
  for (let digits = 0; ; digits++) {
    const unit = 10 ** (3 - digits);
    const cut = amounts.map((n) => Math.floor(n / unit) * unit);
    if (digits === 3 || new Set(cut).size === new Set(amounts).size) {
      return cut.map((n) => (n / 1000).toLocaleString("ko-KR", { minimumFractionDigits: digits, maximumFractionDigits: digits }));
    }
  }
}
