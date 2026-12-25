// What the player is told of a front whose coast enemies come to, and of the land they leave behind.

import { create } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it } from "vitest";
import { alarms, alarmText, foothold } from "./alarm";
import { Halt, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, Lack, MissionKind, Stance, Wait } from "./gen/sandtable/v1/staff_pb";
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
  id: 1, name: "1", commander: 0, founded: 0, place: 1, stance: Stance.BALANCED, queue: [front()], orderIds: [1n], lastOrderId: 1n, running: true, wait: Wait.UNSPECIFIED,
  field: false, dissolved: false, parent: 0, waypoints: [], pins: [], sectors: [], due: [1, 3], sweepLost: false, gathered: false, resumes: false,
  endedOrder: 0n, ending: Ending.UNSPECIFIED, ...more,
});
const division = (id: number, province: number, more: Partial<Division> = {}): Division => ({
  id, faction: 1, type: 0, name: `${id}`, province, strength: 100, org: 100, retreating: false, own: true,
  path: [], waypoints: [], progress: 0, lack: Lack.UNSPECIFIED, received: 0, raided: false, army: 1, post: province, landing: false,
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
    expect(told()).toEqual([{ shore: 1, foes: 3, there: 1, coming: 2, busy: 0, landed: -1 }]);
    expect(alarmText(told()[0], name)).toBe("P1 앞바다에 적 3 · 1개가 지킴 · 2개가 가는 중 · 1개 모자람");
    expect(standing(store, store.armies[0], store.armies)).toEqual({
      short: "항구에 2개 가는 중", text: "항구 앞바다에 적 3 · 1개가 지킴 · 2개가 가는 중 · 1개 모자람", waits: false,
    });
    show([division(1, 1), division(2, 1), enemy(8, 4)]);
    expect(alarmText(told()[0], name)).toBe("P1 앞바다에 적 1 · 2개가 지킴");
    expect(standing(store, store.armies[0], store.armies).short).toBe(S.mission[MissionKind.FRONT]);
    show([division(4, 3), enemy(8, 4)]);
    expect(alarmText(told()[0], name)).toBe("P1 앞바다에 적 1 · 갈 수 있는 사단이 없음");
  });

  it("counts them on the shore that the divisions are sent to, and by shore", () => {
    show([division(1, 1, { post: 0 }), division(2, 1, { post: 0 }), division(4, 3), enemy(8, 4), enemy(9, 5), enemy(10, 5)]);
    expect(told()).toEqual([{ shore: 3, foes: 2, there: 1, coming: 0, busy: 0, landed: -1 }, { shore: 0, foes: 1, there: 0, coming: 2, busy: 0, landed: -1 }]);
  });

  it("says who stays around enemies that have landed while others come", () => {
    // They took 2, between the ports; 1 and 3 are next to it.
    const landed = [army({ queue: [front({ borders: [{ friendly: 1, hostile: 2 }, { friendly: 3, hostile: 2 }] })] })];
    show([division(1, 1), division(2, 1), division(4, 3), enemy(7, 2), enemy(8, 5), enemy(9, 5)], landed, [1, 1, 2, 1, 0, 0]);
    expect(told()).toEqual([{ shore: 3, foes: 2, there: 1, coming: 0, busy: 2, landed: 2 }]);
    expect(alarmText(told()[0], name)).toBe("P3 앞바다에 적 2 · 1개가 지킴 · 2개 모자람 · 2개는 P2에 내린 적을 막는 중");
    // Nobody is on the land any more: it holds nobody back.
    show([division(1, 1), division(2, 1), division(4, 3), enemy(8, 5), enemy(9, 5)], landed, [1, 1, 2, 1, 0, 0]);
    expect(told()[0].busy).toBe(0);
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
  const lost = [2, 1, 1, 1, 0, 0];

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
    const news = wait([division(1, 1)], 40);
    expect(news).toEqual([{ kind: "left", nation: "crimson", cells: 1, province: 0 }]);
    expect(seaNotices(news, name, String)).toEqual([{ text: S.seaNews.left("crimson", 1, "P0"), urgent: true, province: 0, divisions: [] }]);
  });
});
