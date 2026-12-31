import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { StaffPlanSchema } from "./gen/sandtable/v1/staff_pb";
import { PlanReader } from "./plan-reader";

const written = (plan: MessageInitShape<typeof StaffPlanSchema>) => toBinary(StaffPlanSchema, create(StaffPlanSchema, plan));

/** The same numbers in every run. */
function dice(seed: number) {
  return (below: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return Math.floor((seed / 2147483648) * below);
  };
}

describe("PlanReader", () => {
  it("reads plans as the library does, whatever of them stays and changes", () => {
    const roll = dice(7);
    const reader = new PlanReader();
    const way = () => Array.from({ length: roll(60) }, () => (roll(3) ? roll(4555) : roll(100)));
    const all = Array.from({ length: 80 }, (_, i) => ({ id: i * 3 + 1, path: way(), post: roll(4555), resting: false }));
    for (let tick = 1; tick <= 200; tick++) {
      for (const d of all) {
        const what = roll(20);
        if (what === 0) d.path = way();
        else if (what === 1) d.path = d.path.slice(1);
        else if (what === 2) {
          const at = roll(d.path.length);
          d.path = d.path.map((p, i) => (i === at ? roll(4555) : p)); // often as many bytes
        } else if (what === 3) d.post = roll(4555);
        else if (what === 4) d.path = [];
        else if (what === 5) d.resting = !d.resting;
      }
      const some = all.filter(() => roll(8)); // the others are gone, for a tick at least
      const plan = written({ armies: [{ id: 1, field: true }], divisions: some, supply: { rally: [roll(100)] } });
      expect(reader.read(plan)).toEqual(fromBinary(StaffPlanSchema, plan));
    }
  });

  it("does not read again what has the same bytes, and tells one that is only the start of the other", () => {
    const reader = new PlanReader();
    const plan = (post: number, path: number[]) => written({ divisions: [{ id: 1, path: [5] }, { id: 2, post }, { id: 3, waypoints: path }] });
    const first = reader.read(plan(3, [1, 2]));
    const second = reader.read(plan(4, [1, 2]));
    expect(second.divisions.map((d, i) => d === first.divisions[i])).toEqual([true, false, true]);
    // Without its last field a division is as long as before it, and the bytes up to there are the same.
    const long = reader.read(written({ divisions: [{ id: 1, path: [5], resting: true }] }));
    const short = reader.read(written({ divisions: [{ id: 1, path: [5] }] }));
    expect([long, short].map((p) => p.divisions[0].resting)).toEqual([true, false]);
  });

  it("fails on a plan cut short, like the library, and reads the next", () => {
    const reader = new PlanReader();
    const plan = written({ divisions: [{ id: 1, path: [5, 600] }] });
    for (let n = 1; n < plan.length; n++) expect(() => reader.read(plan.subarray(0, n)), `${n} bytes`).toThrow();
    expect(reader.read(plan)).toEqual(fromBinary(StaffPlanSchema, plan));
  });
});
