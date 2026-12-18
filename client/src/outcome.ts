// How the end of a match, or of one faction, reads to one player. Knows the status, not the DOM.

import type { Defeat, Status } from "./store";
import { S } from "./strings";

/** What became of a faction that fell: who, why, and where the land it had left went. */
export function fallText({ factionId, cause, heir, left }: Defeat, mine: number, name: (id: number) => string): string {
  const fell = S.end.fell(name(factionId), S.end.why[cause]);
  if (left === 0) return fell;
  const land = heir === 0 ? S.end.unclaimed(left) : heir === mine ? S.end.inherited(left) : S.end.heir(name(heir), left);
  return `${fell} ${land}`;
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
