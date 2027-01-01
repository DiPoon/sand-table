// The maps there are to pick from before a match, and in its lobby (GET /api/menu, docs/protocol.md §8).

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
  /** The scenario of the tutorial, if the server has one. */
  tutorial?: string;
}

export async function fetchMenu(signal?: AbortSignal): Promise<Menu> {
  const r = await fetch("/api/menu", { signal, cache: "no-store" });
  if (!r.ok) throw new Error(`GET /api/menu: ${r.status}`);
  return (await r.json()) as Menu;
}
