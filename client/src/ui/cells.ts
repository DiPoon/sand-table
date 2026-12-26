// Who stands where on a map without fog: the panel of the provinces that were clicked, and the nations by their colours.
// For a match that is over, watched again (replay.ts), and for one that only opponents are left in (game.ts).

import type { Camera, MapGeometry, Point } from "../geometry";
import { factionColor, type Highlight, type Renderer } from "../render";
import { countOf } from "../roster";
import type { Division, StaticInfo, Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";
import { provinceName } from "./works";

/** The provinces that a click at this point is about: one, or those under a marker of divisions that stand together. */
export function cellsAt(p: Point, renderer: Renderer, cam: Camera, geo: MapGeometry, store: Store): number[] {
  const hit = renderer.hit(p);
  // From far a marker stands for the divisions of the provinces around it.
  if (hit && "stack" in hit) {
    const cells = new Map<number, number>();
    for (const id of hit.stack) {
      const at = store.division(id)?.province;
      if (at === undefined) continue; // gone since the map was drawn
      cells.set(at, (cells.get(at) ?? 0) + 1);
    }
    return [...cells].sort(([a, n], [b, m]) => m - n || a - b).map(([at]) => at);
  }
  const at = geo.find(cam.toWorld(p));
  return at >= 0 ? [at] : [];
}

/** The nations by their colours. */
export function nationsList(parent: HTMLElement, st: StaticInfo): HTMLElement {
  const nations = el("ul", "replay-nations", parent);
  nations.setAttribute("aria-label", S.replay.nations);
  for (const f of st.factions) {
    const li = el("li", "", nations);
    swatch(factionColor(f.id), li);
    li.append(f.name || f.key);
  }
  return nations;
}

export class CellsPanel {
  private readonly root: HTMLElement;
  private readonly title: HTMLElement;
  private readonly body: HTMLElement;
  private cells: readonly number[] = [];

  /** `hl` is told which provinces are chosen. `closed`: the player closed the panel. */
  constructor(parent: HTMLElement, private readonly hl: Highlight, closed: () => void) {
    this.root = el("aside", "panel replay-panel", parent);
    this.root.hidden = true;
    const head = el("div", "replay-head", this.root);
    this.title = el("h2", "", head);
    const close = el("button", "close", head, "×");
    close.type = "button";
    close.title = S.replay.close;
    close.setAttribute("aria-label", S.replay.close);
    close.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for playing
    close.addEventListener("click", closed);
    this.body = el("div", "panel-body", this.root);
  }

  pick(cells: readonly number[], store: Store) {
    this.cells = cells;
    this.hl.province = cells.length === 1 ? cells[0] : -1;
    this.hl.listed = cells.length > 1 ? cells : [];
    this.body.scrollTop = 0;
    this.fill(store);
  }

  /** Lists the divisions of the chosen provinces as they stand now, by nation. The provinces stay chosen while time moves. */
  fill(store: Store) {
    const { cells } = this;
    const st = store.static!;
    this.root.hidden = !cells.length;
    if (!cells.length) return;
    this.title.textContent = S.replay.cells(provinceName(store, cells[0]), cells.length - 1);
    const { scrollTop } = this.body;
    this.body.replaceChildren();
    if (cells.length === 1) {
      const p = store.provinces[cells[0]];
      const owner = st.faction(p?.controller ?? 0);
      const line = el("p", "replay-owner", this.body);
      if (owner) {
        swatch(factionColor(owner.id), line);
        line.append(owner.name || owner.key);
      }
      const facts = [p?.factory && S.replay.level(S.factory, p.factory), p?.hub && S.replay.level(S.supplyHub, p.hub)];
      for (const fact of facts) if (fact) el("span", "muted", line, fact);
    }
    const chosen = new Set(cells);
    const by = new Map<number, Division[]>();
    for (const d of store.divisions) {
      if (!chosen.has(d.province)) continue;
      const list = by.get(d.faction);
      if (list) list.push(d);
      else by.set(d.faction, [d]);
    }
    if (!by.size) el("p", "muted", this.body, S.replay.empty);
    for (const [id, list] of [...by].sort(([a, x], [b, y]) => y.length - x.length || a - b)) {
      const faction = st.faction(id);
      const title = el("h3", "", this.body);
      title.dataset.faction = faction?.key;
      swatch(factionColor(id), title);
      title.append(`${faction?.name || faction?.key} · ${countOf(store, list)}`);
      const rows = el("ul", "replay-divisions", this.body);
      for (const d of list) {
        const li = el("li", "", rows);
        const type = st.unitTypes[d.type];
        el("span", "name", li, d.name);
        el("span", "muted", li, [type?.name || type?.key, d.retreating && S.replay.retreating].filter(Boolean).join(" · "));
        el("span", "state", li, S.replay.condition(d.strength, type?.maxStrength ?? 0, d.org, type?.maxOrg ?? 0));
      }
    }
    this.body.scrollTop = scrollTop;
  }
}
