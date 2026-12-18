import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { RejectReason, StaticDataSchema, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { ProductionKind } from "./gen/sandtable/v1/staff_pb";
import { bundle, type Happening, refusal, STOPPED_FOR, Watch } from "./notices";
import { type Division, type OwnProvince, Store, StaticInfo } from "./store";
import { S, span } from "./strings";

const st = new StaticInfo(create(StaticDataSchema, {
  terrains: [{ passable: true }], provinces: [{}, {}, {}], edges: [{ a: 0, b: 1 }, { a: 1, b: 2 }],
  economy: { hubStorage: [1_000_000n, 2_000_000n] },
}));
const own = (stock = 0): OwnProvince =>
  ({ stock, factoryWork: 0, hubWork: 0 });
const division = (id: number, mine = true) => ({ id, own: mine, name: `${id}th`, province: id }) as Division;

/** Province 0 has our hub, 1 nothing yet, 2 is the enemy's. */
function makeStore(stock: number) {
  const store = new Store();
  store.static = st;
  const province = (hub: number, o?: OwnProvince) => ({ controller: o ? 1 : 2, visible: true, inBattle: false, factory: 0, hub, own: o });
  store.provinces = [province(1, own(stock)), province(0, own()), province(1)];
  store.divisions = [division(1), division(9, false)];
  store.rails = [{ a: 0, b: 1, level: 0, flow: 0, work: 5 }, { a: 1, b: 2, level: 1 }];
  return store;
}

describe("what is news", () => {
  it("is a division of ours that is gone, and a facility that was taken", () => {
    const store = makeStore(500);
    const watch = new Watch();
    store.provinces = store.provinces.map((p, i) => ({ ...p, factory: i === 0 ? 2 : 0 }));
    watch.observe(store);
    store.divisions = store.divisions.filter((d) => d.id !== 1 && d.id !== 9); // 9 is the enemy's
    // Province 0 has a factory and a hub, 1 has nothing to lose.
    store.provinces = store.provinces.map((p) => ({ ...p, controller: 2, own: undefined }));
    expect(watch.observe(store)).toEqual([
      { kind: "lost", name: "1th", province: 1 },
      { kind: "taken", factory: true, hub: true, province: 0 },
    ]);
    expect(watch.observe(store)).toEqual([]);
  });

  it("is a factory that stands still for want of room, once, and not one that does so now and then", () => {
    const store = makeStore(500);
    const watch = new Watch();
    const at = store.provinces[0];
    at.factory = 2;
    store.provinces[1].hub = 1; // there is a hub to send it to
    const views = (n: number, stock: number) => {
      at.own!.stock = stock;
      return Array.from({ length: n }, () => watch.observe(store)).flat();
    };
    const stopped = { kind: "stopped", province: 0, advice: "use" };
    expect(views(1, 500)).toEqual([]);
    // A little room in between starts the count over.
    for (let k = 0; k < STOPPED_FOR; k++) expect([...views(1, 1000), ...views(1, 990)]).toEqual([]);
    expect(views(STOPPED_FOR - 1, 1000)).toEqual([]);
    expect(views(1, 1000)).toEqual([stopped]);
    expect(views(50, 1000)).toEqual([]);
    // A little is taken and it fills up again: still the same.
    expect([...views(1, 900), ...views(20, 1000)]).toEqual([]);
    expect(views(1, 700)).toEqual([]);
    store.production.list.lines.find((l) => l.kind === ProductionKind.RAISE)!.on = true;
    expect(views(STOPPED_FOR, 1000)).toEqual([{ ...stopped, advice: "carry" }]);
    // What was so when the player came in is no news.
    const late = new Watch();
    expect(Array.from({ length: 20 }, () => late.observe(store)).flat()).toEqual([]);
  });

  it("is nothing of what the production list builds and raises", () => {
    const store = makeStore(500);
    const work = (id: number, more: object) => ({ id, kind: WorkKind.FACTORY, province: 1, other: 0, level: 1, unitType: 0, army: 0, progress: 0, paused: false, received: 0, lack: 0, ...more });
    store.works = [
      work(1, {}), work(2, { kind: WorkKind.RAIL, province: 0, other: 1 }),
      work(3, { kind: WorkKind.RAISE, province: 5, level: 0, army: 4 }), work(4, { kind: WorkKind.RAISE, province: 5, level: 0, army: 4 }),
    ];
    store.production.works = new Map([[1, 6], [2, 5], [3, 8], [4, 8]]);
    const watch = new Watch();
    watch.observe(store);
    store.works = store.works.filter((w) => w.id === 4);
    store.provinces = store.provinces.map((p, i) => ({ ...p, factory: i === 1 ? 1 : p.factory }));
    store.rails = [{ a: 0, b: 1, level: 1, flow: 0, work: 0 }, { a: 1, b: 2, level: 1 }];
    const raised = (id: number) => ({ ...division(id), province: 5, type: 0, army: 4 }) as Division;
    store.divisions = [division(1), raised(5), raised(6)]; // one of them is the list's, the other the player's
    expect(watch.observe(store)).toEqual([{ kind: "raised", name: "6th", province: 5 }]);
  });

  it("is a new division, a level more, and nothing of the first view", () => {
    const store = makeStore(500);
    const watch = new Watch();
    expect(watch.observe(store)).toEqual([]);
    expect(watch.observe(store)).toEqual([]);
    store.divisions = [division(1), division(5), division(9, false), division(11, false)];
    store.provinces = store.provinces.map((p, i) => ({ ...p, factory: i === 1 ? 1 : p.factory, hub: i === 2 ? 2 : p.hub }));
    store.rails = [{ a: 0, b: 1, level: 1, flow: 0, work: 0 }, { a: 1, b: 2, level: 2 }];
    expect(watch.observe(store)).toEqual([
      { kind: "raised", name: "5th", province: 5 },
      { kind: "built", facility: WorkKind.FACTORY, level: 1, province: 1 },
      { kind: "built", facility: WorkKind.RAIL, level: 1, province: 0 },
    ]);
    expect(watch.observe(store)).toEqual([]);
  });

  it("is not what was captured, nor what a new connection shows", () => {
    const store = makeStore(500);
    const watch = new Watch();
    watch.observe(store);
    store.provinces = store.provinces.map((p, i) => (i === 2 ? { ...p, controller: 1, hub: 2, own: own() } : p));
    expect(watch.observe(store)).toEqual([]);
    watch.reset();
    store.divisions = [division(1), division(5)];
    expect(watch.observe(store)).toEqual([]);
  });

  it("tells of dry stocks once until they have come back", () => {
    const store = makeStore(500);
    const watch = new Watch();
    const at = (stock: number) => {
      store.provinces[0] = { ...store.provinces[0], own: own(stock) };
      return watch.observe(store).map((n) => n.kind);
    };
    // Of 1,000: dry at 10, back at 100.
    expect([500, 11, 10, 0, 50, 5, 99, 8, 100, 9, 9].map(at)).toEqual(
      [[], [], ["empty"], [], [], [], [], [], [], ["empty"], []]);
    // A match that opens with empty hubs is no surprise.
    watch.reset();
    expect([0, 0].map(at)).toEqual([[], []]);
  });
});

it("one line tells everything at once and leads to the first place", () => {
  const name = (p: number) => `P${p}`;
  const raised = (id: number): Happening => ({ kind: "raised", name: `${id}th`, province: id });
  const built = (facility: WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL, province: number): Happening => ({ kind: "built", facility, level: 2, province });
  expect(bundle([raised(3)], name)).toEqual({ text: "3th 창설 완료", province: 3 });
  expect(bundle([built(WorkKind.HUB, 7)], name)).toEqual({ text: "P7 보급 허브 레벨 2 완공", province: 7 });
  expect(bundle([built(WorkKind.FACTORY, 4), raised(3), raised(5), built(WorkKind.HUB, 6), built(WorkKind.RAIL, 1), built(WorkKind.RAIL, 2), { kind: "empty" }], name))
    .toEqual({ text: "사단 2개 창설 완료 · 시설 2곳 완공 · 철도 2구간 완공 · 허브의 재고가 바닥났습니다", province: 3 });
  const lost = (id: number): Happening => ({ kind: "lost", name: `${id}th`, province: id });
  const taken = (province: number, factory: boolean, hub: boolean): Happening => ({ kind: "taken", factory, hub, province });
  expect(bundle([raised(3), taken(8, true, true), lost(2)], name))
    .toEqual({ text: "2th 소멸 · P8의 생산 시설·보급 허브 빼앗김 · 3th 창설 완료", province: 2 });
  expect(bundle([taken(8, false, true)], name)).toEqual({ text: "P8의 보급 허브 빼앗김", province: 8 });
  expect(bundle([lost(2), lost(4), taken(8, true, false), taken(9, true, false)], name))
    .toEqual({ text: "사단 2개 소멸 · 시설이 있는 2칸 빼앗김", province: 2 });
  expect(bundle([{ kind: "empty" }], name)).toEqual({ text: "허브의 재고가 바닥났습니다", province: undefined });
});

it("a length of time reads like the clock", () => {
  expect([0, 1, 23, 24, 126, 1200, 1200.2, -5].map(span)).toEqual(
    ["0시간", "1시간", "23시간", "1일", "5일 6시간", "50일", "50일 1시간", "0시간"]);
});

describe("why an order was refused", () => {
  const plain = { queued: false, unsent: false, staffDown: false };
  it("says the connection was lost for an order that could not go, before anything else", () => {
    expect(refusal(RejectReason.UNSPECIFIED, { ...plain, unsent: true, staffDown: true })).toBe(S.conn.closed);
    expect(refusal(RejectReason.UNSPECIFIED, { ...plain, staffDown: true })).toBe(S.staffDownOrder);
    expect(refusal(RejectReason.UNSPECIFIED, plain)).toBe(S.reject[0]);
    expect(refusal(RejectReason.PLAN_FULL, { ...plain, queued: true })).toBe(S.stopsFull(8));
    expect(refusal(RejectReason.CORPS_FULL, { ...plain, unsent: true })).toBe(S.reject[RejectReason.CORPS_FULL]);
  });
});
