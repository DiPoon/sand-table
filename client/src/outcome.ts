// How the end of a match reads to one player. Knows the status, not the DOM.

import type { MatchResult, Status } from "./store";

/** A faction that fell before the end has lost, even when the others end in a draw. */
export function verdict({ result, defeats }: Status, mine: number): "won" | "lost" | "draw" {
  if (!result) return "lost"; // out, while the others play on
  if (result.winner === mine) return "won";
  const allFell = defeats.length >= result.factions.length;
  return result.winner === 0 && (allFell || !defeats.some((d) => d.factionId === mine)) ? "draw" : "lost";
}

/** What each side gathered, with the decimals that tell different amounts apart. */
export function gatherings({ factions }: MatchResult): string[] {
  const amounts = factions.map((f) => Math.round(f.gathered * 1000));
  for (let digits = 0; ; digits++) {
    const unit = 10 ** (3 - digits);
    const cut = amounts.map((n) => Math.floor(n / unit) * unit);
    if (digits === 3 || new Set(cut).size === new Set(amounts).size) {
      return cut.map((n) => (n / 1000).toLocaleString("ko-KR", { minimumFractionDigits: digits, maximumFractionDigits: digits }));
    }
  }
}
