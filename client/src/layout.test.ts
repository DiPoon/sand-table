import { expect, test } from "vitest";
import {
  BAR_FRAME, DOT_CELL, FACTORY_CELL, facilityLayout, facilityRow, HALO, hubMarker, ICON_LINE, MIN_BAR, NUMBER_CELL, NUMBER_GAP, numberWidth,
} from "./layout";

const LEVELS = [0, 1, 9, 10];
const CELLS = Array.from({ length: 4000 }, (_, i) => FACTORY_CELL + i * 0.05);

/** The digits of the widest font the map falls back to. */
const width = (level: number, font: number) => String(level).length * font * 0.696;

/** What a factory covers, with its number. */
function extent(level: number, { x, r, font, numbered }: NonNullable<ReturnType<typeof facilityLayout>["factory"]>) {
  return { left: x - r - ICON_LINE, right: x + r + (numbered ? NUMBER_GAP + width(level, font) + HALO : ICON_LINE) };
}

// Every size and level there is: more than the usual 5 s on a busy machine.
test("the stock and the factory stay in their province and apart", { timeout: 60_000 }, () => {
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

test("the marker of a hub makes room for the factory and stays in the province", { timeout: 60_000 }, () => {
  for (const cell of CELLS) {
    const half = Math.max(3, Math.min(6, cell * 0.05));
    for (const level of LEVELS) {
      for (const inBattle of [true, false]) {
        const at = `cell ${cell}, level ${level}, in battle ${inBattle}`;
        const { x, y } = hubMarker(cell, level, inBattle, half);
        const { factory } = facilityLayout(cell, false, level);
        if (!factory) {
          expect({ x, y }, at).toEqual({ x: -cell * 0.22, y: cell * 0.3 }); // as on the other maps
          continue;
        }
        expect(x + half, at).toBeLessThan(extent(level, factory).left);
        expect(x - half, at).toBeGreaterThanOrEqual(-cell / 2);
        expect(y, at).toBe(inBattle ? facilityRow(cell, true).middle : cell * 0.3);
      }
    }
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

test("a small cell shows a mark for the factory, inside it and off the stock bar", () => {
  for (let cell = DOT_CELL; cell < FACTORY_CELL; cell += 0.1) {
    for (const stock of [true, false]) {
      const { dot, factory } = facilityLayout(cell, stock, 3);
      const at = `cell ${cell}, stock ${stock}`;
      expect(factory, at).toBeUndefined();
      expect(Math.abs(dot!.x) + dot!.r, at).toBeLessThan(cell / 2);
      const { middle, h } = facilityRow(cell, false);
      expect(middle + dot!.y + dot!.r, at).toBeLessThan(cell / 2);
      if (stock) expect(dot!.y + dot!.r, at).toBeLessThan(-h / 2 - 1.5);
      expect(facilityLayout(cell, stock, 0).dot, at).toBeUndefined();
    }
  }
  expect(facilityLayout(FACTORY_CELL, true, 3).dot).toBeUndefined();
  expect(facilityLayout(DOT_CELL - 1, false, 3).dot).toBeUndefined();
});
