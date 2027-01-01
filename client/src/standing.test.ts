import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Halt, Stance, StaticDataSchema } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, Lack, MissionKind, Wait } from "./gen/sandtable/v1/staff_pb";
import { doing, leftOut } from "./roster";
import { directlyLed, standApart, standing } from "./standing";
import { type Army, type Division, type Mission, Store, StaticInfo } from "./store";
import { S } from "./strings";

// Ours are 0 and 1, the enemy's is 2. Cautious corps set out at 90% organization, balanced ones at 65%.
const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }],
  provinces: [{ terrain: 0 }, { terrain: 0 }, { terrain: 0 }, { terrain: 0 }], // the last lies apart
  edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }],
  unitTypes: [{ key: "infantry", maxStrength: 100, maxOrg: 100 }],
  operations: { thresholds: [{ minOrg: 900n, minStrength: 750n }, { minOrg: 650n, minStrength: 450n }, { minOrg: 300n, minStrength: 150n }] },
  commanders: [{ stance: Stance.CAUTIOUS }, { stance: Stance.BALANCED }, { stance: Stance.AGGRESSIVE }],
}));
const mission = (kind: MissionKind): Mission => ({ kind, targets: [2], territory: [], borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false });
const army = (id: number, more: Partial<Army> = {}): Army => ({
  id, name: `${id}`, commander: 0, founded: 0, place: id, queue: [], orderIds: [], lastOrderId: 0n, running: false, wait: Wait.UNSPECIFIED,
  field: false, dissolved: false, parent: 0, waypoints: [], pins: [], sectors: [], due: [], sweepLost: false, gathered: false, resumes: false,
  endedOrder: 0n, ending: Ending.UNSPECIFIED, ...more,
});
const division = (id: number, more: Partial<Division> = {}): Division => ({
  id, faction: 1, type: 0, name: `${id}`, province: 1, strength: 100, org: 100, retreating: false, own: true,
  path: [], waypoints: [], progress: 0, lack: Lack.UNSPECIFIED, received: 0, raided: false, army: 1, post: 1, landing: false, uncalled: false, unguarded: false,
  halt: Halt.UNSPECIFIED, enteredFrom: -1, walk: { path: [], progress: 0, halt: Halt.UNSPECIFIED }, ...more,
});
function makeStore(divisions: Division[], armies: Army[]) {
  const store = new Store();
  store.static = st;
  store.factionId = 1;
  store.provinces = [1, 1, 2].map((controller) => ({ controller, visible: true, inBattle: false, factory: 0, hub: 0 }));
  store.armies = armies;
  store.divisions = divisions;
  return store;
}
const short = (a: Army, divisions: Division[] = [division(1)], others: Army[] = []) => {
  const plans = [a, ...others];
  return standing(makeStore(divisions, plans), a, plans).short;
};

describe("what a corps is at", () => {
  const destroy = { queue: [mission(MissionKind.MAINLAND)], orderIds: [1n] };

  it("tells apart every reason to wait", () => {
    const told = [Wait.START, Wait.PAUSED, Wait.FAILED, Wait.NO_PATH, Wait.NO_DIVISIONS, Wait.PARTIAL, Wait.RECOVERING].map((wait) => short(army(1, { ...destroy, wait })));
    expect(told).toEqual(["실행 전", "중지됨", "포위 풀림", "길 막힘", "나설 사단 없음", "일부 진행", "회복 중"]);
    expect(short(army(1, { queue: [mission(MissionKind.SWEEP)], wait: Wait.NO_TARGETS }))).toBe("칠 곳 없음");
    expect(short(army(1, { ...destroy, wait: Wait.NO_TARGETS }))).toBe("적 후퇴 중");
    expect(short(army(1, { ...destroy, running: true }))).toBe("본토 섬멸");
    expect(short(army(1))).toBe("정지");
    const field = army(9, { field: true, ...destroy });
    expect(short(army(1, { parent: 9 }), [], [field])).toBe("야전군 작전");
  });

  it("is said to wait at sea if all of it is there, and to be apart if some are", () => {
    const front = army(1, { queue: [mission(MissionKind.FRONT)], orderIds: [1n], running: true, wait: Wait.APART });
    const at = (corps: Army, more: Partial<Division>, ...provinces: number[]) => {
      const store = makeStore(provinces.map((province, i) => division(i + 1, { province, ...more })), [corps]);
      store.afloat = (d) => d.province === 3;
      return standing(store, corps, [corps]);
    };
    const waits = { short: "바다에서 기다림", text: S.standing.adrift(2), waits: true };
    expect(at(front, {}, 3, 3)).toEqual(waits);
    expect(at(front, {}, 3, 1).short).toBe("일부 떨어져 있음");
    // Driven back from the shore where they were to gather, too worn to land there.
    const landing = army(1, { destination: 2, wait: Wait.APART });
    const worn = { path: [2], halt: Halt.ORGANIZATION };
    expect(at(landing, worn, 3, 3)).toEqual(waits);
    expect(at(landing, worn, 3, 1).short).toBe("일부 떨어져 있음");
    // All where they were to gather, with their operations stopped: to run these is no help at sea, which the notice says too.
    const lies = { ...front, running: false, gathered: true, wait: Wait.PAUSED };
    for (const corps of [lies, { ...lies, gathered: false }]) expect(at(corps, {}, 3, 3)).toEqual({ short: "바다에서 기다림", text: S.standing.mooredText, waits: true });
    expect(at(lies, {}, 1, 1).short).toBe("모임");
  });

  it("is not said to stand still while divisions of it are on the water", () => {
    const at = (more: Partial<Division>) => {
      const store = makeStore([division(1, more)], [army(1)]);
      store.afloat = (d) => d.province === 3;
      store.attacks = (d) => d.province === 2;
      return standing(store, army(1), [army(1)]).short;
    };
    expect([at({ province: 3, path: [1] }), at({ province: 3 }), at({ path: [0] })]).toEqual(["건너는 중", "바다에서 기다림", "정지"]);
    expect(at({ province: 2 })).toBe("싸우는 중"); // at the shore, before it is theirs
    // Off a shore where it is too worn to land it needs the player, and between two legs of its way it does not.
    expect(at({ province: 3, path: [1], halt: Halt.ORGANIZATION })).toBe("내리지 못함");
    expect(at({ province: 3, waypoints: [1] })).toBe("건너는 중");
    // Those that wait at sea for the warships have their order.
    const store = makeStore([division(1, { province: 3 }), division(2)], [army(1)]);
    store.afloat = (d) => d.province === 3;
    store.escorts = [{ ships: [9], troops: [1], gather: 3, waters: 3, to: 1, sailing: false }];
    expect(standing(store, army(1), [army(1)])).toMatchObject({ short: "1개 모이는 중", waits: false });
    // One that was driven back from the shore has not, though the warships are still with it.
    store.escorts[0].sailing = true;
    expect(standing(store, army(1), [army(1)])).toMatchObject({ short: "바다에서 기다림", waits: true });
  });

  it("says what bars the way by land, and speaks of the sea only where it lies between", () => {
    const text = (kind: MissionKind, more: Partial<Army> = {}) => {
      const a = army(1, { queue: [mission(kind)], wait: Wait.NO_PATH, ...more });
      return standing(makeStore([division(1)], [a]), a, [a]).text;
    };
    expect(text(MissionKind.OCCUPY)).toContain("이어서 칠해야 함");
    expect(text(MissionKind.MAINLAND)).toContain("다른 나라의 땅에 막힘");
    expect(text(MissionKind.OCCUPY, { queue: [{ ...mission(MissionKind.OCCUPY), targets: [3] }] })).toContain("맡은 땅이 바다 건너에 있음");
    expect(text(MissionKind.OCCUPY, { destination: 2 })).toContain("바다 건너라면");
    expect(text(MissionKind.FRONT, { queue: [{ ...mission(MissionKind.FRONT), targets: [], coast: [2] }] })).toContain("다른 나라의 땅에 막힘");
    // One that was sent there on its own does not help the others over the sea.
    const a = army(1, { queue: [mission(MissionKind.OCCUPY)], wait: Wait.NO_PATH });
    const sent = [division(1, { province: 3 }), division(2, { post: -1, path: [0] })];
    expect(standing(makeStore(sent, [a]), a, [a]).text).toContain("맡은 땅이 바다 건너에 있음");
    expect(standing(makeStore(sent, [a]), a, [a]).short).toBe("맡은 땅은 바다 건너");
  });

  it("says of a corps that crosses the sea with warships that it gathers, and that it crosses", () => {
    const a = army(1, { ...destroy, wait: Wait.NO_DIVISIONS });
    const told = (sailing: boolean, ...troops: number[]) => {
      const store = makeStore([division(1), division(2), division(3, { army: 2 })], [a]);
      store.escorts = [{ ships: [9], troops, gather: 1, waters: 3, to: 2, sailing }];
      return standing(store, a, [a]);
    };
    expect(told(false, 1, 2, 3)).toMatchObject({ short: "모이는 중", waits: false });
    expect(told(false, 1, 2, 3).text).toContain("사단 2개와 모이는 중");
    expect(told(true, 1, 2).short).toBe("호위받아 건너는 중");
    expect(told(true, 1).short).toBe("1개 호위받아 건너는 중");
    expect(told(true, 3).short).toBe("나설 사단 없음");
    // Who was driven back from the shore does not cross any more, be it one of them or all.
    const back = (...afloat: number[]) => {
      const store = makeStore([1, 2].map((id) => division(id, afloat.includes(id) ? { province: 3 } : { path: [2] })), [army(1)]);
      store.afloat = (d) => d.province === 3;
      store.escorts = [{ ships: [9], troops: [1, 2], gather: 1, waters: 3, to: 2, sailing: true }];
      return standing(store, army(1), [army(1)]);
    };
    expect(back(1, 2)).toEqual({ short: "바다에서 기다림", text: S.standing.adrift(2), waits: true });
    expect(back(1).short).toBe("바다에서 기다림");
    expect(back().short).toBe("호위받아 건너는 중");
    // What the others wait for is not hidden by the few that cross.
    a.wait = Wait.NO_PATH;
    const stuck = told(true, 3);
    expect(told(true, 1)).toEqual({ ...stuck, text: `${stuck.text} · 1개 호위받아 건너는 중` });
    expect(told(true, 1, 2).short).toBe("호위받아 건너는 중");
  });

  it("counts the divisions that recover by the stance of the commander of their corps, not those that retreat or go by direct orders", () => {
    const tired = { org: 70 };
    const divisions = [
      division(1, tired), division(2, tired), division(3, { strength: 40 }), division(4), division(5, { ...tired, retreating: true }),
      division(6, { org: 10, post: -1, path: [0] }), division(7, { org: 10, army: 2 }),
    ];
    const a = (commander: number) => army(1, { ...destroy, running: true, wait: Wait.RECOVERING, commander });
    // Nobody in command is as good as a balanced one.
    expect([0, 1, 2].map((id) => short(a(id), divisions))).toEqual(["회복 중 1", "회복 중 3", "회복 중 1"]);
    expect(short(a(3), divisions)).toBe("회복 중"); // of nobody
    // Those that are cut off from supply do not recover: they are told apart.
    const cut = divisions.map((d, i) => (i < 2 ? { ...d, lack: Lack.CUT } : d));
    expect(short(a(1), cut)).toBe("회복 중 1");
    expect(short(a(1), cut.slice(0, 2))).toBe("보급 끊김");
    // Also those that are whole: a battle would wear them for good.
    expect(short(a(1), [division(1, tired), division(2, { lack: Lack.CUT })])).toBe("회복 중 1");
    // A field army asks each corps of it, but not one with orders of its own.
    const field = army(9, { field: true, ...destroy, running: true, wait: Wait.RECOVERING });
    const under = [army(1, { parent: 9, commander: 1 }), army(2, { parent: 9 }), army(3, { parent: 9, ...destroy })];
    expect(short(field, [...divisions, division(8, { org: 10, army: 3 })], under)).toBe("회복 중 4");
  });

  it("tells of those that are cut off from supply whatever it is at, once", () => {
    const divisions = [division(1), division(2, { lack: Lack.CUT }), division(3, { army: 2, lack: Lack.CUT })];
    const told = (a: Army, others: Army[] = []) => standing(makeStore(divisions, [a, ...others]), a, [a, ...others]);
    // The word on the card stays what it was: a card that grew would push the others from under the pointer.
    expect(told(army(1))).toMatchObject({ short: short(army(1)), cut: 1 });
    expect(told(army(1, { ...destroy, running: true })).cut).toBe(1);
    expect(told(army(1, { ...destroy, wait: Wait.START }))).toMatchObject({ short: "실행 전", cut: 1 });
    expect(standing(makeStore([division(1)], [army(1)]), army(1), [army(1)]).cut).toBeUndefined();
    for (const wait of [Wait.START, Wait.RECOVERING, Wait.PARTIAL]) {
      expect(told(army(1, { destination: 0, wait })).text.split("보급이 끊").length).toBe(2);
    }
    expect(told(army(9, { field: true }), [army(1, { parent: 9 }), army(2, { parent: 9 })]).cut).toBe(2);
    // With what there is to do, on the mark as well as in the text.
    expect(told(army(1)).cutText).toBe(S.standing.cutText(1, S.remedy.way));
    expect(told(army(1)).text).toContain(S.remedy.way);
    expect(told(army(1, { destination: 0, wait: Wait.RECOVERING })).text).toContain(S.remedy.way);
  });

  it("says that it gathers, and then that all are there and the player has to say", () => {
    const gathering = army(1, { ...destroy, destination: 0 });
    expect(short(gathering)).toBe("모으는 중");
    expect(short({ ...gathering, wait: Wait.NO_PATH })).toBe("길 막힘");
    const plans = [{ ...gathering, wait: Wait.PARTIAL }];
    const partial = standing(makeStore([division(1), division(2, { halt: Halt.ORGANIZATION, path: [2] })], plans), plans[0], plans);
    expect(partial).toEqual({ short: "모으는 중", text: "일부 이동 · 사단 1개 회복 중", waits: true });
    expect(short(army(1, { ...destroy, wait: Wait.PAUSED, gathered: true }))).toBe("모임");
    // Its front has vanished meanwhile: there is nothing to go back to.
    expect(short(army(1, { wait: Wait.PAUSED, gathered: true }))).toBe("중지됨");
    // But to its field army, if it has one.
    expect(short(army(1, { wait: Wait.PAUSED, gathered: true, parent: 9 }))).toBe("모임");
  });
});

it("finds the divisions that go by direct orders, in all corps of a field army", () => {
  const led = { post: -1, path: [0] };
  const armies = [army(1, { parent: 9 }), army(2, { parent: 9 }), army(3), army(9, { field: true })];
  const store = makeStore([division(1, led), division(2), division(3, { ...led, army: 2 }), division(4, { ...led, army: 3 }), division(5, { ...led, retreating: true })], armies);
  expect(armies.map((a) => directlyLed(store, a, armies))).toEqual([[1], [3], [4], [1, 3]]);
});

describe("who does not gather with the corps", () => {
  // Province 3 is the sea they gather at.
  const left = { post: -1, uncalled: true };
  const at = (to: number, more: Partial<Division> = left, a: Partial<Army> = {}) => {
    const armies = [army(1, { destination: to, ...a }), army(9, { field: true })];
    const store = makeStore([division(1, more), division(2, { post: to })], armies);
    store.static = Object.assign(Object.create(st), { isSea: (p: number) => p === 3 });
    return { store, armies, apart: standApart(store, armies[0], armies) };
  };

  it("is one that it does not call and that stands elsewhere", () => {
    expect(at(3).apart).toEqual([1]);
    expect(doing(at(3).store, at(3).store.divisions[0]).what).toBe("apart");
    // That it is cut off from supply is the worse news; that it stands apart is still told of its corps.
    const cut = at(3, { ...left, lack: Lack.CUT });
    expect([cut.apart, doing(cut.store, cut.store.divisions[0]).what]).toEqual([[1], "stranded"]);
    const fresh = at(3, { ...left, org: 0 });
    expect([fresh.apart, doing(fresh.store, fresh.store.divisions[0]).what]).toEqual([[1], "apart"]);
    // On its way by a direct order, routed, or there already.
    for (const more of [{ path: [0] }, { waypoints: [0] }, { retreating: true }, { province: 3 }]) expect(at(3, { ...left, ...more }).apart).toEqual([]);
    const { store } = at(3);
    store.escorts = [{ ships: [], troops: [1], gather: 1, waters: 3, to: 2, sailing: false }];
    expect(leftOut(store, store.divisions[0])).toBe(false);
  });

  it("is nobody whom it calls, whatever keeps them from getting there", () => {
    for (const wait of [Wait.UNSPECIFIED, Wait.PARTIAL, Wait.NO_PATH]) expect(at(3, { post: -1 }, { wait }).apart).toEqual([]);
    expect(at(3, left, { destination: undefined }).apart).toEqual([]);
  });

  it("is one that comes when the others are all there, too, for as long as they lie at sea", () => {
    expect(at(3, left, { destination: undefined, gathered: true, liesAt: 3 }).apart).toEqual([1]);
    // One of a corps that has gathered on land may lie at sea: the others are not left behind by that.
    const armies = [army(1, { gathered: true })];
    const store = makeStore([division(1, { post: -1 }), division(2, { province: 3, post: -1 })], armies);
    store.afloat = (d) => d.province === 3;
    expect(standApart(store, armies[0], armies)).toEqual([]);
  });

  it("is told of a field army that gathers too, but not of a corps with orders of its own", () => {
    const armies = [army(1, { parent: 9 }), army(2, { parent: 9, queue: [mission(MissionKind.FRONT)] }), army(9, { field: true, destination: 3 })];
    const store = makeStore([division(1, left), division(2, { post: -1, army: 2 })], armies);
    store.static = Object.assign(Object.create(st), { isSea: (p: number) => p === 3 });
    expect(armies.map((a) => standApart(store, a, armies))).toEqual([[1], [], [1]]);
  });
});
