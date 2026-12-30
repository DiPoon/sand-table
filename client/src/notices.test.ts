import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { DefeatCause, DeltaSchema, RejectReason, RemoveReason, StaticDataSchema, WorkKind } from "./gen/sandtable/v1/sandtable_pb";
import { Ending, MissionKind, ProductionKind, ProductionProgress, Wait } from "./gen/sandtable/v1/staff_pb";
import { type ArmyEvent, armyNotices, ArmyWatch, BrinkWatch, bundle, greatLosses, type Happening, type Kill, killsOf, KillStory, LOST_AGAIN, OVER_FOR, refusal, SAME_FIGHT, STOPPED_FOR, Watch } from "./notices";
import type { Advice } from "./lack";
import { type Army, type Division, type Mission, type OwnProvince, RAIL_DAY, Store, StaticInfo } from "./store";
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

/** A nation that started with 100 levels: so many in each of its provinces, with hubs of these levels. */
function makeNation(factories: number[], hubs: number[] = []) {
  const store = new Store();
  store.factionId = 1;
  store.static = new StaticInfo(create(StaticDataSchema, {
    terrains: [{ passable: true }], provinces: factories.map(() => ({})), economy: { hubStorage: [1n, 1n, 1n] },
    surrenderBelow: 200, factions: [{ startFactoryLevels: 100 }],
  }));
  store.provinces = factories.map((factory, i) => ({ controller: 1, visible: true, inBattle: false, factory, hub: hubs[i] ?? 0, own: own() }));
  const lose = (...ids: number[]) => {
    store.provinces = store.provinces.map((p, i) => (ids.includes(i) ? { ...p, controller: 2, own: undefined } : p));
  };
  const regain = (...ids: number[]) => {
    store.provinces = store.provinces.map((p, i) => (ids.includes(i) ? { ...p, controller: 1, own: own() } : p));
  };
  return { store, lose, regain };
}

describe("enemy divisions destroyed", () => {
  const name = (p: number) => `P${p}`;
  const map = new StaticInfo(create(StaticDataSchema, {
    terrains: [{ passable: true }, { passable: true, sea: true }], provinces: [{}, {}, { terrain: 1 }],
    unitTypes: [{}, { naval: true }],
  }));
  const unit = (id: number, faction: number, province: number, type = 0) => ({ id, own: faction === 1, faction, province, type, name: `${id}th` }) as Division;
  /** The player is nation 1. After these divisions are gone from the view, for that reason. */
  function after(divisions: Division[], gone: number[], reason = RemoveReason.DESTROYED, owners = [1, 2, 0]) {
    const store = new Store();
    store.factionId = 1;
    store.static = map;
    store.provinces = owners.map((controller) => ({ controller, visible: true, inBattle: false, factory: 0, hub: 0 }));
    store.divisions = divisions;
    store.tick = 4;
    expect(store.delta(create(DeltaSchema, { tick: 5n, removed: gone.map((id) => ({ id, reason })) }))).toBe(true);
    return store;
  }
  const kill = (province: number, faction = 2, landless = false): Kill => ({ faction, province, landless });

  it("are those that were seen to die, and not those that went out of sight", () => {
    const all = [unit(1, 1, 1), unit(2, 2, 1), unit(3, 2, 1)];
    expect(killsOf(after(all, [2, 3]))).toEqual([kill(1), kill(1)]);
    expect(killsOf(after(all, [2, 3], RemoveReason.OUT_OF_SIGHT))).toEqual([]);
  });

  it("are neither the player's own nor anyone's while the player only watches", () => {
    // Alone there: nothing else would leave it out.
    expect(killsOf(after([unit(1, 1, 1)], [1]))).toEqual([]);
    const store = after([unit(2, 2, 1)], [2]);
    expect(killsOf(store)).toHaveLength(1);
    store.whole = true;
    expect(killsOf(store)).toEqual([]);
  });

  it("are told once", () => {
    const store = after([unit(2, 2, 1)], [2]);
    expect(killsOf(store)).toHaveLength(1);
    store.delta(create(DeltaSchema, { tick: 6n }));
    expect(killsOf(store)).toEqual([]);
  });

  it("are not those at sea, nor those that others fought among themselves", () => {
    expect(killsOf(after([unit(2, 2, 2), unit(3, 2, 0, 1)], [2, 3]))).toEqual([]);
    expect(killsOf(after([unit(2, 2, 1), unit(4, 3, 1)], [2]))).toEqual([]);
    expect(killsOf(after([unit(1, 1, 1), unit(2, 2, 1), unit(4, 3, 1)], [2]))).toEqual([kill(1)]);
    expect(killsOf(after([unit(2, 2, 1), unit(5, 2, 1)], [2]))).toEqual([kill(1)]); // cut off, with nobody left to fight
  });

  it("are not those that go with a nation that surrenders", () => {
    const [gone] = killsOf(after([unit(2, 2, 1)], [2], RemoveReason.DESTROYED, [1, 1, 0]));
    expect(gone).toEqual(kill(1, 2, true));
    const fell = (cause: DefeatCause) => [{ factionId: 2, cause, heir: 1, left: 1 }];
    expect(new KillStory().tell([gone], fell(DefeatCause.OVERRUN), 5, false, name)).toBeNull();
    expect(new KillStory().tell([gone], fell(DefeatCause.SURRENDERED), 5, false, name)).toBeNull();
    // It fell since the last of them on land was destroyed; or it stands, without land; or this one died before.
    expect(new KillStory().tell([gone], fell(DefeatCause.DESTROYED), 5, false, name)).not.toBeNull();
    expect(new KillStory().tell([gone], [], 5, false, name)).not.toBeNull();
    expect(new KillStory().tell([kill(1)], fell(DefeatCause.OVERRUN), 5, false, name)).not.toBeNull();
  });

  it("are one notice for a day, that leads to where most of them were", () => {
    const story = new KillStory();
    expect(story.tell([], [], 9, false, name)).toBeNull();
    const first = story.tell([kill(0), kill(0)], [], 10, false, name)!;
    expect(first).toMatchObject({ short: "적 사단 2개 섬멸 · P0", text: "적 사단 2개 섬멸 · P0", province: 0 });
    const more = story.tell([kill(1), kill(1), kill(1)], [], 9 + SAME_FIGHT, false, name)!;
    expect(more).toMatchObject({ story: first.story, text: "적 사단 5개 섬멸 · P1 외 1곳", province: 1 });
    const next = story.tell([kill(0)], [], 10 + SAME_FIGHT, false, name)!;
    expect(next.story).not.toBe(first.story);
    expect(next).toMatchObject({ short: "적 사단 1개 섬멸 · P0", text: "적 사단 1개 섬멸 · P0 · 지금까지 본 섬멸 6개" });
  });

  it("go on in the notice that is still up, however fast the days go by", () => {
    const story = new KillStory();
    const first = story.tell([kill(0)], [], 10, false, name)!;
    expect(story.tell([kill(0)], [], 200, true, name)).toMatchObject({ story: first.story, text: "적 사단 2개 섬멸 · P0" });
    expect(story.tell([kill(0)], [], 400, false, name)!.story).not.toBe(first.story);
  });

  it("are counted only as long as the page saw all of the match", () => {
    const story = new KillStory();
    const next = (tick: number) => story.tell([kill(0)], [], tick, false, name)!.text;
    story.joined(0);
    next(10);
    expect(next(100)).toContain("지금까지 본 섬멸 2개");
    story.joined(120);
    expect(next(200)).toBe("적 사단 1개 섬멸 · P0");
    story.startOver();
    next(10);
    expect(next(100)).toContain("지금까지 본 섬멸 2개");
  });
});

describe("a great loss", () => {
  const name = (p: number) => `P${p}`;

  it("is the capital or a city with a tenth of the factories, and has a line of its own", () => {
    const { store, lose } = makeNation([10, 9, 0, 30], [2, 2, 3, 0]);
    const watch = new Watch();
    watch.observe(store);
    store.tick = 10;
    lose(0, 1, 2);
    const news = watch.observe(store);
    expect(news.map((n) => n.kind === "taken" && !!n.big)).toEqual([true, false, true]);
    const great = greatLosses(news, name)!;
    expect(great).toMatchObject({ text: "P2의 보급 허브 빼앗김 · 큰 도시 1곳 더", province: 2 });
    expect(bundle(great.rest, name).text).toBe("P1의 생산 시설·보급 허브 빼앗김");
    expect(greatLosses(great.rest, name)).toBeNull();
  });

  it("is one again in the next match, and not after joining the same one again", () => {
    const { store, lose, regain } = makeNation([30]);
    const watch = new Watch();
    const lost = (tick: number) => {
      regain(0);
      store.tick = tick - 1;
      watch.observe(store);
      lose(0);
      store.tick = tick;
      return watch.observe(store).some((n) => n.kind === "taken" && !!n.big);
    };
    expect(lost(147)).toBe(true);
    watch.reset();
    expect(lost(200)).toBe(false);
    watch.startOver();
    expect(lost(300)).toBe(true);
  });

  it("is one as any other when the same city is lost again soon", () => {
    const { store, lose, regain } = makeNation([30]);
    const watch = new Watch();
    const again = (tick: number) => {
      regain(0);
      watch.observe(store);
      store.tick = tick;
      lose(0);
      return watch.observe(store).some((n) => n.kind === "taken" && n.big);
    };
    expect([0, 50, LOST_AGAIN - 1, LOST_AGAIN].map(again)).toEqual([true, false, false, true]);
  });
});

describe("a nation close to surrender", () => {
  it("is told of twice, and not again while it goes up and down", () => {
    const { store, lose, regain } = makeNation([40, 1, 25, 5, 9, 20]);
    const watch = new BrinkWatch();
    const see = () => watch.observe(store);
    expect(see()).toBeNull();
    lose(0);
    expect(see()).toBeNull(); // 60% is not below the line
    lose(1);
    expect(see()).toEqual({ share: 590, left: 40, step: 1 });
    regain(1);
    expect(see()).toBeNull();
    lose(1);
    expect(see()).toBeNull();
    lose(2, 3);
    expect(see()).toEqual({ share: 290, left: 10, step: 2 });
    regain(3);
    expect(see()).toBeNull();
    lose(3);
    expect(see()).toBeNull();
    // Back above the line before, it is close again.
    regain(1, 2, 3);
    expect(see()).toBeNull();
    lose(1, 2, 3);
    expect(see()).toMatchObject({ step: 2 });
    regain(0, 1, 2, 3);
    expect(see()).toBeNull();
    lose(0, 1);
    expect(see()).toMatchObject({ step: 1 });
  });

  it("is told of once more when a single level is left, and again only once it was no longer close", () => {
    const { store, lose, regain } = makeNation([20, 5, 6, 69]);
    const watch = new BrinkWatch();
    const see = () => watch.observe(store);
    see();
    lose(3);
    expect(see()).toMatchObject({ share: 310, step: 1 });
    lose(1);
    expect(see()).toMatchObject({ left: 7, step: 2 });
    lose(2);
    expect(see()).toEqual({ share: 200, left: 1, step: 3 });
    for (let i = 0; i < 2; i++) {
      regain(1);
      expect(see()).toBeNull();
      lose(1);
      expect(see()).toBeNull();
    }
    regain(1, 2);
    expect(see()).toBeNull();
    lose(1, 2);
    expect(see()).toMatchObject({ step: 3 });
    lose(0);
    expect(see()).toBeNull(); // it surrendered
  });

  it("is told of once if all lines are passed at a time, and not for what the first view shows or without the rule", () => {
    const { store, lose, regain } = makeNation([80, 20]);
    const watch = new BrinkWatch();
    watch.observe(store);
    lose(0);
    expect(watch.observe(store)).toMatchObject({ share: 200, left: 1, step: 3 });
    expect(watch.observe(store)).toBeNull();
    expect(new BrinkWatch().observe(store)).toBeNull();
    regain(0);
    const none = new BrinkWatch();
    (store.static as { surrenderBelow: number }).surrenderBelow = 0;
    none.observe(store);
    lose(0);
    expect(none.observe(store)).toBeNull();
  });
});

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
      { kind: "lost", name: "1th", province: 1, ship: false },
      { kind: "taken", factory: true, hub: true, province: 0 },
    ]);
    expect(watch.observe(store)).toEqual([]);
  });

  it("is that no corps can get new divisions, a day after it began, once", () => {
    const store = makeStore(500);
    store.armies = [{ id: 1, name: "First" }, { id: 2, name: "Second" }] as Army[];
    store.divisions = [{ ...division(1), army: 1 }];
    const watch = new Watch();
    const { WORKING, NO_HUB, BARREN, GIVEN_UP } = ProductionProgress;
    const days = (ticks: number, ...progress: ProductionProgress[]) => {
      store.production = { ...store.production, receivers: progress.map((progress, i) => ({ army: i + 1, progress })) };
      return Array.from({ length: ticks }, () => (store.tick++, watch.observe(store))).flat();
    };
    expect(days(3, WORKING)).toEqual([]);
    expect(days(RAIL_DAY, NO_HUB)).toEqual([]); // as long as it crosses the sea
    expect(days(1, WORKING)).toEqual([]);
    expect(days(RAIL_DAY, NO_HUB)).toEqual([]);
    const news = days(1, NO_HUB);
    expect(news).toEqual([{ kind: "unmade", name: "First", count: 1, barren: false, province: 1 }]);
    expect(bundle(news, String)).toEqual({ text: S.notice.unmade("First", false), short: S.notice.unmadeShort("First", false), province: 1 });
    expect(days(5 * RAIL_DAY, NO_HUB)).toEqual([]);
    // Another match is told of it anew.
    watch.startOver();
    expect(days(RAIL_DAY + 2, NO_HUB)).toEqual(news); // the first view of a match is no news
    // Another corps gets them.
    expect(days(3 * RAIL_DAY, NO_HUB, WORKING)).toEqual([]);
    expect(days(RAIL_DAY + 1, BARREN, BARREN)).toMatchObject([{ count: 2, barren: true }]);
    expect(days(1, WORKING)).toEqual([]);
    // What the player called off is none.
    expect(days(3 * RAIL_DAY, GIVEN_UP)).toEqual([]);
    expect(days(RAIL_DAY + 1, GIVEN_UP, NO_HUB)).toMatchObject([{ name: "Second", count: 1 }]);
  });

  /** Eight factories at hubs in a row of which the last has no way to another; each makes one a tick. */
  function makeFactories() {
    const store = makeStore(500);
    const line = [0, 1, 2, 3, 4, 5].map((a) => ({ a, b: a + 1 }));
    store.static = new StaticInfo(create(StaticDataSchema, { terrains: [{ passable: true }], provinces: Array.from({ length: 8 }, () => ({})), edges: line, economy: { hubStorage: [1_000_000n] } }));
    store.factionId = 1;
    store.provinces = Array.from({ length: 8 }, () => ({ controller: 1, visible: true, inBattle: false, factory: 1, hub: 1, own: own() }));
    const watch = new Watch();
    /** So many ticks with these full, of a nation that makes `of`. */
    const ticks = (n: number, full: number[], of = 8) => {
      store.provinces.forEach((p, i) => (p.own!.stock = full.includes(i) ? store.storage(p) : 500));
      store.books = { ...store.books, potential: of, made: of - full.length, wasted: full.length };
      return Array.from({ length: n }, () => watch.observe(store)).flat().map((n) => n.kind === "stopped" && n.province);
    };
    return { store, watch, ticks };
  }

  it("is factories that stand still once much is lost, and again when twice as much is", () => {
    const { ticks } = makeFactories();
    expect(ticks(30, [])).toEqual([]);
    expect(ticks(STOPPED_FOR - 1, [0])).toEqual([]);
    expect(ticks(60, [0])).toEqual([0]);
    expect(ticks(200, [0, 1])).toEqual([1, 0]); // the latest first
    expect(ticks(300, [0, 1, 2])).toEqual([]);
    expect(ticks(300, [0, 1, 2, 3])).toEqual([3, 2, 1, 0]);
    // Fewer for a while, or none for a moment, is no new start.
    expect([...ticks(60, [0]), ...ticks(30, []), ...ticks(200, [0, 1, 2, 3])]).toEqual([]);
    expect(ticks(72 * 5 + OVER_FOR, [])).toEqual([]);
    expect(ticks(60, [0])).toEqual([0]);
  });

  it("is not that some fill up together and run again within a day", () => {
    const { ticks } = makeFactories();
    ticks(1, []);
    for (let k = 0; k < 8; k++) expect([...ticks(20, [0, 1, 2], 20), ...ticks(250, [], 20)]).toEqual([]);
  });

  it("is no factory that goes on and off while next to nothing is lost", () => {
    const { ticks } = makeFactories();
    ticks(1, []);
    // Two of a hundred, half of the time: 1%.
    for (let k = 0; k < 200; k++) expect([...ticks(7, [0, 1], 100), ...ticks(7, [], 100), ...ticks(3, [2], 100)]).toEqual([]);
  });

  it("is a factory without a way out, at any loss, once", () => {
    const { store, watch, ticks } = makeFactories();
    ticks(1, [], 1000);
    expect(ticks(STOPPED_FOR - 1, [7], 1000)).toEqual([]);
    store.production.list.lines.find((l) => l.kind === ProductionKind.RAISE)!.on = true; // so that its stock is of no use to it
    expect(watch.observe(store)).toEqual([{ kind: "stopped", province: 7, advice: "onlyHub" }]);
    expect([...ticks(100, [7], 1000), ...ticks(5, [], 1000), ...ticks(50, [7], 1000)]).toEqual([]);
    ticks(OVER_FOR, [], 1000);
    expect(ticks(50, [7], 1000)).toEqual([7]);
    // All that the nation makes: told once and not for the loss too.
    const small = makeFactories();
    small.store.production.list.lines.find((l) => l.kind === ProductionKind.RAISE)!.on = true;
    small.ticks(1, [], 1);
    expect(small.ticks(100, [7], 1)).toEqual([7]);
  });

  it("goes over the land once however many factories stop at once", () => {
    const steps = (count: number) => {
      const { store, watch } = makeFactories();
      const size = 60;
      const row = Array.from({ length: size - 1 }, (_, a) => ({ a, b: a + 1 }));
      const st = new StaticInfo(create(StaticDataSchema, { terrains: [{ passable: true }], provinces: Array.from({ length: size }, () => ({})), edges: row, economy: { hubStorage: [1_000_000n] } }));
      let read = 0;
      Object.defineProperty(st, "neighbours", { value: new Proxy(st.neighbours, { get: (all, key, self) => (read++, Reflect.get(all, key, self) as unknown) }) });
      store.static = st;
      store.provinces = Array.from({ length: size }, () => ({ controller: 1, visible: true, inBattle: false, factory: 1, hub: 1, own: own(500) }));
      store.books = { ...store.books, potential: size, made: size, wasted: 0 };
      watch.observe(store);
      store.provinces.forEach((p, i) => (p.own!.stock = i < count ? store.storage(p) : 500));
      store.books = { ...store.books, made: 0, wasted: size };
      let told = 0;
      let most = 0;
      for (let k = 0; k < 200 && !told; k++) {
        read = 0;
        told = watch.observe(store).filter((n) => n.kind === "stopped").length;
        most = Math.max(most, read);
      }
      expect(told).toBe(count);
      return most;
    };
    expect(steps(40)).toBeLessThan(2 * steps(1));
  });

  it("is no news that factories stood still when the player came in", () => {
    const { ticks } = makeFactories();
    expect(ticks(200, [0, 1, 7])).toEqual([]);
  });

  it("says why they stand still, in the words of most of them", () => {
    const stopped = (province: number, advice: Advice): Happening => ({ kind: "stopped", province, advice });
    expect(bundle([stopped(0, "use"), stopped(1, "queue"), stopped(0, "use"), stopped(2, "queue")], String).text)
      .toBe("칸이 가득 차 생산 시설 3곳이 멈췄습니다 · 나라가 한꺼번에 나를 수 있는 만큼을 다 나르고 있어 차례를 기다립니다. 그 칸의 허브를 늘리면 나르지 않고 쌓아 둡니다");
    expect(bundle([stopped(0, "full")], () => "가")!.text).toContain("닿는 허브에 자리가 거의 없습니다");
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
    expect(watch.observe(store)).toEqual([{ kind: "raised", name: "6th", province: 5, ship: false }]);
  });

  it("is a new division that waits while its corps gathers at sea, once for those of the list", () => {
    const store = makeStore(500);
    store.static = Object.assign(Object.create(st), { isSea: (p: number) => p === 2 });
    const raised = (id: number) => ({ ...division(id), province: 0, type: 0, army: 4, retreating: false, enteredFrom: -1, path: [], waypoints: [], post: -1, uncalled: true }) as unknown as Division;
    const work = (id: number) => ({ id, kind: WorkKind.RAISE, province: 0, other: 0, level: 0, unitType: 0, army: 4, progress: 0, paused: false, received: 0, lack: 0 });
    const corps = (destination?: number) => (store.armies = [{ id: 4, parent: 0, queue: [], destination, wait: Wait.UNSPECIFIED } as unknown as Army]);
    corps(2);
    store.works = [work(3), work(4), work(5), work(6)];
    store.production.works = new Map([3, 4, 5, 6].map((id) => [id, 8]));
    const watch = new Watch();
    watch.observe(store);
    const next = (id: number, ...divisions: number[]) => {
      store.works = store.works.filter((w) => w.id !== id);
      store.divisions = [division(1), ...divisions.map(raised)];
      return watch.observe(store);
    };
    const told = (id: number) => [{ kind: "raised", name: `${id}th`, province: 0, ship: false, waits: true }];
    expect(next(3, 5)).toEqual(told(5));
    expect(next(4, 5, 6)).toEqual([]);
    expect(next(0, 5, 6, 7)).toEqual(told(7)); // the player had it raised
    corps();
    expect(next(5, 5, 6, 7, 8)).toEqual([]);
    corps(2);
    expect(next(6, 5, 6, 7, 8, 10)).toEqual(told(10));
    // Of those that are there already when the player comes in it is told once as well.
    const back = new Watch();
    const already = [{ kind: "waiting", count: 5, province: 0 }];
    expect(back.observe(store)).toEqual(already);
    back.reset();
    expect(back.observe(store)).toEqual([]);
    // In the next match it is news again, though its corps has the number of one of this.
    back.startOver();
    expect(back.observe(store)).toEqual(already);
    // Over the map it is short: the list has what to do about it.
    expect(bundle(already as Happening[], String)).toEqual({ text: S.notice.waiting(5), short: S.notice.waitingShort(5), province: 0 });
    const both = bundle([{ kind: "built", facility: WorkKind.HUB, level: 2, province: 1 }, ...(told(5) as Happening[])], String);
    expect(both.short).toBe(`5th 창설 완료 · ${S.notice.raisedWaitShort(0)} · 1 보급 허브 레벨 2 완공`);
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
      { kind: "raised", name: "5th", province: 5, ship: false },
      { kind: "built", facility: WorkKind.FACTORY, level: 1, province: 1 },
      { kind: "built", facility: WorkKind.RAIL, level: 1, province: 0 },
    ]);
    expect(watch.observe(store)).toEqual([]);
  });

  it("is a railway whose level rose, whatever others come into sight, go out of it or are begun", () => {
    let state = 11;
    const any = (n: number) => Math.floor((state = (state * 48271) % 2147483647) / 1000) % n;
    const store = makeStore(500);
    const watch = new Watch();
    let before = new Map<string, number>();
    let told = 0;
    for (let view = 0; view < 200; view++) {
      // In the order of the store, by both ends. Some are another's: their work is not seen.
      store.rails = [0, 1, 2, 3].flatMap((a) => [4, 5, 6].flatMap((b) => (any(4) ? [{ a, b, level: any(3), flow: 0, ...(any(5) && { work: 0 }) }] : [])));
      const news = watch.observe(store);
      const seen = store.rails.filter((r) => r.work !== undefined);
      const risen = seen.filter((r) => r.level > (before.get(`${r.a}-${r.b}`) ?? 9));
      if (view) expect(news).toEqual(risen.map((r) => ({ kind: "built", facility: WorkKind.RAIL, level: r.level, province: r.a })));
      told += news.length;
      before = new Map(seen.map((r) => [`${r.a}-${r.b}`, r.level]));
    }
    expect(told).toBeGreaterThan(100);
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
  const raised = (id: number): Happening => ({ kind: "raised", name: `${id}th`, province: id, ship: false });
  const built = (facility: WorkKind.FACTORY | WorkKind.HUB | WorkKind.RAIL, province: number): Happening => ({ kind: "built", facility, level: 2, province });
  expect(bundle([raised(3)], name)).toEqual({ text: "3th 창설 완료", province: 3 });
  const waits = { ...raised(5), waits: true } as Happening;
  expect(bundle([waits], name).text).toBe(`5th 창설 완료 · ${S.notice.raisedWait(0)}`);
  expect(bundle([raised(3), waits], name).text).toBe(`사단 2개 창설 완료 · ${S.notice.raisedWait(1)}`);
  expect(bundle([built(WorkKind.HUB, 7)], name)).toEqual({ text: "P7 보급 허브 레벨 2 완공", province: 7 });
  expect(bundle([built(WorkKind.FACTORY, 4), raised(3), raised(5), built(WorkKind.HUB, 6), built(WorkKind.RAIL, 1), built(WorkKind.RAIL, 2), { kind: "empty" }], name))
    .toEqual({ text: "사단 2개 창설 완료 · 시설 2곳 완공 · 철도 2구간 완공 · 허브의 재고가 바닥났습니다", province: 3 });
  const lost = (id: number): Happening => ({ kind: "lost", name: `${id}th`, province: id, ship: false });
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
    expect(refusal(RejectReason.QUEUE_FULL, { ...plain, paused: true })).toBe(S.fullWhilePaused);
    expect(refusal(RejectReason.QUEUE_FULL, plain)).toBe(S.reject[RejectReason.QUEUE_FULL]);
    expect(refusal(RejectReason.CORPS_FULL, { ...plain, unsent: true })).toBe(S.reject[RejectReason.CORPS_FULL]);
  });
});

describe("what became of operations", () => {
  const mission = (kind: MissionKind, targets: number[] = []): Mission => ({ kind, targets, territory: [], borders: [], nations: [], everyone: false, ports: [], coast: [], shore: false });
  const army = (id: number, more: Partial<Army> = {}): Army => ({
    id, name: `제${id}군단`, commander: 0, founded: 0, place: id, queue: [], orderIds: [], lastOrderId: 0n, running: false, wait: Wait.UNSPECIFIED,
    field: false, dissolved: false, parent: 0, waypoints: [], pins: [], sectors: [], due: [], sweepLost: false, gathered: false, resumes: false,
    endedOrder: 0n, ending: Ending.UNSPECIFIED, ...more,
  });
  const look = (watch: ArmyWatch, controllers: number[], ...armies: Army[]) =>
    watch.observe({ armies, static: null, factionId: 1, provinces: controllers.map((controller) => ({ controller }) as Store["provinces"][number]) }).map((e) => `${e.army} ${e.kind}`);

  it("starts over for a corps that has the ID of one that was dissolved", () => {
    const broken = { wait: Wait.FAILED, ending: Ending.DESTROY, endedOrder: 1n };
    const watch = new ArmyWatch();
    expect(look(watch, [], army(1, broken))).toEqual(["1 breach", "1 destroy"]);
    expect(look(watch, [], army(1, broken))).toEqual([]);
    expect(look(watch, [], army(1, { ...broken, founded: 9 }))).toEqual(["1 breach", "1 destroy"]);
    expect(look(watch, [], army(2))).toEqual([]);
    expect(look(watch, [], army(1, { ...broken, founded: 9 }), army(2))).toEqual(["1 breach", "1 destroy"]);
  });

  it("is told once for each operation, rally, failure and lost sweep", () => {
    const watch = new ArmyWatch();
    expect(look(watch, [], army(1), army(2))).toEqual([]);
    const over = [army(1, { ending: Ending.DESTROY, endedOrder: 3n }), army(2, { wait: Wait.FAILED, sweepLost: true })];
    expect(look(watch, [], ...over)).toEqual(["1 destroy", "2 breach", "2 sweep"]);
    expect(look(watch, [], ...over)).toEqual([]);
    const gathered = army(1, { gathered: true });
    expect(look(watch, [], gathered)).toEqual(["1 gathered"]);
    expect(look(watch, [], gathered)).toEqual([]);
    expect(look(watch, [], army(1))).toEqual([]);
    expect(look(watch, [], gathered)).toEqual(["1 gathered"]);
    // Both at once: the last of the land was taken by gathering there.
    const both = army(1, { gathered: true, ending: Ending.DESTROY, endedOrder: 3n });
    const other = new ArmyWatch();
    look(other, [], army(1));
    expect(look(other, [], both)).toEqual(["1 destroy", "1 gathered"]);
  });

  it("says in one line that all are at sea, where they can go on with nothing", () => {
    const sea = { isSea: (p: number) => p === 3 } as unknown as StaticInfo;
    const front = { queue: [mission(MissionKind.FRONT)], orderIds: [1n] };
    const told = (goal: number, ...after: Army[]) => {
      const watch = new ArmyWatch();
      const see = (armies: Army[]) => watch.observe({ armies, static: sea, factionId: 1, provinces: [] }).map((e) => `${e.army} ${e.kind}`);
      see([army(1, { parent: 9, destination: goal }), ...after.slice(1)]);
      return [see(after), see(after)].flat();
    };
    const gone = { ...front, running: true, gathered: true, wait: Wait.APART };
    expect(told(3, army(1, gone))).toEqual(["1 moored"]);
    expect(told(2, army(1, gone))).toEqual(["1 resumed", "1 apart"]);
    // Nor does the button to run what is left help there.
    expect(told(3, army(1, { ...front, gathered: true, wait: Wait.PAUSED }))).toEqual(["1 moored"]);
    expect(told(3, army(1, { parent: 9, gathered: true }), army(9, { field: true, ...front, running: true }))).toEqual(["1 moored"]);
    // The same after a reload, when nobody saw where it was going.
    const back = (more: Partial<Army>, atSea = true) => new ArmyWatch().observe({ armies: [army(1, { ...front, gathered: true, ...more })], static: sea, factionId: 1, provinces: [] }, () => atSea).map((e) => e.kind);
    expect(back({ running: true, wait: Wait.APART })).toEqual(["moored"]);
    expect(back({ wait: Wait.PAUSED })).toEqual(["moored"]);
    // Driven back from where they were to gather: none of them is behind the others.
    expect(back({ gathered: false, destination: 2, wait: Wait.APART })).toEqual(["adrift"]);
    expect(back({ gathered: false, destination: 2, wait: Wait.APART }, false)).toEqual(["apart"]);
    expect(back({ wait: Wait.PAUSED }, false)).toEqual(["gathered"]);
    expect(back({ queue: [], orderIds: [] })).toEqual([]);
    // Without an operation there is nothing to go on with.
    expect(told(3, army(1, { gathered: true }))).toEqual(["1 gathered"]);
  });

  it("says where a corps goes that has gathered: back to its operations, to those of its field army, or nowhere", () => {
    const front = { queue: [mission(MissionKind.FRONT)], orderIds: [1n] };
    const field = army(9, { field: true });
    const told = (corps: Partial<Army>, over: Partial<Army> = {}, seen = true) => {
      const watch = new ArmyWatch();
      const armies = (gathered: boolean) => [army(1, { parent: 9, ...corps, gathered }), { ...field, ...over }];
      if (seen) look(watch, [], ...armies(false));
      return look(watch, [], ...armies(true));
    };
    expect(told({ ...front, running: true })).toEqual(["1 resumed"]);
    expect(told(front)).toEqual(["1 gathered"]);
    expect(told({}, { ...front, running: true })).toEqual(["1 rejoined"]);
    expect(told({}, front)).toEqual(["1 gathered"]);
    const stopped = { wait: Wait.PAUSED };
    expect([told(stopped, { ...front, running: true }), told(stopped, {}, false), told({ ...front, ...stopped })]).toEqual([["1 stayed"], ["1 stayed"], ["1 gathered"]]);
    expect(told({})).toEqual(["1 gathered"]);
    // After a reload it is old news, unless it waits for the player.
    expect([told({ ...front, running: true }, {}, false), told({}, {}, false), told(front, {}, false)]).toEqual([[], [], ["1 gathered"]]);
  });

  it("says once for each place why a corps does not get there", () => {
    const watch = new ArmyWatch();
    const on = (destination: number | undefined, wait: Wait) => look(watch, [], army(1, { destination, wait }));
    expect(on(5, Wait.UNSPECIFIED)).toEqual([]);
    expect(on(5, Wait.RECOVERING)).toEqual(["1 repelled"]);
    expect([on(5, Wait.PARTIAL), on(5, Wait.RECOVERING)]).toEqual([[], []]);
    expect(on(5, Wait.NO_DIVISIONS)).toEqual(["1 nobody"]);
    expect(on(6, Wait.NO_PATH)).toEqual(["1 cutOff"]);
    expect(on(undefined, Wait.RECOVERING)).toEqual([]); // an operation: the card says it
    expect(on(6, Wait.NO_PATH)).toEqual(["1 cutOff"]);
  });

  it("says once for each operation that some of a corps cannot follow", () => {
    const watch = new ArmyWatch();
    const at = (order: bigint, wait: Wait, running = true) => look(watch, [], army(1, { queue: [mission(MissionKind.FRONT)], orderIds: [order], running, wait }));
    expect(at(4n, Wait.UNSPECIFIED)).toEqual([]);
    expect(at(4n, Wait.APART)).toEqual(["1 apart"]);
    expect([at(4n, Wait.UNSPECIFIED), at(4n, Wait.APART)]).toEqual([[], []]);
    expect(at(5n, Wait.APART)).toEqual(["1 apart"]);
    expect(look(watch, [], army(1, { destination: 3, wait: Wait.APART }))).toEqual(["1 apart"]);
  });

  it("tells of an occupation that has all it was painted, once, and again when more was painted", () => {
    const watch = new ArmyWatch();
    const at = (targets: number[], running = true) => army(1, { queue: [mission(MissionKind.OCCUPY, targets)], orderIds: [4n], running });
    expect(look(watch, [1, 2, 2], at([0, 1]))).toEqual([]);
    expect(look(watch, [1, 1, 2], at([0, 1], false))).toEqual([]); // stopped: not its doing, or not yet
    expect(look(watch, [1, 1, 2], at([0, 1]))).toEqual(["1 secured"]);
    expect(look(watch, [1, 1, 2], at([0, 1]))).toEqual([]);
    for (const controllers of [[1, 2, 2], [1, 1, 2]]) expect(look(watch, controllers, at([0, 1]))).toEqual([]);
    expect(look(watch, [1, 1, 2], at([0, 1, 2]))).toEqual([]);
    expect(look(watch, [1, 1, 1], at([0, 1, 2]))).toEqual(["1 secured"]);
    // All of it was ours from the start, or before the page was loaded.
    expect(look(new ArmyWatch(), [1, 1, 1], at([0, 1]))).toEqual([]);
  });

  it("is one line for each kind of thing, however many it happened to", () => {
    const event = (kind: ArmyEvent["kind"], id: number, more: Partial<ArmyEvent> = {}): ArmyEvent => ({ kind, army: id, founded: 0, name: `제${id}군단`, field: false, more: false, ...more });
    const six = [1, 2, 3, 4, 5, 6].map((id) => event("destroy", id));
    const [one, ...rest] = armyNotices(six);
    expect(rest).toEqual([]);
    expect(one).toMatchObject({ urgent: false, armies: [1, 2, 3, 4, 5, 6].map((id) => ({ id, founded: 0 })) });
    expect(one.text).toContain("군단 6개의 섬멸이 끝났습니다");
    const mixed = armyNotices([event("front", 1), event("gathered", 2, { more: true }), event("front", 9, { field: true }), event("breach", 3), event("front", 1)]);
    expect(mixed.map((n) => [n.text.split(" · ")[0], n.urgent, n.armies.map((a) => a.id)])).toEqual([
      ["군단 1개와 야전군 1개의 전선이 끝났습니다", false, [1, 9]], ["제2군단", false, [2]], ["제3군단의 섬멸 실패", true, [3]],
    ]);
    expect(mixed[1].text).toContain("작전 실행(V)을 누르면 남은 작전으로");
  });

  it("is about the corps of that time, not about a later one that has its ID", () => {
    const watch = new ArmyWatch();
    const over = (founded: number) => watch.observe({ armies: [army(1, { founded, wait: Wait.FAILED })], static: null, factionId: 1, provinces: [] });
    const both = [...over(3), ...over(8)];
    expect(armyNotices(both).map((n) => n.armies)).toEqual([[{ id: 1, founded: 3 }, { id: 1, founded: 8 }]]);
  });
});
