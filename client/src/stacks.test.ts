import { describe, expect, it } from "vitest";
import { overlap } from "./geometry";
import { type Box, freePlace, Places, separate, stacks, stackSize } from "./stacks";

/** A field of 30 × 30 provinces, 40 km apart. */
const sites = Array.from({ length: 900 }, (_, i) => ({ x: (i % 30) * 40, y: Math.floor(i / 30) * 40 }));
const divisions = Array.from({ length: 400 }, (_, id) => ({ id, faction: 1 + (id % 3), province: (id * 37) % 900 }));

describe("divisions from far", () => {
  it("puts every division in one marker, with its own faction", () => {
    const groups = stacks(divisions, new Places(sites).at(260), sites);
    expect(groups.flatMap((g) => g.members.map((d) => d.id)).sort((a, b) => a - b)).toEqual(divisions.map((d) => d.id));
    for (const g of groups) expect(g.members.every((d) => d.faction === g.faction)).toBe(true);
    expect(groups.length).toBeLessThan(divisions.length / 3);
  });

  it("gathers only what stands close together", () => {
    const apart = 260;
    for (const g of stacks(divisions, new Places(sites).at(apart), sites)) {
      for (const { province } of g.members) {
        expect(Math.hypot(sites[province].x - g.at.x, sites[province].y - g.at.y)).toBeLessThan(1.7 * apart);
      }
    }
  });

  it("does not regroup while the zoom stays within a step, nor with the order of the divisions", () => {
    const places = new Places(sites);
    const first = places.at(257);
    expect(places.at(360)).toBe(first); // up to 2^8.5 = 362
    expect(places.at(364)).not.toBe(first);
    const ids = (list: typeof divisions) => stacks(list, first, sites).map((g) => g.members.map((d) => d.id).sort((a, b) => a - b));
    expect(ids([...divisions].reverse())).toEqual(ids(divisions));
  });

  it("is larger for more divisions, up to a point", () => {
    const sizes = [1, 4, 20, 100, 400].map((n) => stackSize(n, 14, 12));
    for (let i = 1; i < sizes.length; i++) expect(sizes[i].h).toBeGreaterThanOrEqual(sizes[i - 1].h);
    expect(sizes[0].h).toBeLessThan(sizes[2].h);
    expect(sizes[4].h).toBeLessThanOrEqual(26);
  });
});

describe("room on the map", () => {
  const box = (x: number, y: number, w = 24, h = 18): Box => ({ x, y, w, h });

  it("moves markers off each other and off the names, not far", () => {
    const boxes = [box(0, 0), box(6, 2), box(40, 0), box(43, 5)];
    const home = boxes.map((b) => ({ ...b }));
    const names = [box(0, 14, 60, 16)];
    separate(boxes, names, 40);
    boxes.forEach((b, i) => {
      for (const n of names) expect(overlap(b, n)).toBe(false);
      for (const other of boxes.slice(i + 1)) expect(overlap(b, other)).toBe(false);
      expect(Math.hypot(b.x - home[i].x, b.y - home[i].y)).toBeLessThan(40 * Math.SQRT2);
    });
  });

  it("finds a way out from between two names", () => {
    const names = [box(0, -12, 60, 16), box(0, 12, 60, 16)]; // 8 pixels between them
    const boxes = [box(0, 0)];
    separate(boxes, names, 40);
    for (const n of names) expect(overlap(boxes[0], n)).toBe(false);
  });

  it("sees what stands at the far end of where it can go", () => {
    // Only straight up or straight down does it clear the name, and below stands something just within reach.
    const fixed = [box(0, 0, 90, 56), box(0, 55)];
    const boxes = [box(0, 0)];
    separate(boxes, fixed, 40);
    for (const f of fixed) expect(overlap(boxes[0], f)).toBe(false);
    expect(boxes[0].y).toBeLessThan(0);
  });

  it("keeps a marker where it was moved to, until there is room where it belongs", () => {
    const name = [box(0, 12, 60, 16)];
    const frame = (slid: { x: number; y: number }[], y = 0, names = name) => {
      const boxes = [box(0, y), box(10, y + 3)];
      separate(boxes, names, 40, slid);
      return { boxes, slid: boxes.map((b, i) => ({ x: b.x - [0, 10][i], y: b.y - y - [0, 3][i] })) };
    };
    const first = frame([]);
    let last = first;
    for (const y of [0.4, 0.8, 0.3, 1]) {
      const next = frame(last.slid, y);
      next.boxes.forEach((b, i) => expect(Math.hypot(b.x - last.boxes[i].x, b.y - last.boxes[i].y)).toBeLessThan(3));
      last = next;
    }
    const alone = [box(0, 0)];
    separate(alone, [], 40, [{ x: 12, y: -9 }]);
    expect(alone).toEqual([box(0, 0)]);
  });

  it("leaves alone what has room", () => {
    const boxes = [box(0, 0), box(60, 0)];
    separate(boxes, [box(0, 40, 60, 16)], 40);
    expect(boxes).toEqual([box(0, 0), box(60, 0)]);
  });

  describe("comparing only what stands close", () => {
    const same = (boxes: Box[], fixed: Box[], slid: { x: number; y: number }[] = []) => {
      const all = boxes.map((b) => ({ ...b }));
      separate(boxes, fixed, 40, slid);
      separate(all, fixed, 40, slid, 2, Infinity);
      expect(boxes).toEqual(all);
    };

    it("gives the same places as comparing all, frame after frame", () => {
      let seed = 1;
      const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
      for (const [count, width, height] of [[40, 300, 200], [120, 900, 500], [150, 300, 200]]) {
        const some = (n: number, w: number) => Array.from({ length: n }, () => box(random(width), random(height), 16 + random(w), 12 + random(12)));
        const home = some(count, 20);
        const fixed = some(count / 4, 80);
        let slid: { x: number; y: number }[] = [];
        for (let frame = 0; frame < 6; frame++) {
          const boxes = home.map((b) => ({ ...b }));
          same(boxes, fixed, slid);
          slid = boxes.map((b, i) => ({ x: b.x - home[i].x, y: b.y - home[i].y }));
          for (const b of home) b.x += random(3) - 1;
        }
      }
    });

    // Each of `steps` stands so that it pushes the one at 0 by `far`, from where those before have pushed it to.
    const row = (from: number, steps: number, far: number) =>
      Array.from({ length: steps }, (_, k) => box(from + far * k - Math.sign(far) * 5, 0, 24, 90));

    it("also where a row of others pushes one far out of its surroundings", () => {
      same([box(0, 0, 24, 90), ...row(0, 30, -10.5)], []);
    });

    it("and where the fixed ones push it back in", () => {
      same([box(0, 0, 24, 90)], [...row(0, 6, -21), ...row(-126, 8, 21)]);
      same([box(0, 0, 24, 90), ...row(0, 30, -10.5)], row(-315, 14, 21));
    });
  });

  it("takes the first free place, or the one that covers the least", () => {
    const places = [box(0, 0), box(0, 20), box(0, 40)];
    expect(freePlace(places, [])).toBe(places[0]);
    expect(freePlace(places, [box(0, 0)])).toBe(places[1]);
    expect(freePlace(places, [box(0, 0), box(0, 20), box(0, 55)])).toBe(places[2]);
  });
});

it("keeps those of another kind apart where they stand together", () => {
  const divisions = [1, 2, 3].map((id) => ({ id, faction: 1, province: 0 }));
  const groups = stacks(divisions, Int32Array.from([5]), [{ x: 0, y: 0 }], (d) => d.id === 2);
  expect(groups.map((s) => [s.apart, s.members.map((d) => d.id)])).toEqual([[false, [1, 3]], [true, [2]]]);
});
