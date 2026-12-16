// Where the economy map puts the stock bar and the factory of a province, in
// pixels from its site. Kept apart from the drawing so that a test can go
// through every zoom: nothing may leave its province or cover another part.

export interface Span {
  left: number;
  right: number;
}

export interface FacilityLayout {
  /** The stock bar, without its frame. */
  bar?: Span;
  /** The factory: the middle of its icon and half its width. */
  factory?: { x: number; r: number; font: number; numbered: boolean };
}

/** Smallest cell with factories, and with numbers. */
export const FACTORY_CELL = 32;
export const NUMBER_CELL = 52;
/** What the red frame of a halted hub adds on each side of the bar. */
export const BAR_FRAME = 3.25;
/** What the outline adds on each side of the icon, and the halo around the number. */
export const ICON_LINE = 0.6;
export const HALO = 1.5;
/** From the icon to its number. */
export const NUMBER_GAP = 2;

/** Upper bound of the width of a number in the map's bold font. */
export const numberWidth = (level: number, font: number) => String(level).length * font * 0.7;

/** `cell` is the spacing of the province on the screen, `level` that of its factory (0 = none). */
export function facilityLayout(cell: number, stock: boolean, level: number): FacilityLayout {
  const half = cell / 2;
  const shown = level > 0 && cell >= FACTORY_CELL;
  if (!shown) {
    const w = Math.max(16, Math.min(64, cell * 0.6));
    return stock ? { bar: { left: -w / 2, right: w / 2 } } : {};
  }
  const r = Math.max(4, Math.min(8, cell * 0.09));
  const font = Math.max(9, Math.round(r * 1.7));
  const number = r + NUMBER_GAP + numberWidth(level, font) + HALO;
  if (!stock) {
    const numbered = cell >= NUMBER_CELL;
    const x = Math.min(cell * 0.27, half - (numbered ? number : r + ICON_LINE));
    return { factory: { x, r, font, numbered } };
  }
  // The bar on the left and the factory on the right share the row.
  const w = Math.min(64, cell * 0.4);
  const left = Math.max(-cell * 0.22 - w / 2, -half + BAR_FRAME);
  const bar = { left, right: left + w };
  const x = Math.max(cell * 0.13, bar.right + BAR_FRAME + ICON_LINE + r);
  return { bar, factory: { x, r, font, numbered: cell >= NUMBER_CELL && x + number <= half } };
}
