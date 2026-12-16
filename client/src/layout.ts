// Where the economy map puts the stock bar, the factory and the markers of a
// province: one row below the counters, in pixels from the province's site.
// Kept apart from the drawing so that a test can go through the zooms: from
// the one where factories show, nothing in the row leaves the province or
// covers another part. Further out a bar keeps its least width, and can be
// wider than a small cell.

export interface Span {
  left: number;
  right: number;
}

export interface Factory {
  /** The middle of the icon, and half its width. */
  x: number;
  r: number;
  font: number;
  numbered: boolean;
}

export interface FacilityLayout {
  /** The stock bar, without its frame. */
  bar?: Span;
  factory?: Factory;
}

/** Smallest cell with factories, and with the numbers of the row. */
export const FACTORY_CELL = 32;
export const NUMBER_CELL = 52;
export const MIN_BAR = 12;
/** What the red frame of a halted hub adds on each side of the bar. */
export const BAR_FRAME = 3.25;
/** What the outline adds on each side of an icon, and the halo around a number. */
export const ICON_LINE = 0.6;
export const HALO = 1.5;
/** From the icon to its number. */
export const NUMBER_GAP = 2;
/** Between a marker and what is next to it, outlines included. */
export const MARKER_GAP = 1.5;

/** Upper bound of the width of a number in the map's bold font. */
export const numberWidth = (level: number, font: number) => String(level).length * font * 0.7;

/** `cell` is the spacing of the province on the screen, `level` that of its factory (0 = none). */
export function facilityLayout(cell: number, stock: boolean, level: number): FacilityLayout {
  const half = cell / 2;
  if (level <= 0 || cell < FACTORY_CELL) {
    const w = Math.max(16, Math.min(64, cell * 0.6));
    return stock ? { bar: { left: -w / 2, right: w / 2 } } : {};
  }
  const r = Math.max(4, Math.min(8, cell * 0.09));
  const font = Math.max(9, Math.floor(r * 1.7)); // rounded up, it could outgrow the cell for a moment
  const number = r + NUMBER_GAP + numberWidth(level, font) + HALO;
  if (!stock) {
    const numbered = cell >= NUMBER_CELL;
    const x = Math.min(cell * 0.27, half - (numbered ? number : r + ICON_LINE));
    return { factory: { x, r, font, numbered } };
  }
  // The bar on the left and the factory on the right.
  const w = Math.max(MIN_BAR, Math.min(64, cell * 0.4));
  const left = Math.max(-cell * 0.22 - w / 2, -half + BAR_FRAME);
  const bar = { left, right: left + w };
  const x = Math.max(cell * 0.13, bar.right + BAR_FRAME + ICON_LINE + r);
  return { bar, factory: { x, r, font, numbered: cell >= NUMBER_CELL && x + number <= half } };
}

/** The stock bar from the site down: its top and height. The factory is centred on it. A battle takes two rows of counters. */
export function facilityRow(cell: number, inBattle: boolean) {
  const h = Math.max(5, Math.min(10, cell * 0.12));
  const top = cell * (inBattle ? 0.4 : 0.22);
  return { top, h, middle: top + h / 2 };
}

/** How far below the site the markers are: in a battle next to a factory, as low as it, clear of the counters. */
export function markerDrop(cell: number, level: number, inBattle: boolean): number {
  const beside = facilityLayout(cell, false, level).factory !== undefined;
  return inBattle && beside ? facilityRow(cell, true).middle : cell * 0.3;
}

/**
 * The middles of the star or square, `half` wide to each side, and of the
 * diamond of a hub (`hub` likewise), in a province without a stock bar. They
 * have their usual places, and move left as far as the factory needs. `room`
 * is how far to the right of the marker its points may reach.
 */
export function markerLayout(cell: number, level: number, half: number, hub: number) {
  const { factory } = facilityLayout(cell, false, level);
  if (!factory) return { marker: 0, hub: -cell * 0.22, room: Infinity };
  const end = factory.x - factory.r - ICON_LINE - MARKER_GAP;
  const marker = Math.min(0, end - half);
  const taken = half > 0 ? marker - half - MARKER_GAP : end;
  return { marker, hub: Math.min(-cell * 0.22, taken - hub), room: end - marker };
}
