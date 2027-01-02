// What the player is told of a front whose coast enemies come to, and of the land they leave behind.

import { create } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it } from "vitest";
import { alarms, alarmText, foothold, heldLands } from "./alarm";
import { Halt, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, Lack, MissionKind, Wait } from "./gen/sandtable/v1/staff_pb";
import { seaNotices, SeaWatch } from "./sea-news";
import { standing } from "./standing";
import { type Army, type Division, type Mission, StaticInfo, Store } from "./store";
import { S } from "./strings";

// The island 0 - 1 - 2 - 3 with a port on 1 and on 3; the sea 4 off 0 and 1, the sea 5 off 3.
const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }, { sea: true }],
  provinces: ["북쪽", "항구", "가운데", "남항", "", ""].map((name, i) => ({ name, terrain: i < 4 ? 0 : 1 })),
  edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }, { a: 2, b: 3 }],
  lanes: [{ a: 0, b: 4 }, { a: 1, b: 4 }, { a: 3, b: 5 }],
  unitTypes: [{ key: "infantry", maxStrength: 100, maxOrg: 100 }, { key: "warship", maxStrength: 100, maxOrg: 100, naval: true }],
  factions: [{ key: "azure" }, { key: "crimson" }],
  operations: { thresholds: [{}, {}, {}] },
}));
const front = (more: Partial<Mission> = {}): Mission => ({
  kind: MissionKind.FRONT, targets: [], territory: [], borders: [], nations: [], everyone: true, ports: [1, 3], coast: [0], shore: false, ...more,
});
const army = (more: Partial<Army> = {}): Army => ({
  id: 1, name: "1", commander: 0, founded: 0, place: 1, queue: [front()], orderIds: [1n], lastOrderId: 1n, running: true, wait: Wait.UNSPECIFIED,
  field: false, dissolved: false, parent: 0, waypoints: [], pins: [], sectors: [], due: [1, 3], sweepLost: false, gathered: false, resumes: false,
  endedOrder: 0n, ending: Ending.UNSPECIFIED, ...more,
});
const division = (id: number, province: number, more: Partial<Division> = {}): Division => ({
  id, faction: 1, type: 0, name: `${id}`, province, strength: 100, org: 100, retreating: false, own: true,
  path: [], waypoints: [], progress: 0, lack: Lack.UNSPECIFIED, received: 0, raided: false, army: 1, post: province, landing: false, uncalled: false, unguarded: false,
  halt: Halt.UNSPECIFIED, enteredFrom: -1, walk: { path: [], progress: 0, halt: Halt.UNSPECIFIED }, ...more,
});
const enemy = (id: number, province: number, more: Partial<Division> = {}) => division(id, province, { faction: 2, own: false, army: 0, post: -1, ...more });

let store: Store;
function show(divisions: Division[], armies = [army()], owners = [1, 1, 1, 1, 0, 0]) {
  store.divisions = divisions;
  store.armies = armies;
  store.provinces = owners.map((controller, i) => ({ controller, visible: true, inBattle: false, factory: 0, hub: i === 1 || i === 3 ? 1 : 0, own: controller === 1 ? {} : undefined }) as never);
}
const name = (p: number) => `P${p}`;
const told = () => alarms(store, store.armies[0], store.divisions.filter((d) => d.own));

beforeEach(() => {
  store = new Store();
  store.static = st;
  store.factionId = 1;
});

describe("enemies off the coast that a front guards", () => {
  it("says how many come, how many stand there or go, and how many it takes yet", () => {
    show([division(1, 1), division(2, 3, { post: 1 }), division(3, 2, { post: 1 }), division(4, 3), enemy(8, 4), enemy(9, 4), enemy(10, 4)]);
    expect(told()).toEqual([{ at: 1, ashore: false, foes: 3, there: 1, coming: 2, lacks: 1, ports: 1 }]);
    expect(alarmText(told(), name)).toBe("P1 앞바다에 적 3 · 1개가 지킴 · 2개가 가는 중 · 1개 모자람 · 1개는 항구를 지키는 중");
    expect(standing(store, store.armies[0], store.armies)).toEqual({
      short: "항구에 2개 가는 중", text: "항구 앞바다에 적 3 · 1개가 지킴 · 2개가 가는 중 · 1개 모자람 · 1개는 항구를 지키는 중", waits: false,
    });
    // One of its divisions that crosses the sea with warships does not hide that.
    store.escorts = [{ ships: [], troops: [4], gather: 3, waters: 5, to: 0, sailing: true }];
    expect(standing(store, store.armies[0], store.armies)).toMatchObject({ short: "항구에 2개 가는 중", text: expect.stringMatching(/ · 1개 호위받아 건너는 중$/) });
    // Nor that nobody is left to send.
    show([division(1, 1), division(4, 3), enemy(8, 4), enemy(9, 4), enemy(10, 4)]);
    expect(standing(store, store.armies[0], store.armies).text).toMatch(/^항구 앞바다에 적 3 · .* · 1개 호위받아 건너는 중$/);
    store.escorts = [];
    show([division(1, 1), division(2, 1), enemy(8, 4)]);
    expect(alarmText(told(), name)).toBe("P1 앞바다에 적 1 · 2개가 지킴");
    expect(standing(store, store.armies[0], store.armies).short).toBe(S.mission[MissionKind.FRONT]);
    show([division(4, 3), enemy(8, 4)]);
    expect(alarmText(told(), name)).toBe("P1 앞바다에 적 1 · 갈 수 있는 사단이 없음 · 1개는 항구를 지키는 중");
  });

  it("counts them on the shore that the divisions are sent to, and by shore", () => {
    show([division(1, 1, { post: 0 }), division(2, 1, { post: 0 }), division(4, 3), enemy(8, 4), enemy(9, 5), enemy(10, 5)]);
    expect(told()).toEqual([
      { at: 3, ashore: false, foes: 2, there: 1, coming: 0, lacks: 2, ports: 0 },
      { at: 0, ashore: false, foes: 1, there: 0, coming: 2, lacks: 0, ports: 1 },
    ]);
  });

  it("tells of those who have landed first, and who goes around them", () => {
    // They took 2, between the ports; 1 and 3 are next to it. They have more land elsewhere.
    const landed = [army({ queue: [front({ borders: [{ friendly: 1, hostile: 2 }, { friendly: 3, hostile: 2 }] })] })];
    const ours = [division(1, 1), division(2, 0, { post: 1 }), division(4, 3)];
    show([...ours, enemy(6, 2), enemy(7, 2), enemy(8, 5), enemy(9, 5)], landed, [1, 1, 2, 1, 2, 2]);
    expect(told()).toEqual([
      { at: 2, ashore: true, foes: 2, there: 2, coming: 1, lacks: 0, ports: 0 },
      { at: 3, ashore: false, foes: 2, there: 1, coming: 0, lacks: 2, ports: 1 },
    ]);
    expect(alarmText(told(), name)).toBe("P2에 내린 적 2 · 2개가 막는 중 · 1개가 가는 중 / P3 앞바다에 적 2 · 1개가 지킴 · 2개 모자람 · 1개는 항구를 지키는 중");
    expect(standing(store, store.armies[0], store.armies).short).toBe("가운데에 1개 가는 중");
    // Nobody is on the land any more, or it is the home of a small nation.
    show([...ours, enemy(8, 5)], landed, [1, 1, 2, 1, 2, 2]);
    expect(told().map((a) => a.ashore)).toEqual([false]);
    show([...ours, enemy(6, 2)], landed, [1, 1, 2, 1, 0, 0]);
    expect(told()).toEqual([]);
    // Not a province taken yet: they fight for the shore.
    show([division(1, 0), division(2, 1, { post: 0 }), enemy(6, 0)]);
    expect(told()).toEqual([{ at: 0, ashore: true, foes: 1, there: 1, coming: 1, lacks: 0, ports: 0 }]);
    // They hold 0 and fight for the port on 3: two landings, each with its own.
    const north = [army({ queue: [front({ borders: [{ friendly: 1, hostile: 0 }], coast: [] })] })];
    show([division(1, 1), division(2, 3), enemy(6, 0), ...[7, 8, 9].map((id) => enemy(id, 3))], north, [2, 1, 1, 1, 2, 2]);
    expect(told()).toEqual([
      { at: 3, ashore: true, foes: 3, there: 1, coming: 0, lacks: 3, ports: 1 },
      { at: 0, ashore: true, foes: 1, there: 1, coming: 0, lacks: 1, ports: 1 },
    ]);
    expect(alarmText(told(), name)).toBe("P3에 내린 적 3 · 1개가 막는 중 · 3개 모자람 / P0에 내린 적 1 · 1개가 막는 중 · 1개 모자람 · 1개는 항구를 지키는 중");
  });

  it("counts those who fight on a shore for the next wave off it too", () => {
    show([division(1, 3), division(2, 3), division(3, 3), enemy(6, 3), enemy(7, 3), enemy(8, 5), enemy(9, 5)]);
    expect(alarmText(told(), name)).toBe("P3에 내린 적 2 · 3개가 막는 중 / P3 앞바다에 적 2 · 3개가 지킴 · 2개 모자람");
  });

  it("goes on when they walk inland", () => {
    // From 0, which they took, they fight for 1, and past it for 2, that is no shore.
    const north = [army({ queue: [front({ borders: [{ friendly: 1, hostile: 0 }], coast: [] })] })];
    show([division(1, 2), enemy(6, 2)], north, [2, 1, 1, 1, 2, 2]);
    expect(told()).toMatchObject([{ at: 2, ashore: true, foes: 1, there: 1 }]);
  });

  it("counts neither warships, nor those that retreat, nor any for a front that does not run or has no coast", () => {
    show([division(1, 1), enemy(8, 4, { type: 1 }), enemy(9, 4, { retreating: true })]);
    expect(told()).toEqual([]);
    for (const more of [{ running: false }, { queue: [front({ ports: [], coast: [] })] }, { destination: 2 }]) {
      show([division(1, 1), enemy(8, 4)], [army(more)]);
      expect(told()).toEqual([]);
    }
  });
});

describe("the land that a landing leaves", () => {
  const borders = [{ friendly: 1, hostile: 0 }];
  // The two seas stand in for the rest of their land.
  const lost = [2, 1, 1, 1, 2, 2];

  it("is news once nobody has been seen there for a while, and once only", () => {
    const watch = new SeaWatch();
    const holding = [army({ queue: [front({ borders, coast: [] })] })];
    const wait = (divisions: Division[], ticks: number) => {
      show(divisions, holding, lost);
      const out = [];
      for (let i = 0; i < ticks; i++) {
        store.tick++;
        out.push(...watch.observe(store));
      }
      return out.filter((e) => e.kind === "left");
    };
    expect(foothold(store, front({ borders: [] }))).toEqual([]);
    // Land that was the enemy's from the start is no news.
    expect(wait([division(1, 1)], 40)).toEqual([]);
    expect(wait([division(1, 1), enemy(8, 0)], 20)).toEqual([]);
    expect(wait([division(1, 1)], 11)).toEqual([]);
    const news = wait([division(1, 1)], 3);
    expect(news).toEqual([{ kind: "left", nation: "crimson", cells: 1, province: 0, foes: 0 }]);
    // It is not told again when one goes in and out of sight.
    expect([...wait([division(1, 1), enemy(8, 0)], 2), ...wait([division(1, 1)], 14)]).toEqual([]);
    expect(seaNotices(news, name, String)).toEqual([{ text: S.seaNews.left("crimson", 1, "P0", 0), urgent: true, province: 0, divisions: [] }]);
  });

  it("is news too once the front stands around those who hold it, and once for as long as they do", () => {
    const watch = new SeaWatch();
    const holding = [army({ queue: [front({ borders, coast: [] })] })];
    const wait = (divisions: Division[], ticks: number, owners = lost) => {
      show(divisions, holding, owners);
      const out = [];
      for (let i = 0; i < ticks; i++) {
        store.tick++;
        out.push(...watch.observe(store));
      }
      return out.filter((e) => e.kind === "left");
    };
    // Too few, or still on their way.
    expect(wait([division(1, 1), enemy(8, 0)], 40)).toEqual([]);
    expect(wait([division(1, 1), division(2, 2, { post: 1 }), enemy(8, 0)], 40)).toEqual([]);
    const around = [division(1, 1), division(2, 1), enemy(8, 0)];
    expect(wait(around, 12)).toEqual([]);
    const news = wait(around, 3);
    expect(news).toEqual([{ kind: "left", nation: "crimson", cells: 1, province: 0, foes: 1 }]);
    expect([...wait(around, 100), ...wait([division(1, 1), enemy(8, 0)], 5), ...wait(around, 40)]).toEqual([]);
    expect(seaNotices(news, name, String)[0].text).toBe("P0 · crimson 사단 1개가 쥐고 있고, 전선의 사단이 둘러서 있습니다 · 전선은 스스로 되찾지 않습니다 · 되찾아 지키려면 사단을 고르고 Ctrl+숫자로 다른 군단을 만들어, 지역 점령(G)으로 그 땅을 내 땅에서부터 이어서 칠하고 실행하세요");
    // Taken back, and lost again.
    expect(wait([division(1, 1)], 2, [1, 1, 1, 1, 2, 2])).toEqual([]);
    expect(wait(around, 20)).toHaveLength(1);
  });

  it("is told by the province in it that is worth the most", () => {
    show([division(1, 2)], [army({ queue: [front({ borders: [{ friendly: 2, hostile: 1 }] })] })], [2, 2, 1, 1, 2, 2, 2]);
    expect(heldLands(store, store.armies[0].queue[0])).toEqual([{ province: 1, cells: [0, 1], open: [0, 1] }]);
    // Another corps is at that one: the other one is what is left to take.
    const taking = army({ id: 2, queue: [{ ...front({ ports: [], coast: [] }), kind: MissionKind.OCCUPY, targets: [1] }] });
    store.armies.push(taking as Army);
    expect(heldLands(store, store.armies[0].queue[0])).toEqual([{ province: 0, cells: [0, 1], open: [0] }]);
    // One that finds no way there is not at it.
    for (const wait of [Wait.NO_PATH, Wait.NO_DIVISIONS]) {
      store.armies[1].wait = wait;
      expect(heldLands(store, store.armies[0].queue[0])[0].open).toEqual([0, 1]);
    }
    expect(S.alarm.held("P0", 1, 1)).toBe("적이 쥔 땅: P0 · 다른 1칸은 이미 다른 군단이 치는 중 · 되찾으려면 다른 군단에 지역 점령(G)으로 내 땅에서부터 이어서 맡기세요");
    expect(S.alarm.held("P0", 0, 2)).toBe("적이 쥔 땅: P0 외 1칸 · 다른 군단이 치는 중");
    store.armies.pop();
    // Three of four there, but more elsewhere: it is we who landed, if we have more elsewhere too.
    const landed = (more: number[]) => {
      show([division(1, 2)], store.armies as Army[], [2, 2, 1, 2, 2, 2, 2, 2, ...more]);
      return foothold(store, store.armies[0].queue[0]);
    };
    expect(landed([])).toEqual([0, 1]);
    expect(landed([1, 1])).toEqual([]);
    expect(heldLands(store, front())).toEqual([]);
  });

  it("is news for each piece of it, but not for what a corps is at already", () => {
    // They hold 0 and 3, and 1 and 2 between them are ours.
    const both = [{ friendly: 1, hostile: 0 }, { friendly: 2, hostile: 3 }];
    const holding = army({ queue: [front({ borders: both, ports: [1], coast: [] })], due: [1] });
    const run = (watch: SeaWatch, armies: Army[], ticks: number, divisions: Division[], owners = [2, 1, 1, 2, 2, 2, 2]) => { // one more elsewhere: this is not their home
      show(divisions, armies, owners);
      const out = [];
      for (let i = 0; i < ticks; i++) {
        store.tick++;
        out.push(...watch.observe(store));
      }
      return out.flatMap((e) => (e.kind === "left" ? [e.province] : []));
    };
    const north = [division(1, 1), division(2, 1), enemy(8, 0)];
    const all = [...north, division(3, 2), division(4, 2), enemy(9, 3)];
    const watch = new SeaWatch();
    const first = army({ queue: [front({ borders: [both[0]], coast: [] })] });
    expect(run(watch, [first], 30, north, [2, 1, 1, 1, 2, 2])).toEqual([0]);
    expect(run(watch, [holding], 30, all)).toEqual([3]);
    const taking = army({ id: 2, queue: [{ ...front({ ports: [], coast: [] }), kind: MissionKind.OCCUPY, targets: [3] }] });
    expect(run(new SeaWatch(), [holding, taking], 30, all)).toEqual([0]);
    // Nor what is left of it, unless that corps leaves off.
    const later = new SeaWatch();
    expect(run(later, [first, { ...taking, queue: [{ ...taking.queue[0], targets: [0] }] }], 30, north, [2, 1, 1, 1, 2, 2])).toEqual([]);
    expect(run(later, [first, { ...taking, queue: [{ ...taking.queue[0], targets: [0] }] }], 30, north.slice(0, 2), [2, 1, 1, 1, 2, 2])).toEqual([]);
    expect(run(later, [first], 2, north.slice(0, 2), [2, 1, 1, 1, 2, 2])).toEqual([0]);
    // At a part of it: those in the rest are counted.
    const wide = army({ queue: [front({ borders: [{ friendly: 2, hostile: 1 }], coast: [] })] });
    const part = { ...taking, queue: [{ ...taking.queue[0], targets: [0] }] };
    const told = new SeaWatch();
    show([division(1, 2), division(2, 2), division(3, 2), enemy(8, 0), enemy(9, 1)], [wide, part] as Army[], [2, 2, 1, 1, 2, 2, 2]);
    const heard = [];
    for (let i = 0; i < 30; i++) {
      store.tick++;
      heard.push(...told.observe(store).filter((e) => e.kind === "left"));
    }
    expect(heard).toMatchObject([{ province: 1, cells: 1, foes: 1 }]);
    // Gone over to where that corps is: nobody has left.
    show([division(1, 2), division(2, 2), division(3, 2), enemy(8, 0), enemy(9, 0)], [wide, part] as Army[], [2, 2, 1, 1, 2, 2, 2]);
    expect(told.observe(store).filter((e) => e.kind === "left")).toEqual([]);
    // Those who stand elsewhere are not around it.
    expect(run(new SeaWatch(), [holding], 30, [...north, division(3, 1), enemy(9, 3)])).toEqual([0]);
  });
});
