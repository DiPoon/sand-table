// How the end of a match, or of one faction, reads to one player. Knows the status, not the DOM.

import type { Defeat, Status, Store } from "./store";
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

/** How a match ended, for everybody. */
export function endText(status: Status, name: (id: number) => string): string {
  const { result, defeats } = status;
  switch (ending(status)) {
    case null: return S.end.playOn;
    case "nobody": return S.end.nobody;
    case "last": return S.end.last(name(result!.winner));
    case "time":
      if (!result!.winner) return S.end.timeDraw;
      // Who fell before the end is not among those compared.
      return defeats.length ? S.end.timeLeft : S.end.time;
  }
}

/** One side of the score in the top bar. */
export interface Side {
  id: number;
  score: number;
  text: string;
}

/**
 * The score as the top bar shows it: the own side first, then the two that make the most, as more
 * would take a second row. `all` has everybody. `idle` is what the own side would make with every
 * factory running, where that is more: the player can do something about it.
 */
export function scoreline({ scores, factionId, books }: Pick<Store, "scores" | "factionId" | "books">): { sides: Side[]; all: Side[]; idle: number } {
  const texts = amounts(scores);
  const all = scores.map((score, i) => ({ id: i + 1, score, text: texts[i] }))
    .sort((a, b) => Number(b.id === factionId) - Number(a.id === factionId) || b.score - a.score);
  const own = all[0]?.id === factionId ? all[0].score : Infinity;
  return { sides: all.slice(0, 3), all, idle: books.potential >= own + 1 ? books.potential : 0 };
}

/** What each side makes, with the decimals that tell different amounts apart. */
export function amounts(products: readonly number[]): string[] {
  const rounded = products.map((n) => Math.round(n * 1000));
  for (let digits = 0; ; digits++) {
    const unit = 10 ** (3 - digits);
    const cut = rounded.map((n) => Math.floor(n / unit) * unit);
    if (digits === 3 || new Set(cut).size === new Set(rounded).size) {
      return cut.map((n) => (n / 1000).toLocaleString("ko-KR", { minimumFractionDigits: digits, maximumFractionDigits: digits }));
    }
  }
}

/** How far a faction is from surrendering for want of factories. */
export interface Standing {
  id: number;
  /** The factory levels it has, in permille of those it started with. More than 1000 with those it took or built. */
  share: number;
  /** How many more levels it can lose until it surrenders, the last one included. */
  left: number;
  /** Less than as much again as the line is left. */
  near: boolean;
  fallen: boolean;
}

/**
 * Every faction the rule applies to, in the order of their IDs. Who holds a factory and its level
 * are public, so this is the same for everybody. Empty in a match without the rule.
 */
export function standings({ static: st, provinces, status }: Pick<Store, "static" | "provinces" | "status">): Standing[] {
  const limit = st?.surrenderBelow ?? 0;
  if (!limit) return [];
  const now = new Map<number, number>();
  for (const p of provinces) if (p.factory > 0) now.set(p.controller, (now.get(p.controller) ?? 0) + p.factory);
  return st!.factions.filter((f) => f.start.factoryLevels > 0).map(({ id, start }) => {
    const levels = now.get(id) ?? 0;
    const share = Math.floor((1000 * levels) / start.factoryLevels);
    const spare = 1000 * levels - limit * start.factoryLevels; // it surrenders when this is below 0
    return {
      id,
      share,
      left: spare < 0 ? 0 : Math.floor(spare / 1000) + 1,
      near: share < 2 * limit,
      // The view of the tick in which it surrendered comes before the news of it.
      fallen: spare < 0 || !!status?.defeats.some((d) => d.factionId === id),
    };
  });
}
