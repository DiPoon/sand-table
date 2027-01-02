import { describe, expect, it } from "vitest";
import { MissionKind, ProductionKind as Line, Wait, Ending } from "./gen/sandtable/v1/staff_pb";
import { Guide, savesUpTo, type Scene, teaches } from "./guide";
import { type Army, LINES, type Mission, type StaticInfo } from "./store";
import { S } from "./strings";

const mission = (kind: MissionKind): Mission => ({ kind, targets: [1], territory: [], borders: [], nations: [2], everyone: false, ports: [], coast: [], shore: false });

/** A corps with these orders. */
function corps(id: number, orders: MissionKind[] = [], more: Partial<Army> = {}): Army {
  return {
    id, name: `${id}`, commander: 0, queue: orders.map(mission), orderIds: orders.map((_, i) => BigInt(i + 1)),
    lastOrderId: BigInt(orders.length), running: false, wait: Wait.UNSPECIFIED, field: false, dissolved: false, founded: 0, place: id, parent: 0,
    waypoints: [], pins: [], sectors: [], due: [], sweepLost: false, resumes: false, gathered: false, endedOrder: 0n, ending: Ending.UNSPECIFIED, ...more,
  };
}

function shelf(full = false) {
  const kept = new Map<string, string>();
  return {
    kept,
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => {
      if (full) throw new Error("full");
      kept.set(key, value);
    },
    removeItem: (key: string) => void kept.delete(key),
  };
}

const { MAINLAND, POCKET, SWEEP, OCCUPY, FRONT, BREACHED } = MissionKind;

/** Two corps of ten divisions, none of them selected, but for what is told. */
const scene = (armies: Army[], more: Partial<Scene> = {}): Scene => ({ armies, manned: new Set([1, 2]), army: 0, tool: null, ...more });
const step = (guide: Guide, s: Scene) => guide.next(s)?.step;
const sent = (guide: Guide, s: Scene) => {
  const { sent, all } = guide.next(s)!;
  return [sent, all];
};

describe("a first match", () => {
  it("goes on when the player has done what was asked, for one corps after the other", () => {
    const guide = new Guide(shelf());
    expect(step(guide, scene([corps(1), corps(2)]))).toEqual({ kind: "pick", corps: [1, 2] });
    expect(step(guide, scene([corps(1), corps(2)], { army: 1 }))).toEqual({ kind: "tool" });
    expect(step(guide, scene([corps(1), corps(2)], { army: 1, tool: "front" }))).toEqual({ kind: "tool" });
    expect(step(guide, scene([corps(1), corps(2)], { army: 1, tool: "destroy" }))).toEqual({ kind: "target" });
    const ordered = scene([corps(1, [MAINLAND]), corps(2)], { army: 1, tool: "destroy" });
    expect(step(guide, ordered)).toEqual({ kind: "run" });
    expect(sent(guide, ordered)).toEqual([0, 2]);
    const under = corps(1, [MAINLAND], { running: true });
    const first = scene([under, corps(2)], { army: 1, tool: "destroy" });
    expect(step(guide, first)).toEqual({ kind: "pick", corps: [2] });
    expect(sent(guide, first)).toEqual([1, 2]);
    expect(step(guide, scene([under, corps(2)], { army: 2 }))).toEqual({ kind: "tool" });
    expect(step(guide, scene([under, corps(2, [POCKET], { running: true })], { army: 2 }))).toEqual({ kind: "done" });
  });

  it("goes back with the player: another corps picked, the selection or the order let go", () => {
    const guide = new Guide(shelf());
    expect(step(guide, scene([corps(1, [MAINLAND]), corps(2)], { army: 1 }))).toEqual({ kind: "run" });
    expect(step(guide, scene([corps(1, [MAINLAND]), corps(2)]))).toEqual({ kind: "pick", corps: [1, 2] });
    expect(step(guide, scene([corps(1, [MAINLAND]), corps(2)], { army: 2 }))).toEqual({ kind: "tool" });
    expect(step(guide, scene([corps(1), corps(2)], { army: 1 }))).toEqual({ kind: "tool" });
  });

  it("has whatever comes before 섬멸 taken back: it may never end", () => {
    const guide = new Guide(shelf());
    // 섬멸 on the own land gives a sweep.
    for (const kind of [SWEEP, OCCUPY, BREACHED, FRONT]) {
      for (const running of [false, true]) {
        for (const queue of [[kind], [kind, MAINLAND]]) {
          const s = scene([corps(1, queue, { running }), corps(2)], { army: 1, tool: "destroy" });
          expect(guide.next(s)).toEqual({ step: { kind: "clear", mission: kind }, sent: 0, all: 2 });
        }
      }
    }
    // What comes after it does no harm.
    expect(sent(guide, scene([corps(1, [MAINLAND, FRONT], { running: true }), corps(2)]))).toEqual([1, 2]);
  });

  it("counts a corps only while it goes for the enemy", () => {
    const guide = new Guide(shelf());
    const step1 = (a: Army) => guide.next(scene([a, corps(2)], { army: 1 }));
    const goes = corps(1, [MAINLAND], { running: true });
    expect(step1(goes)).toMatchObject({ step: { kind: "pick", corps: [2] }, sent: 1 });
    // Stopped, taken back, or sent somewhere by hand since: it is asked again.
    expect(step1({ ...goes, running: false, wait: Wait.PAUSED })).toMatchObject({ step: { kind: "run" }, sent: 0 });
    expect(step1(corps(1))).toMatchObject({ step: { kind: "tool" }, sent: 0 });
    expect(step1(corps(1, [], { wait: Wait.PAUSED }))).toMatchObject({ step: { kind: "tool" }, sent: 0 });
    expect(step1({ ...goes, running: false, destination: 7 })).toMatchObject({ step: { kind: "run" }, sent: 0 });
    // Done with a pocket it stands idle, too.
    expect(step1(corps(1, [], { ending: Ending.DESTROY }))).toMatchObject({ step: { kind: "tool" }, sent: 0 });
  });

  it("does not end without a corps that is still to be founded", () => {
    const guide = new Guide(shelf());
    const goes = [corps(1, [MAINLAND], { running: true }), corps(2, [MAINLAND], { running: true })];
    // The others come first, and then the match has to run for a tick.
    expect(guide.next(scene([goes[0], corps(2)], { manned: new Set([1, 2, -3]) }))).toEqual({ step: { kind: "pick", corps: [2] }, sent: 1, all: 3 });
    expect(guide.next(scene(goes, { manned: new Set([1, 2, -3]) }))).toEqual({ step: { kind: "found" }, sent: 2, all: 3 });
    expect(step(guide, scene([corps(1)], { manned: new Set([-3]) }))).toEqual({ kind: "found" });
    expect(step(guide, scene([...goes, corps(3)], { manned: new Set([1, 2, 3]) }))).toEqual({ kind: "pick", corps: [3] });
  });

  it("counts the corps that have divisions, and those that go with their field army", () => {
    const guide = new Guide(shelf());
    expect(guide.next(scene([corps(1)], { manned: new Set([0]) }))).toBeNull();
    expect(step(guide, scene([corps(1), corps(2), corps(3)]))).toEqual({ kind: "pick", corps: [1, 2] });
    const field = (orders: MissionKind[], running: boolean) => corps(-1, orders, { field: true, running });
    const under = (f: Army) => [corps(1, [], { parent: -1 }), corps(2), f];
    expect(step(guide, scene(under(field([MAINLAND], false)), { army: -1 }))).toEqual({ kind: "run" });
    const running = scene(under(field([MAINLAND], true)), { army: -1 });
    expect(step(guide, running)).toEqual({ kind: "pick", corps: [2] });
    expect(sent(guide, running)).toEqual([1, 2]);
    // With a front of its own it is picked itself: the orders of the field army are fine.
    const apart = [corps(1, [FRONT], { parent: -1, running: true }), corps(2, [], { parent: -1 }), field([MAINLAND], true)];
    expect(step(guide, scene(apart, { army: -1 }))).toEqual({ kind: "pick", corps: [1] });
    expect(step(guide, scene(apart, { army: 1 }))).toEqual({ kind: "clear", mission: FRONT });
    // One with orders of its own does not take part in those of its field army.
    const own = new Guide(shelf());
    expect(step(own, scene([corps(1, [OCCUPY], { parent: -1 }), field([MAINLAND], true)], { manned: new Set([1]) }))).toEqual({ kind: "pick", corps: [1] });
  });
});

it("is about one enemy: with several there is no telling whom to go for", () => {
  const nations = (n: number) => ({ factions: Array.from({ length: n }) as StaticInfo["factions"] });
  expect([2, 3, 10].map((n) => teaches(nations(n)))).toEqual([true, false, false]);
});

it("names the buttons and keys as they are", () => {
  expect(S.guide.tool()).toContain("“섬멸”(R)");
  expect(S.guide.run()).toContain("“작전 실행”(V)");
  for (const kind of [SWEEP, OCCUPY, BREACHED]) expect(S.guide.clear(kind)).toContain("“명령 취소”(X)");
});

describe("being led", () => {
  const all = scene([corps(1, [MAINLAND], { running: true }), corps(2, [MAINLAND], { running: true })]);

  it("is for who has not been through it, and can be skipped at any time and asked for again", () => {
    const storage = shelf();
    const guide = new Guide(storage);
    expect(guide.on).toBe(true);
    guide.follow(false);
    expect(guide.next(scene([corps(1)]))).toBeNull();
    expect(new Guide(storage).on).toBe(false);
    guide.follow(true);
    expect([guide.on, new Guide(storage).on, storage.kept.size]).toEqual([true, true, 0]);
  });

  it("is put off by an opponent, who does not wait for one who reads", () => {
    const storage = shelf();
    const guide = new Guide(storage);
    guide.putOff();
    const next = new Guide(storage);
    expect([guide.on, guide.unread, next.on, next.unread]).toEqual([false, true, false, true]);
    next.putOff();
    next.follow(true);
    expect([next.on, new Guide(storage).on]).toEqual([true, true]);
    next.follow(false); // skipped
    next.putOff();
    expect([next.unread, new Guide(storage).unread]).toEqual([false, false]);
  });

  it("is not put off by one who is through it", () => {
    const storage = shelf();
    const guide = new Guide(storage);
    expect(step(guide, all)).toEqual({ kind: "done" });
    guide.putOff();
    expect([guide.on, guide.unread, new Guide(storage).unread]).toEqual([false, false, false]);
  });

  it("ends when every corps has set out, and says so until it is closed or the next match", () => {
    const storage = shelf();
    const guide = new Guide(storage);
    expect(step(guide, all)).toEqual({ kind: "done" });
    expect(new Guide(storage).on).toBe(false);
    // One that is stopped after that does not make it say two things.
    expect(sent(guide, scene([all.armies[0], corps(2, [MAINLAND])]))).toEqual([2, 2]);
    // A corps founded later does not bring it back.
    expect(step(guide, scene([...all.armies, corps(3)], { manned: new Set([1, 2, 3]) }))).toEqual({ kind: "done" });
    guide.startOver();
    expect([guide.on, guide.next(all)]).toEqual([false, null]);
    guide.follow(true);
    expect(step(guide, scene([corps(1), corps(2)]))).toEqual({ kind: "pick", corps: [1, 2] });
  });

  it("has the match wait against the computer, from the start until every corps is ready, or until it is skipped", () => {
    const begun = scene([corps(1), corps(2)]);
    const half = scene([corps(1, [MAINLAND], { running: true }), corps(2)]);
    const guide = new Guide(shelf());
    const hold = (s: Scene, paused: boolean) => guide.hold(guide.next(s), { computer: true, paused });
    expect(hold(begun, false)).toBe(true);
    expect([hold(begun, true), hold(half, true)]).toEqual([null, null]);
    expect([hold(all, true), hold(all, false), hold(all, true)], "once").toEqual([false, null, null]);

    // Skipped: it goes on at once.
    guide.startOver();
    guide.follow(true);
    expect(hold(begun, false)).toBe(true);
    guide.follow(false);
    expect(hold(begun, true)).toBe(false);

    // The player lets it go on earlier: it is not stopped again, and what the player pauses later stays so but for the end.
    guide.startOver();
    guide.follow(true);
    expect(hold(begun, false)).toBe(true);
    expect([hold(begun, true), hold(begun, false), hold(half, false), hold(all, false)]).toEqual([null, null, null, null]);
    expect(hold(all, true)).toBeNull();
  });

  it("lets it go on for a surrender, and leaves alone what the player paused", () => {
    const begun = scene([corps(1), corps(2)]);
    const guide = new Guide(shelf());
    const hold = (s: Scene, paused: boolean) => guide.hold(guide.next(s), { computer: true, paused });
    expect([hold(begun, false), hold(begun, true), guide.release(true), guide.release(true)]).toEqual([true, null, false, null]);
    expect(guide.on, "the next match is followed").toBe(true);
    guide.startOver();
    // Let go on by the player, and paused again: also for a surrender, or when it is skipped.
    expect([hold(begun, false), hold(begun, true), hold(begun, false), hold(begun, true)]).toEqual([true, null, null, null]);
    expect(guide.release(true)).toBeNull();
    guide.follow(false);
    expect(hold(begun, true)).toBeNull();
    // A page that comes to a match under way, which is paused later.
    const late = new Guide(shelf());
    const half = scene([corps(1, [MAINLAND], { running: true }), corps(2)]);
    expect([false, true].map((paused) => late.hold(late.next(half), { computer: true, paused }))).toEqual([null, null]);
    expect(late.hold(late.next(all), { computer: true, paused: true })).toBeNull();
  });

  it("asks again for what was lost with the connection", () => {
    const begun = scene([corps(1), corps(2)]);
    const guide = new Guide(shelf());
    const hold = (s: Scene, paused: boolean) => guide.hold(guide.next(s), { computer: true, paused });
    expect(hold(begun, false)).toBe(true);
    guide.rejoined();
    expect([hold(begun, false), hold(begun, true)]).toEqual([true, null]);
    guide.rejoined(); // nothing was on its way
    expect([hold(begun, true), hold(all, true)]).toEqual([null, false]);
    guide.rejoined();
    expect([guide.stands(true), hold(all, true), hold(all, false), guide.stands(true)]).toEqual([true, false, null, true]);
  });

  it("lets go before the server has answered, and knows meanwhile what is to come", () => {
    const begun = scene([corps(1), corps(2)]);
    const guide = new Guide(shelf());
    const hold = (s: Scene, paused: boolean) => guide.hold(guide.next(s), { computer: true, paused });
    expect([hold(begun, false), guide.stands(false)]).toEqual([true, true]);
    guide.follow(false); // skipped while the pause is on its way
    expect([hold(begun, false), guide.stands(true)]).toEqual([false, false]);
    guide.startOver();
    guide.follow(true);
    expect([hold(begun, false), hold(begun, true), hold(all, true), guide.stands(true)]).toEqual([true, null, false, false]);
    expect([hold(all, false), guide.stands(true)], "paused by the player since").toEqual([null, true]);
  });

  it("leaves a match with another person alone, and one that is under way", () => {
    const begun = scene([corps(1), corps(2)]);
    const friend = new Guide(shelf());
    for (const paused of [false, true, false]) expect(friend.hold(friend.next(begun), { computer: false, paused })).toBeNull();
    expect(friend.hold(friend.next(all), { computer: false, paused: true }), "a pause of the two").toBeNull();
    const guide = new Guide(shelf());
    const half = guide.next(scene([corps(1, [MAINLAND], { running: true }), corps(2)]));
    expect(guide.hold(half, { computer: true, paused: false })).toBeNull();
    // After a reload in the middle it stands still already, and goes on at the end.
    const again = new Guide(shelf());
    expect(again.hold(again.next(scene([corps(1, [MAINLAND], { running: true }), corps(2)])), { computer: true, paused: true })).toBeNull();
    expect(again.hold(again.next(all), { computer: true, paused: true })).toBe(false);
  });

  it("goes on in the next match if it was not done with, and without room to write", () => {
    const guide = new Guide(shelf(true));
    guide.next(scene([corps(1, [MAINLAND], { running: true }), corps(2)]));
    guide.startOver();
    expect(guide.on).toBe(true);
    expect(sent(guide, scene([corps(1), corps(2)]))).toEqual([0, 2]);
    guide.follow(false);
    expect(guide.on).toBe(false);
  });
});

describe("what the products go to", () => {
  const list = (lines: readonly Line[], off: Line[] = []) => ({ lines: lines.map((kind) => ({ kind, on: !off.includes(kind) })), stock: 500 });

  const both = { goal: 50, factories: true, divisions: true, piles: false };

  it("waits for the hubs as the list starts, and says how full", () => {
    expect(savesUpTo(list(LINES))).toEqual(both);
    expect(savesUpTo({ ...list(LINES), stock: 200 })).toEqual({ ...both, goal: 20 });
    expect(S.guide.spends(both)).toContain("재고가 50%까지 찬 뒤에야 생산 시설과 새 사단에 쓰입니다");
  });

  it("is said only of what is on and waits for that", () => {
    const first = (kind: Line) => [kind, ...LINES.filter((k) => k !== kind)];
    const [factories, divisions, none] = [{ ...both, divisions: false }, { ...both, factories: false }, { ...both, factories: false, divisions: false }];
    expect(savesUpTo(list(LINES, [Line.RAISE]))).toEqual(factories);
    expect(savesUpTo(list(LINES, [Line.FACTORIES]))).toEqual(divisions);
    expect(savesUpTo(list(first(Line.RAISE)))).toEqual(factories);
    expect(savesUpTo(list(first(Line.FACTORIES)))).toEqual(divisions);
    expect(savesUpTo(list(LINES, [Line.STOCK]))).toEqual(none);
    expect(S.guide.spends(factories)).toContain("뒤에야 생산 시설에 쓰입니다");
    expect(S.guide.spends(divisions)).toContain("뒤에야 새 사단에 쓰입니다");
    expect(S.guide.spends(none)).toContain("남는 것도 저절로 쓰입니다");
    expect(S.guide.spends(none)).not.toContain("재고");
  });

  it("only piles up while neither divisions nor factories are on", () => {
    const piles = savesUpTo(list(LINES, [Line.FACTORIES, Line.RAISE]));
    expect(piles).toEqual({ goal: 50, factories: false, divisions: false, piles: true });
    expect(S.guide.spends(piles)).toContain("남는 것은 쌓입니다");
    expect(savesUpTo(list(LINES, [Line.STOCK, Line.RAISE])).piles).toBe(false);
  });
});
