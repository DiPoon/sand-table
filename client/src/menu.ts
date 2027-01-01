// The maps there are to pick from before a match, and in its lobby (GET /api/menu, docs/protocol.md §8).

import { S } from "./strings";

/** One of the maps, as a match on it opens. */
export interface MapInfo {
  /** The name of the scenario. */
  scenario: string;
  /** In ticks, 0 for no limit. */
  time_limit: number;
  factions: { key: string; name: string }[];
}

export interface Menu {
  /** In the order to show them in. */
  maps: MapInfo[];
  /** The map the server was started with: for one who has never picked. */
  first: string;
  /** The map to look for an opponent on, if the server has one. */
  versus?: string;
  /** The scenario of the tutorial, if the server has one. */
  tutorial?: string;
}

/** Gives the nations the names the player is shown. */
export function named(factions: { key: string; name: string }[]) {
  for (const f of factions) f.name = S.nationNames[f.key] ?? f.name;
}

export async function fetchMenu(signal?: AbortSignal): Promise<Menu> {
  const r = await fetch("/api/menu", { signal, cache: "no-store" });
  if (!r.ok) throw new Error(`GET /api/menu: ${r.status}`);
  const menu = (await r.json()) as Menu;
  menu.maps.forEach((m) => named(m.factions));
  return menu;
}
