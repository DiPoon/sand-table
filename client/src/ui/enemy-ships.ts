// The enemies at sea that are in sight: a button beside the map modes that says how many, and the list it opens. The
// lines stay while what they say changes, and none moves while the pointer is on the list, so that a click finds the
// one it was meant for however often a view arrives.

import { byDanger, danger, type EnemyGroup, supplied } from "../enemy-ships";
import { placeName } from "../names";
import { factionColor } from "../palette";
import type { Store } from "../store";
import { S } from "../strings";
import { el, swatch } from "./dom";

interface Row {
  root: HTMLElement;
  color: HTMLElement;
  who: HTMLElement;
  place: HTMLElement;
  supply: HTMLElement;
  chase: HTMLButtonElement;
  province: number;
  units: readonly number[];
}

/** Leaves a text alone that says the same already. */
function write(e: HTMLElement, text: string) {
  if (e.textContent !== text) e.textContent = text;
}

export class EnemyShipsList {
  readonly root: HTMLElement;
  private readonly button: HTMLButtonElement;
  private readonly badge: HTMLElement;
  private readonly empty: HTMLElement;
  private readonly list: HTMLElement;
  private readonly rows = new Map<number, Row>();
  private last: { store: Store; groups: readonly EnemyGroup[] } | null = null;

  /** The button goes into `bar`, the list over `map`. `show` brings a province to the middle of the map, `chase` sends the picked warships after these units, `opened` makes room for the list. */
  constructor(bar: HTMLElement, map: HTMLElement, private readonly show: (province: number) => void, private readonly chase: (units: readonly number[]) => void, private readonly opened: () => void) {
    this.button = el("button", "enemies-button", bar, S.enemies.title);
    this.button.type = "button";
    this.button.title = S.enemies.hint;
    this.button.hidden = true;
    this.button.setAttribute("aria-expanded", "false");
    this.badge = el("span", "badge", this.button);
    this.badge.hidden = true;
    this.button.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for pausing
    this.button.addEventListener("click", () => this.open(!!this.root.hidden));
    this.root = el("section", "enemies", map);
    this.root.setAttribute("aria-label", S.enemies.title);
    this.root.hidden = true;
    this.empty = el("p", "muted", this.root, S.enemies.none);
    this.list = el("ul", "", this.root);
    this.list.addEventListener("pointerleave", () => this.draw());
    this.root.addEventListener("pointerdown", (e) => {
      if ((e.target as HTMLElement).closest("button")) e.preventDefault();
    });
  }

  open(open: boolean) {
    if (open === !this.root.hidden) return;
    this.root.hidden = !open;
    this.button.setAttribute("aria-expanded", String(open));
    this.button.classList.toggle("active", open);
    if (!open) return;
    this.opened();
    this.draw();
  }

  update(store: Store, groups: readonly EnemyGroup[]) {
    this.last = { store, groups };
    const none = store.whole || !store.static?.unitTypes.some((t) => t.naval);
    if (none) this.open(false);
    if (this.button.hidden !== none) this.button.hidden = none;
    // Only what is there to be found.
    const ships = groups.reduce((n, g) => n + g.ships, 0);
    const divisions = groups.reduce((n, g) => n + g.divisions, 0);
    if (this.badge.hidden !== !(ships + divisions)) this.badge.hidden = !(ships + divisions);
    write(this.badge, String(ships + divisions));
    const hint = ships + divisions ? `${S.enemies.units(ships, divisions)} · ${S.enemies.hint}` : S.enemies.hint;
    if (this.button.title !== hint) this.button.title = hint;
    this.draw();
  }

  private draw() {
    if (!this.last || this.root.hidden) return;
    const { store, groups } = this.last;
    const st = store.static!;
    const over = supplied(store);
    const listed = groups.map((g) => [g, danger(store, st, g, over)] as const).sort(byDanger);
    const held = this.list.matches(":hover");
    const gone = new Set(this.rows.keys());
    for (const [g, { near, supply }] of listed) {
      gone.delete(g.id);
      const row = this.rows.get(g.id) ?? this.row(g.id);
      const nation = st.faction(g.faction);
      const seen = g.ships + g.divisions > 0;
      row.province = g.province;
      row.units = g.units.map((u) => u.id);
      if (row.chase.hidden !== !seen) row.chase.hidden = !seen;
      row.color.style.background = factionColor(g.faction);
      write(row.who, `${nation?.name || nation?.key || "?"} ${seen ? S.enemies.units(g.ships, g.divisions) : S.enemies.units(...count(g))}`);
      // Right off the land of the player's it goes by that, whichever shore of the sea is nearer.
      const mine = near && placeName(st, near.land);
      const at = near?.steps === 1 ? S.enemies.offMine(mine!) : placeName(st, g.province);
      write(row.place, [
        seen ? at : S.enemies.lastSeen(at),
        near && near.steps > 1 && S.enemies.near(mine!, near.steps),
        seen && g.hidden > 0 && S.enemies.hidden(g.hidden),
      ].filter(Boolean).join(" · "));
      if (row.supply.hidden !== !supply) row.supply.hidden = !supply;
      row.root.classList.toggle("lost", !seen);
    }
    for (const id of gone) {
      const row = this.rows.get(id)!;
      if (held) row.root.classList.add("lost"); // its place is kept until the pointer has left
      else {
        row.root.remove();
        this.rows.delete(id);
      }
    }
    this.empty.hidden = this.rows.size > 0;
    if (held) return;
    listed.forEach(([g], i) => {
      const { root } = this.rows.get(g.id)!;
      if (this.list.children[i] !== root) this.list.insertBefore(root, this.list.children[i] ?? null);
    });
  }

  private row(id: number): Row {
    const root = el("li", "", this.list);
    const b = el("button", "", root);
    b.type = "button";
    b.title = S.enemies.go;
    const color = b.appendChild(swatch(""));
    const row: Row = { root, color, who: el("strong", "", b), place: el("span", "place", b), supply: el("span", "supply", b, S.enemies.supply), chase: el("button", "chase", root, S.enemies.chase), province: -1, units: [] };
    row.chase.type = "button";
    row.chase.title = S.enemies.chaseHint;
    row.chase.onclick = () => this.chase(row.units);
    row.supply.hidden = true;
    b.onclick = () => this.show(row.province);
    this.rows.set(id, row);
    return row;
  }
}

/** Of those last seen there: how many are warships, and how many divisions. */
function count(g: EnemyGroup): [number, number] {
  const ships = g.units.filter((u) => u.ship).length;
  return [ships, g.units.length - ships];
}
