import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { Camera } from "./geometry";
import { changed, GREAT, type HistoryFile, read, STATES, stretches } from "./history";
import { along, inside, placeName, placeNumber, Taken } from "./history-layout";
import { corpsLabel, corpsTitle, divisionLabel, divisionTitle, formationLabel } from "./history-names";
import { S } from "./strings";

const text = readFileSync(new URL("./history/1941-east.json", import.meta.url), "utf8");
const file = JSON.parse(text) as HistoryFile;
const record = read(file);

describe("the file of the record", () => {
  it("was made from the tables and the map as they are", () => {
    expect(Object.keys(file.stamps).length).toBeGreaterThan(5);
    for (const [path, stamp] of Object.entries(file.stamps)) {
      const source = readFileSync(new URL(`../../${path}`, import.meta.url), "utf8").replaceAll("\r\n", "\n");
      expect(createHash("sha256").update(source).digest("hex").slice(0, 16), `${path} changed: python3 data/history/history.py client`).toBe(stamp);
    }
  });

  it("is announced on the first screen with the days it has", () => {
    const [first, last] = [record.days[0], record.days.at(-1)!].map((d) => S.history.date(d.date));
    expect(S.history.openHint).toContain(`${first}부터 ${last.replace("1941년 ", "")}까지`);
  });

  it("has no land that goes over and back where the front only wavers", () => {
    const back = record.st.provinces.filter((_, i) => {
      const sides = record.days.map((d) => d.held[i]);
      return sides.filter((s, k) => k && s !== sides[k - 1]).length > 1;
    });
    // These two did, as the maps have it: west of Pärnu and southeast of Velikiye Luki.
    expect(back.map((p) => p.name)).toEqual(["벨리키예루키 남동", "합살루 남쪽"]);
  });

  it("has the coast behind the German line of 19 July on the German side", () => {
    // The line faces north from Lihula. A week later it has gone back to Pärnu.
    const coast = record.st.provinces.findIndex((p) => p.name === "합살루 남쪽");
    const sides = Object.fromEntries(record.days.map((d) => [d.date, d.held[coast]]));
    expect([sides["1941-07-10"], sides["1941-07-19"], sides["1941-07-27"]]).toEqual(["axis", "axis", "soviet"]);
  });

  it("has Hanko on every day", () => {
    for (const day of record.days) expect(day.rings.map((r) => r.name), day.date).toContain("한코");
  });

  it("knows the great cities", () => {
    expect(record.towns.filter((t) => t.great).map((t) => t.name).sort()).toEqual([...GREAT].sort());
  });

  it("says that it is made, and how", () => {
    expect(file.generated).toContain("history.py client");
    expect(text.indexOf('"generated"')).toBeLessThan(5);
  });

  it("has all days in order, each with who holds the land of the front", () => {
    expect(record.days.map((d) => d.date)).toEqual([
      "1941-06-21", "1941-06-22", "1941-06-28", "1941-07-03", "1941-07-10", "1941-07-19", "1941-07-27", "1941-07-30", "1941-08-08", "1941-09-16", "1941-10-06",
    ]);
    for (const day of record.days) {
      expect(day.held).toHaveLength(record.st.provinces.length);
      for (const side of ["axis", "soviet"] as const) expect(day.held.filter((s) => s === side).length).toBeGreaterThan(200);
      expect(day.held.some((s, i) => s && !record.st.passable(i)), "nobody holds the sea").toBe(false);
      expect(day.front.some((s) => s.read)).toBe(true);
    }
  });

  it("puts every division in a province of its own side", () => {
    for (const day of record.days) {
      for (const d of day.divisions) expect(day.held[d.cell], `${day.date} ${divisionTitle(d)}`).toBe(d.side);
    }
  });

  it("knows every word it is to show", () => {
    for (const day of record.days) {
      for (const d of day.divisions) {
        expect(S.history.nations[d.nation]).toBeTruthy();
        expect(S.history.kinds[d.kind]).toBeTruthy();
        for (const s of d.states) expect(STATES).toContain(s);
        expect(divisionLabel(d), JSON.stringify(d)).toMatch(/^(\d+|\??|[가-힣]+)$/);
        if (d.corps) expect(corpsTitle({ nation: d.nation, number: d.corps })).toMatch(/^[가-힣]+ (제[IVXL]+)?[가-힣 ]*군단\??$/);
      }
    }
  });

  it("leaves the number out where two readings differ, and only on the days of the small pictures", () => {
    for (const day of record.days) {
      const unread = day.divisions.filter((d) => d.states.includes("unread"));
      expect(unread.every((d) => d.number === "")).toBe(true);
      expect(unread.length > 0).toBe(!day.large);
    }
  });
});

describe("a day", () => {
  it("tells what went over since the day before", () => {
    const [first, second] = [record.days[5], record.days[6]];
    expect(changed(first, undefined)).toEqual({ axis: [], soviet: [] });
    const went = changed(second, first);
    expect(went.axis.length).toBeGreaterThan(0);
    for (const i of went.axis) expect([first.held[i], second.held[i]]).toEqual(["soviet", "axis"]);
  });

  it("cuts a front into what was read and what joins it", () => {
    const line = [0, 1, 2, 3, 4].map((x) => [x, 0] as [number, number]);
    const cut = stretches(line, [[1, 2], [3, 4]]).map((s) => [s.read, s.points[0].x, s.points.at(-1)!.x]);
    expect(cut).toEqual([[true, 0, 1], [false, 1, 2], [true, 2, 3], [false, 3, 4]]);
    expect(stretches(line, [])).toHaveLength(1);
  });

  it("begins with the long front of every day in view", () => {
    const cam = new Camera();
    cam.fit(record.field, 1000, 700, 40);
    for (const { front } of record.days) {
      for (const p of front.flatMap((s) => s.points)) {
        const s = cam.toScreen(p);
        expect(s.x > 0 && s.y > 0 && s.x < 1000 && s.y < 700).toBe(true);
      }
    }
  });
});

describe("names", () => {
  it("are short on the map and in full under the pointer", () => {
    expect(corpsLabel("XXIVP?")).toBe("XXIV?");
    expect(corpsTitle({ nation: "ger", number: "XXIVP" })).toBe("독일 제XXIV기갑군단");
    expect(corpsTitle({ nation: "sov", number: "K?" })).toBe("소련 기병군단?");
    const d = { nation: "sov", side: "soviet", number: "", kind: "armored", brigade: true, corps: "", army: "", states: [], at: { x: 0, y: 0 }, cell: 0 } as const;
    expect(divisionLabel({ ...d, states: ["unread"] })).toBe("?");
    expect(divisionLabel({ ...d, states: [] })).toBe("");
    expect(divisionTitle({ ...d, states: ["unread"] })).toBe("소련 기갑여단 (번호 읽지 못함)");
    expect(divisionTitle({ ...d, brigade: false, number: "7", states: [] })).toBe("소련 제7기갑사단");
    expect(formationLabel("소련 제16군")).toBe("제16군");
    expect(formationLabel("노르웨이군(독일)")).toBe("노르웨이군");
  });

  it("do not lie over each other", () => {
    const names = new Taken(), lines = new Taken();
    const boxes = Array.from({ length: 12 }, () => placeName({ x: 300, y: 300 }, 80, 16, -1, names, lines, 200)!);
    boxes.forEach((a, i) => boxes.slice(i + 1).forEach((b) => {
      expect(Math.abs(a.x - b.x) >= 80 || Math.abs(a.y - b.y) >= 16).toBe(true);
    }));
  });

  it("keep to their side of the front and off it where they can", () => {
    const lines = new Taken();
    for (const p of along([{ x: 300, y: 0 }, { x: 300, y: 600 }], 12)) lines.add({ ...p, w: 8, h: 8 });
    expect(placeName({ x: 290, y: 300 }, 80, 16, -1, new Taken(), lines, 100)!.x).toBeLessThan(256);
    expect(placeName({ x: 310, y: 300 }, 80, 16, 1, new Taken(), lines, 100)!.x).toBeGreaterThan(344);
  });

  it("leave a number out where there is no room for it", () => {
    const names = new Taken(), markers = new Taken();
    markers.add({ x: 0, y: 0, w: 9, h: 9 });
    const place = () => placeNumber({ x: 0, y: 0 }, 9, 20, 12, 1, names, markers);
    expect([place(), place(), place(), place()].every(Boolean)).toBe(true);
    expect(place()).toBeNull();
  });
});

it("a point is inside a ring or not", () => {
  const ring = [{ x: 0, y: 0 }, { x: 10, y: 0 }, { x: 10, y: 10 }, { x: 5, y: 2 }, { x: 0, y: 10 }];
  expect([inside({ x: 2, y: 3 }, ring), inside({ x: 5, y: 8 }, ring), inside({ x: 11, y: 5 }, ring)]).toEqual([true, false, false]);
});
