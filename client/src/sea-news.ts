// What happens at sea on its own and the player should hear of: supplies are sunk, a port is cut off, a crossing is shot
// at, a division was driven into the water or cannot land, an enemy came ashore. Compares each view
// with the one before. Knows the store, not the DOM.

import { Halt } from "./gen/sandtable/v1/sandtable_pb";
import { type Division, RAIL_DAY, type Store } from "./store";
import { S } from "./strings";

export type SeaEvent =
  // `province`: where most of it was, of so many `seas`.
  | { kind: "sunk"; amount: number; province: number; seas: number }
  // `quay`: it is no port yet, but the first of its land that is being built.
  | { kind: "shut" | "quay"; province: number }
  // Divisions of the player's: `province` is where they are, but for one that cannot land where it was to.
  | { kind: "struck" | "driven" | "unfit"; name: string; division: number; province: number }
  // `taken`: the province is lost already. Otherwise they still fight for it.
  | { kind: "landed"; nation: string; divisions: number; province: number; taken: boolean };

/** The same thing is not told again for so many ticks after it was. */
const QUIET = RAIL_DAY;

interface Seen {
  strength: number;
  retreating: boolean;
  unfit: boolean;
  afloat: boolean;
}

export class SeaWatch {
  private seen: Map<number, Seen> | null = null;
  private ours: boolean[] = [];
  /** What was lost since that was last told, by the sea where it was. */
  private lost = new Map<number, number>();
  /** The ports that no ship gets to, and when each was last seen so. */
  private shut = new Map<number, number>();
  /** When each thing was last told, by what it is about. */
  private told = new Map<string, number>();

  /** Starts over from a view that is not the next one: what it shows is no news. */
  reset() {
    this.seen = null;
    this.lost.clear();
    this.told.clear();
    this.shut.clear();
  }

  observe(store: Store): SeaEvent[] {
    if (store.whole) { // the whole map is nobody's own
      this.reset();
      return [];
    }
    const { seen: last, ours } = this;
    const unfit = (d: Division) => d.halt === Halt.ORGANIZATION && store.afloat(d);
    this.seen = new Map(store.divisions.map((d) => [d.id, { strength: d.strength, retreating: d.retreating, unfit: unfit(d), afloat: store.afloat(d) }]));
    this.ours = store.provinces.map((p) => !!p.own);
    const news: SeaEvent[] = [];
    // Once for as long as it lasts: the staff tries again each day, and the way seems open while it does.
    for (const [port, at] of this.shut) if (store.tick - at > QUIET) this.shut.delete(port);
    for (const province of store.supply.shut) {
      if (last && !this.shut.has(province)) news.push({ kind: store.isPort(province) ? "shut" : "quay", province });
      this.shut.set(province, store.tick);
    }
    if (!last) return news;
    const due = (key: string) => {
      const at = this.told.get(key);
      if (at !== undefined && store.tick - at < QUIET) return false;
      this.told.set(key, store.tick);
      return true;
    };
    for (const [sea, amount] of store.lostIn()) this.lost.set(sea, (this.lost.get(sea) ?? 0) + amount);
    // The first loss at once, and then what a day came to, also if the ships have stopped by then.
    if (this.lost.size && due("sunk")) {
      const [province] = [...this.lost].sort((x, y) => y[1] - x[1] || x[0] - y[0])[0];
      news.push({ kind: "sunk", amount: [...this.lost.values()].reduce((n, x) => n + x, 0), province, seas: this.lost.size });
      this.lost.clear();
    }
    const landings = new Map<string, { nation: string; divisions: number; province: number; taken: boolean }>();
    for (const d of store.divisions) {
      const before = last.get(d.id);
      if (!before || store.isShip(d)) continue;
      const { name, id: division, province } = d;
      if (!d.own) {
        if (before.afloat && !store.afloat(d) && ours[province]) {
          const by = store.static?.faction(d.faction);
          const key = `${province} ${d.faction}`;
          const there = landings.get(key) ?? { nation: by?.name || by?.key || "?", divisions: 0, province, taken: !this.ours[province] };
          there.divisions++;
          landings.set(key, there);
        }
        continue;
      }
      if (!store.afloat(d)) continue;
      // Nothing but warships takes strength from a division at sea.
      if (before.afloat && d.strength < before.strength && due(`struck ${division}`)) news.push({ kind: "struck", name, division, province });
      if (before.retreating && !d.retreating && !d.path.length) news.push({ kind: "driven", name, division, province });
      if (unfit(d) && !before.unfit && due(`unfit ${division}`)) news.push({ kind: "unfit", name, division, province: d.path[0] ?? province });
    }
    for (const [key, landing] of landings) if (due(`landed ${key}`)) news.push({ kind: "landed", ...landing });
    return news;
  }
}

/** One line for each kind of thing that happened, and where it leads: the first place, or the divisions it is about. */
export function seaNotices(
  events: readonly SeaEvent[], nameOf: (province: number) => string, amountOf: (products: number) => string,
): { text: string; urgent: boolean; province: number; divisions: number[] }[] {
  const out: { text: string; urgent: boolean; province: number; divisions: number[] }[] = [];
  const landed = events.filter((e) => e.kind === "landed");
  for (const first of landed) {
    const theirs = landed.filter((e) => e.nation === first.nation && e.taken === first.taken);
    if (theirs[0] !== first) continue;
    const { nation, province, taken } = first;
    const count = theirs.reduce((n, e) => n + e.divisions, 0);
    out.push({ text: S.seaNews.landed(nation, count, nameOf(province), theirs.length, taken), urgent: true, province, divisions: [] });
  }
  for (const kind of ["driven", "unfit", "struck"] as const) {
    const about = events.flatMap((e) => (e.kind === kind ? [e] : []));
    if (!about.length) continue;
    const [{ name, province }] = about;
    const divisions = [...new Set(about.map((e) => e.division))];
    out.push({ text: S.seaNews[kind](S.seaNews.several(name, divisions.length), nameOf(province)), urgent: true, province, divisions });
  }
  for (const kind of ["shut", "quay"] as const) {
    const shut = events.filter((e) => e.kind === kind);
    if (!shut.length) continue;
    const [{ province }] = shut;
    out.push({ text: S.seaNews[kind](shut.map((e) => nameOf(e.province)).join(", ")), urgent: true, province, divisions: [] });
  }
  const sunk = events.filter((e) => e.kind === "sunk");
  if (sunk.length) {
    const amount = sunk.reduce((n, e) => n + e.amount, 0);
    const [{ province, seas }] = sunk;
    out.push({ text: S.seaNews.sunk(amountOf(Math.max(1, amount)), nameOf(province), seas), urgent: true, province, divisions: [] });
  }
  return out;
}
