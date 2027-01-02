import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Charge, fleetName } from "./charge";
import { Absence, ChargesSchema, MatchPhase, SnapshotSchema, StaticDataSchema, WelcomeSchema } from "./gen/sandtable/v1/sandtable_pb";
import { StaffPlanSchema, Wait } from "./gen/sandtable/v1/staff_pb";
import { doing } from "./roster";
import { standing } from "./standing";
import { type Status, Store } from "./store";
import { asksFor, type MatchInfo, noRoom } from "./ui/join";
import { rowsOf, splitNote } from "./ui/party";
import { S } from "./strings";

const NAMES = ["민수", "영희"];
/** Corps 1 is the first one's, 2 the second one's. So is division 9, in no corps. */
const table = (more: object = {}) => create(ChargesSchema, {
  tick: 4n, seats: NAMES.map((name, i) => ({ seat: i + 1, name, present: true })), commander: 1, actingCommander: 1, actingPersonnel: 1, works: 1,
  corps: [1, 2].map((seat) => ({ corps: { armyId: seat, founded: 0n }, seat })), divisions: [{ divisionId: 9, seat: 2 }], ...more,
});

/** As the player of this seat sees it: corps 1 and 2 with a division each, one more in no corps, and one that was just made. */
function makeStore(seat: number, charges: ReturnType<typeof table> | null = table()) {
  const store = new Store();
  store.welcome(create(WelcomeSchema, { factionId: 1, seat, static: create(StaticDataSchema, { terrains: [{ passable: true }], provinces: [{}, {}], factions: [{ key: "azure", name: "청국" }], unitTypes: [{}] }) }));
  if (charges) store.setCharges(charges);
  store.snapshot(create(SnapshotSchema, {
    tick: 4n, provinces: [{ id: 0, controller: 1, visible: true }, { id: 1, controller: 1, visible: true }],
    armies: [1, 2].map((id) => ({ id, founded: 0n })),
    divisions: [[11, 1], [12, 2], [9, 0], [10, 0]].map(([id, army]) => ({ id, own: true, faction: 1, army })),
  }), create(StaffPlanSchema, { armies: [{ id: seat }] }));
  store.status = { phase: MatchPhase.RUNNING, defeats: [], players: [] } as unknown as Status;
  return store;
}
const division = (store: Store, id: number) => store.divisions.find((d) => d.id === id)!;

describe("who leads what", () => {
  it("goes by the division itself, then by its corps, then by who builds", () => {
    const store = makeStore(1);
    const holders = [11, 12, 9, 10].map((id) => store.holderOf(division(store, id))?.name ?? null);
    expect(holders).toEqual([null, "영희", "영희", null]);
    expect(makeStore(2).holderOf(division(store, 10))?.name).toBe("민수");
  });

  it("is all the player's own where nobody else leads", () => {
    const store = makeStore(1, null);
    expect(store.charge).toBeNull();
    expect(store.divisions.every((d) => store.isMine(d))).toBe(true);
    expect(store.mine).toBe(store);
    expect(makeStore(1, table({ seats: [{ seat: 1, name: "민수", present: true }] })).charge).toBeNull();
  });

  it("does not take a later corps of that number for the earlier one", () => {
    const charge = new Charge(table(), 1);
    expect(charge.ofArmy({ id: 2, founded: 0, field: false })).toBe(2);
    expect(charge.ofArmy({ id: 2, founded: 7, field: false })).toBe(1);
  });

  it("tells fleets and field armies of others by their numbers", () => {
    const charge = new Charge(table(), 1);
    expect([3, 2 * 9 + 3].map((n) => charge.ofFleet(n))).toEqual([1, 2]);
    expect(fleetName(2 * 9 + 3)).toBe(3);
    expect(charge.ofArmy({ id: 2 ** 30 + 1, founded: 0, field: true })).toBe(1);
    expect(charge.ofArmy({ id: 2 ** 30 + 2 * 9 + 1, founded: 0, field: true })).toBe(2);
  });

  it("tells what giving a corps away would end, and who stands since", () => {
    const store = makeStore(1);
    const note = (corps: number) => splitNote(store, (d) => d.army === corps);
    const convoy = { ships: [10], troops: [11], gather: 0, waters: 1, to: 1, sailing: false };
    store.escorts = [convoy];
    expect(note(1)).toContain("1개");
    expect(note(2)).toBe("");
    expect(splitNote(store, (d) => [10, 11].includes(d.id))).toBe("");
    // With one warship of two the division goes on, on whichever side the other is.
    store.escorts = [{ ...convoy, ships: [10, 9] }];
    const giving = (...ids: number[]) => splitNote(store, (d) => ids.includes(d.id));
    expect([giving(10), giving(9), giving(10, 11)]).toEqual(["", "", ""]);
    expect([giving(10, 9), giving(11)].every((text) => text.includes("1개"))).toBe(true);
    store.escorts = [{ ...convoy, sailing: true }];
    expect(note(1)).toBe("");
    const left = { ...division(store, 11), unguarded: true };
    expect(doing(store, left)).toEqual({ what: "unguarded", direct: true });
    expect(doing(store, { ...left, retreating: true }).what).toBe("retreating");
  });

  it("waits for the view that a later table is about", () => {
    const store = makeStore(1);
    store.setCharges(table({ tick: 5n, works: 2 }));
    expect(store.worksHolder()).toBeNull();
    store.setCharges(table({ works: 2 }));
    expect(store.worksHolder()?.name).toBe("영희");
  });

  it("keeps what is told to the player's own", () => {
    const { mine } = makeStore(1);
    expect(mine.armies.map((a) => a.id)).toEqual([1]);
    expect(mine.divisions.map((d) => d.id)).toEqual([10, 11]);
    expect(mine.nation.divisions).toHaveLength(4);
  });
});

describe("the corps of a partner", () => {
  it("is not said to have no orders while its plan is unknown", () => {
    const store = makeStore(1);
    const theirs = store.armies.find((a) => a.id === 2)!;
    expect(theirs.unknown).toBe(true);
    expect(standing(store, theirs, store.armies)).toMatchObject({ short: "", waits: false });
    expect(store.armies.find((a) => a.id === 1)!.unknown).toBeFalsy();
  });

  it("stands for both once its warships were given away, though the server still has it walk", () => {
    for (const me of [1, 2]) {
      const store = makeStore(me);
      const corps = { ...store.armies.find((a) => a.id === 1)!, unknown: undefined };
      const told = (unguarded: boolean) => {
        store.divisions = store.divisions.map((d) => (d.army === 1 ? { ...d, path: [1], unguarded } : d));
        return standing(store, corps, store.armies).short;
      };
      expect([told(false), told(true)]).toEqual([S.roster.doing.moving, S.holding]);
    }
  });

  it("is told of without what to press", () => {
    const store = makeStore(1);
    const told = [1, 2].map((id) => standing(store, { ...store.armies.find((a) => a.id === id)!, unknown: undefined, wait: Wait.START }, store.armies));
    expect(told[0].text).toContain("V로");
    expect(told[1]).toMatchObject({ text: S.standing.short[Wait.START], waits: true });
  });
});

describe("corps of several picked together, and of one that walks", () => {
  it("are said to walk on both screens", () => {
    for (const seat of [1, 2]) {
      const store = makeStore(seat);
      const army = { ...store.armies.find((a) => a.id === 1)!, unknown: undefined };
      const short = () => standing(store, army, store.armies).short;
      expect(short()).toBe(S.holding);
      division(store, 11).path = [1];
      expect(short()).toBe(S.roster.doing.moving);
    }
  });

  it("say so only where the nation has more than one", () => {
    const store = makeStore(1, null);
    division(store, 11).path = [1];
    expect(standing(store, store.armies.find((a) => a.id === 1)!, store.armies).short).toBe(S.holding);
  });
});

describe("the rows above the map", () => {
  const texts = (store: Store) => rowsOf(store).map((r) => r.text);

  it("ask to let somebody in, in a nation led alone too", () => {
    const store = makeStore(1, null);
    store.requests = [{ request: 3, name: "철수", seatOf: 0 }];
    const [row] = rowsOf(store);
    expect(row.text).toBe(S.charge.asks("철수", "청국"));
    expect(row.buttons.map((b) => b.label)).toEqual([S.charge.accept, S.charge.refuse]);
  });

  it("say of one with the name of who is away what they get, and offer to take that over only once it is answered", () => {
    const seats = NAMES.map((name, i) => ({ seat: i + 1, name, present: i === 0 }));
    const store = makeStore(1, table({ seats }));
    store.requests = [{ request: 3, name: "영희", seatOf: 2 }];
    expect(texts(store)).toEqual([S.charge.returns("영희", true)]);
    expect(rowsOf(store)[0].buttons.map((b) => b.label)).toEqual([S.charge.giveBack, S.charge.refuse]);
    store.requests = [{ request: 4, name: "철수", seatOf: 0 }];
    expect(texts(store)).toEqual([S.charge.asks("철수", "청국"), S.charge.away("영희")]);
  });

  it("say whose seat somebody new gets, if it is that of one who is away", () => {
    const seats = NAMES.map((name, i) => ({ seat: i + 1, name, present: i === 0 }));
    const all = { corps: [1, 2].map((armyId) => ({ corps: { armyId, founded: 0n }, seat: 1 })), divisions: [] };
    const store = makeStore(1, table({ seats, ...all }));
    store.requests = [{ request: 4, name: "철수", seatOf: 2 }];
    expect(texts(store)).toEqual([S.charge.asksForSeat("철수", "청국", "영희")]);
    expect(rowsOf(store)[0].buttons.map((b) => b.label)).toEqual([S.charge.accept, S.charge.refuse]);
    // In the lobby it is given whatever they had.
    const lobby = makeStore(1, table({ seats }));
    lobby.status = { ...lobby.status!, phase: MatchPhase.LOBBY };
    lobby.requests = store.requests;
    expect(texts(lobby)).toEqual([S.charge.asksForSeat("철수", "청국", "영희")]);
  });

  it("offer what is left by one who is away only to who deals things out", () => {
    const seats = (away: number) => NAMES.map((name, i) => ({ seat: i + 1, name, present: i + 1 !== away }));
    expect(texts(makeStore(1, table({ seats: seats(2) })))).toEqual([S.charge.away("영희")]);
    expect(texts(makeStore(2, table({ seats: seats(1) })))).toEqual([]);
    expect(texts(makeStore(1))).toEqual([]);
  });

  it("tell one who has nothing whom to ask", () => {
    const all = { corps: [1, 2].map((armyId) => ({ corps: { armyId, founded: 0n }, seat: 1 })), divisions: [] };
    expect(texts(makeStore(2, table(all)))).toEqual([S.charge.nothing("민수")]);
    expect(texts(makeStore(1, table(all)))).toEqual([S.charge.idle(["영희"])]);
  });
});

describe("a nation that three lead", () => {
  const seats = (...away: number[]) => [...NAMES, "지수"].map((name, i) => ({ seat: i + 1, name, present: !away.includes(i + 1) }));
  const withPlayers = (store: Store, absence: Absence, who = 2, people = 3) => {
    store.status!.players = [1, 2, 3].slice(0, people).map((seat) => ({ factionId: 1, seat, name: "", absence: seat === who ? absence : Absence.UNSPECIFIED }) as never);
    return store;
  };

  it("has a row to take over at once what one who is lost or silent had, and says what it is", () => {
    for (const absence of [Absence.GONE, Absence.SILENT]) {
      const silent = absence === Absence.SILENT;
      const rows = (me: number, people = 3) => rowsOf(withPlayers(makeStore(me, table({ seats: seats(...(silent ? [] : [2])) })), absence, 2, people)).filter((r) => r.key === "away 2");
      const [row] = rows(1);
      expect(row).toMatchObject({ urgent: true, text: expect.stringMatching(silent ? /^영희의 응답이 없습니다/ : /^영희의 연결이 끊겼습니다/) });
      expect(row.text).toContain("무소속 부대 1개");
      expect(rows(3), "only who deals things out has it").toEqual([]);
      // Two wait for each other, as ever.
      expect(rows(1, 2).map((r) => [r.text, r.urgent])).toEqual(silent ? [] : [[S.charge.away("영희"), false]]);
    }
  });

  it("names all who have nothing in one row", () => {
    const store = withPlayers(makeStore(1, table({ seats: seats(), corps: [], divisions: [] })), Absence.UNSPECIFIED);
    expect(rowsOf(store).map((r) => r.text)).toEqual([S.charge.idle(["영희", "지수"])]);
  });

  it("has nobody named but the commander where that one was named too", () => {
    expect([0, 1, 2].map((personnel) => new Charge(table({ personnel }), 1).officer)).toEqual([0, 0, 2]);
  });
});

describe("a nation that somebody leads, before joining", () => {
  const nation = (more: object = {}) => ({ key: "azure", name: "청국", taken: true, player: "민수", ...more });
  const info = (...factions: MatchInfo["factions"]) => ({ phase: "LOBBY", host: "민수", factions }) as MatchInfo;

  it("can be asked for by somebody new, or by one whose seat is there", () => {
    expect(asksFor(nation({ shares: true }), [])).toBe(true);
    expect(asksFor(nation({ missing: ["영희"] }), ["영희"])).toBe(true);
    expect(asksFor(nation({ missing: ["영희"] }), ["철수"])).toBe(false);
    expect(asksFor(nation({ shares: true, opponent: true }), [])).toBe(false);
    expect(asksFor(nation({ taken: false, shares: true }), [])).toBe(false);
  });

  it("leaves room in a match with no free nation", () => {
    const none = { kind: "" as const, text: "" };
    expect(noRoom(info(nation()), none, []).kind).toBe("full");
    expect(noRoom(info(nation({ shares: true })), none, []).kind).toBe("");
  });

  it("is the first way into a match that runs, before a new one", () => {
    const none = { kind: "" as const, text: "" };
    const late = (...factions: MatchInfo["factions"]) => ({ ...info(...factions), phase: "RUNNING" });
    const led = { key: "red", name: "적국", taken: true, opponent: true };
    const text = (...factions: MatchInfo["factions"]) => noRoom(late(...factions), none, ["영희"]);
    expect(text(nation({ shares: true }), led)).toEqual({ kind: "full", text: S.noRoom.share("민수", "청국", true, "민수") });
    expect(text(nation({ shares: true }), led).text).toMatch(/함께 맡기를 청하면 지금.*새 판을 열어/);
    expect(text(nation({ shares: true }), nation({ key: "red" })).text, "a new match frees none").not.toContain("새 판");
    const two = [nation({ shares: true }), nation({ key: "red", name: "적국", player: "철수", shares: true })];
    expect(text(...two, led).text, "whom they came for is not known").toBe(S.noRoom.shareAny(true, "민수"));
    expect(text(...two).text).toBe(S.noRoom.shareAny(false, "민수"));
    expect(text(two[0], nation({ key: "red", missing: ["영희"] })), "one of them is theirs").toEqual(none);
    expect(text(nation(), led).text).toBe(S.noRoom.begun("민수"));
    expect(text(nation({ missing: ["영희"] }), led), "it is theirs").toEqual(none);
  });
});
