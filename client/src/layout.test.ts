import { expect, test } from "vitest";
import { BAR_FRAME, FACTORY_CELL, facilityLayout, HALO, ICON_LINE, NUMBER_CELL, NUMBER_GAP, numberWidth } from "./layout";

const LEVELS = [1, 9, 10];
const cells = Array.from({ length: 1000 }, (_, i) => FACTORY_CELL + i * 0.25);

test("the stock and the factory stay in their province and apart at every zoom", () => {
  for (const cell of cells) {
    for (const stock of [true, false]) {
      for (const level of LEVELS) {
        const { bar, factory } = facilityLayout(cell, stock, level);
        const at = `cell ${cell}, stock ${stock}, level ${level}`;
        expect(!!bar, at).toBe(stock);
        const { x, r, font, numbered } = factory!;
        const right = x + r + (numbered ? NUMBER_GAP + numberWidth(level, font) + HALO : ICON_LINE);
        expect(right, at).toBeLessThanOrEqual(cell / 2 + 1e-9);
        const left = x - r - ICON_LINE;
        if (bar) {
          expect(bar.left - BAR_FRAME, at).toBeGreaterThanOrEqual(-cell / 2 - 1e-9);
          expect(left, at).toBeGreaterThanOrEqual(bar.right + BAR_FRAME - 1e-9);
        } else expect(left, at).toBeGreaterThanOrEqual(-cell / 2);
      }
    }
  }
});

test("levels show from the zoom at which stocks do", () => {
  for (const stock of [true, false]) {
    expect(facilityLayout(NUMBER_CELL - 1, stock, 9).factory?.numbered).toBe(false);
    expect(facilityLayout(NUMBER_CELL, stock, 9).factory?.numbered).toBe(true);
    // Two digits next to a stock need a little more room.
    expect(facilityLayout(60, stock, 10).factory?.numbered).toBe(true);
  }
  expect(facilityLayout(FACTORY_CELL - 1, true, 3).factory).toBeUndefined();
});
