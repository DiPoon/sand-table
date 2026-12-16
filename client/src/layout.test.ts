import { expect, test } from "vitest";
import {
  BAR_FRAME, FACTORY_CELL, facilityLayout, facilityRow, HALO, ICON_LINE, markerDrop, markerLayout, MIN_BAR, NUMBER_CELL, NUMBER_GAP, numberWidth,
} from "./layout";

const LEVELS = [0, 1, 9, 10];
const CELLS = Array.from({ length: 4000 }, (_, i) => FACTORY_CELL + i * 0.05);

/** The digits of the widest font the map falls back to. */
const width = (level: number, font: number) => String(level).length * font * 0.696;

/** What a factory covers, with its number. */
function extent(level: number, { x, r, font, numbered }: NonNullable<ReturnType<typeof facilityLayout>["factory"]>) {
  return { left: x - r - ICON_LINE, right: x + r + (numbered ? NUMBER_GAP + width(level, font) + HALO : ICON_LINE) };
}

test("the stock and the factory stay in their province and apart", () => {
  for (const cell of CELLS) {
    for (const stock of [true, false]) {
      for (const level of LEVELS) {
        const { bar, factory } = facilityLayout(cell, stock, level);
        const at = `cell ${cell}, stock ${stock}, level ${level}`;
        expect([!!bar, !!factory], at).toEqual([stock, level > 0]);
        if (bar) {
          expect(bar.right - bar.left, at).toBeGreaterThanOrEqual(MIN_BAR - 1e-9);
          expect(bar.left - BAR_FRAME, at).toBeGreaterThanOrEqual(-cell / 2 - 1e-9);
          expect(bar.right + BAR_FRAME, at).toBeLessThanOrEqual(cell / 2 + 1e-9);
        }
        if (factory) {
          const { left, right } = extent(level, factory);
          expect(right, at).toBeLessThanOrEqual(cell / 2 + 1e-9);
          expect(left, at).toBeGreaterThanOrEqual(bar ? bar.right + BAR_FRAME - 1e-9 : -cell / 2);
        }
      }
    }
  }
});

test("markers make room for the factory and stay in the province", () => {
  for (const cell of CELLS) {
    for (const level of LEVELS) {
      // As the map draws them: a star, a square, or neither.
      for (const half of [Math.max(5, Math.min(12, cell * 0.12)), Math.max(2.5, Math.min(7, cell * 0.06)), 0]) {
        const hub = Math.max(3, Math.min(6, cell * 0.05));
        const row = markerLayout(cell, level, half, hub);
        const at = `cell ${cell}, level ${level}, half ${half}`;
        const { factory } = facilityLayout(cell, false, level);
        if (!factory) {
          expect(row, at).toEqual({ marker: 0, hub: -cell * 0.22, room: Infinity }); // as on the other maps
          continue;
        }
        const { left } = extent(level, factory);
        expect(row.marker, at).toBeLessThanOrEqual(0);
        expect(row.marker + half, at).toBeLessThan(left);
        expect(row.marker + row.room, at).toBeLessThanOrEqual(left);
        expect(row.marker + row.room, at).toBeGreaterThan(left - 2); // all there is, for the points
        expect(row.hub + hub, at).toBeLessThan(Math.min(left, half > 0 ? row.marker - half : Infinity));
        expect(row.hub - hub, at).toBeGreaterThanOrEqual(-cell / 2);
      }
    }
  }
});

test("the points of a province with a factory show when zoomed in", () => {
  for (const cell of CELLS.filter((c) => c >= 120)) {
    const half = Math.min(7, cell * 0.06);
    const { room } = markerLayout(cell, 1, half, 6);
    expect(half + 3 + width(3, 11) + HALO, `cell ${cell}`).toBeLessThanOrEqual(room);
  }
});

test("in a battle the markers go down to the factory", () => {
  for (const cell of CELLS) {
    expect(markerDrop(cell, 2, true)).toBe(facilityRow(cell, true).middle);
    expect(markerDrop(cell, 2, true)).toBeGreaterThan(markerDrop(cell, 2, false));
    // Without a factory, and on the other maps, they stay where they always are.
    for (const inBattle of [true, false]) expect(markerDrop(cell, 0, inBattle)).toBe(cell * 0.3);
  }
});

test("a level shows from some zoom on, without flickering", () => {
  const from = (stock: boolean, level: number) => {
    const shown = CELLS.map((cell) => facilityLayout(cell, stock, level).factory!.numbered);
    const first = shown.indexOf(true);
    expect(shown.slice(first), `stock ${stock}, level ${level}`).not.toContain(false);
    return CELLS[first];
  };
  for (const level of [1, 9, 10]) expect(from(false, level)).toBeCloseTo(NUMBER_CELL);
  expect(from(true, 9)).toBeCloseTo(NUMBER_CELL);
  expect(from(true, 10)).toBeLessThan(60); // two digits next to a stock need a little more
  expect(numberWidth(10, 10)).toBeGreaterThanOrEqual(width(10, 10));
  expect(facilityLayout(FACTORY_CELL - 1, true, 3).factory).toBeUndefined();
});
