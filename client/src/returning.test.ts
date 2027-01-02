import { describe, expect, it } from "vitest";
import { names, ownSeat, playedWith, sat, satWith, unnamed } from "./returning";

const shelf = () => {
  const kept = new Map<string, string>();
  return { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) };
};
const room = (more: object = {}, seat: object = {}) => ({
  match_key: "k1", phase: "RUNNING", factions: [{ key: "a", taken: true }, { key: "b", taken: false, ...seat }], ...more,
});

describe("one who comes back in another tab", () => {
  it("has one name for good when none was given, and it is not what they typed", () => {
    const storage = shelf();
    expect(names(storage, "")).toEqual([]);
    const name = unnamed(storage, (n) => `플레이어 ${n}`);
    expect(name).toMatch(/^플레이어 \d{4}$/);
    expect(unnamed(storage, () => "another")).toBe(name);
    expect(names(storage, "")).toEqual([name]);
    expect(names(storage, "민수")).toEqual(["민수", name]);
  });

  it("knows who led the nation with them, in that match alone", () => {
    const storage = shelf();
    expect(playedWith(storage, { match_key: "k1" })).toEqual([]);
    satWith(storage, "k1", ["영희"]);
    expect(playedWith(storage, { match_key: "k1" })).toEqual(["영희"]);
    expect(playedWith(storage, { match_key: "k2" })).toEqual([]);
  });

  it("finds the seat they left, and not that of somebody else", () => {
    const storage = shelf();
    sat(storage, "k1", "b");
    expect(ownSeat(storage, room({}, { away: "플레이어 1234" }), ["플레이어 1234"])).toBe("b");
    expect(ownSeat(storage, room({}, { away: "플레이어 5678" }), ["플레이어 1234"]), "another one without a name").toBe("");
    expect(ownSeat(storage, room({}, { away: "민수", missing: ["영희"] }), ["영희"]), "one of two who led it").toBe("b");
  });

  it("finds the last one when the server was started again and knows nobody", () => {
    const storage = shelf();
    expect(ownSeat(storage, room(), [])).toBe("");
    sat(storage, "k1", "b");
    expect(ownSeat(storage, room(), [])).toBe("b");
    expect(ownSeat(storage, room({ host: "영희" }), []), "it is the match of others").toBe("");
    expect(ownSeat(storage, room({ match_key: "k2" }), []), "a later match, where somebody else may have had it").toBe("");
    expect(ownSeat(storage, room({ phase: "LOBBY" }), [])).toBe("");
    expect(ownSeat(storage, room({}, { taken: true }), [])).toBe("");
  });
});
