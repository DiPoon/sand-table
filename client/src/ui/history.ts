// The screen of a real campaign (history.ts): the map of a day, a button for each day, and beside it what the
// colours mean, how far the day can be trusted and where it is from. It asks the server for one file and
// takes no part in a match.

import { Camera, type Point } from "../geometry";
import { changed, type Day, ELSEWHERE, type HistoryDivision, type HistoryFile, LAND, read, type Record1941, type Side } from "../history";
import { FRONT_BEFORE, HistoryMap, INK, type Mark, NATION, SIDE } from "../history-draw";
import { corpsTitle, divisionTitle } from "../history-names";
import url from "../history/1941-east.json?url";
import { attachInput } from "../input";
import { inside } from "../history-layout";
import { S } from "../strings";
import { el } from "./dom";

/** While the wheel turns, and this long after, the ground is stretched rather than painted anew (as in game.ts). */
const ZOOM_MS = 150;
/** A finger that goes up is off the map within this time of its tap. */
const TAP_MS = 100;
/** How many units the card under the pointer tells of. */
const TOLD = 6;
/** Where the window is narrower, the panel lies over the map and is opened with a button. */
const NARROW = 900;

const T = S.history;

export class HistoryScreen {
  readonly root: HTMLElement;
  readonly cam = new Camera();
  record: Record1941 | null = null;
  map: HistoryMap | null = null;
  /** The day that is shown. */
  at = 0;
  private readonly wrap: HTMLElement;
  private readonly canvas: HTMLCanvasElement;
  private readonly date: HTMLElement;
  private readonly news: HTMLElement;
  private readonly panel: HTMLElement;
  private readonly toggle: HTMLButtonElement;
  private readonly trust: HTMLElement;
  private readonly tip: HTMLElement;
  private readonly message: HTMLElement;
  private readonly bar: HTMLElement;
  private readonly days: HTMLButtonElement[] = [];
  private readonly earlier: HTMLButtonElement;
  private readonly later: HTMLButtonElement;
  private pointer: Point | null = null;
  private picked: Mark[] = [];
  private frame = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private zooming = 0;
  /** When the map was last clicked or tapped. */
  private tapped = -Infinity;
  private scale = 0;
  private fitted: { x: number; y: number; scale: number } | null = null;

  constructor(container: HTMLElement) {
    document.title = T.title;
    this.root = el("section", "history", container);
    this.root.setAttribute("aria-label", T.title);
    this.wrap = el("div", "mapwrap", this.root);
    this.canvas = el("canvas", "map", this.wrap);

    const head = el("header", "history-head", this.wrap);
    el("p", "history-title", head, T.title);
    this.date = el("h1", "", head);
    this.date.setAttribute("aria-live", "polite");
    this.news = el("p", "history-news", head);
    el("p", "history-not", head, T.notGame);

    this.panel = el("aside", "history-panel", this.wrap);
    this.panel.setAttribute("aria-label", T.panel);
    el("p", "", this.panel, T.zoomHint);
    this.trust = el("div", "", this.panel);
    this.legend();
    this.sources();
    this.toggle = this.button("history-toggle", this.wrap, T.panel, "", () => this.fold(!this.panel.hidden));
    this.fold(window.innerWidth < NARROW);

    this.tip = el("div", "history-tip", this.wrap);
    this.tip.hidden = true;
    this.message = el("p", "history-message", this.wrap, T.loading);
    this.message.setAttribute("role", "status");

    this.bar = el("nav", "history-bar", this.root);
    this.bar.setAttribute("aria-label", T.days);
    this.earlier = this.button("", this.bar, T.earlier, T.earlierHint, () => this.show(this.at - 1));
    this.earlier.disabled = true;
    const list = el("div", "history-days", this.bar);
    this.later = this.button("", this.bar, T.later, T.laterHint, () => this.show(this.at + 1));
    this.later.disabled = true;
    const leave = el("a", "history-leave", this.bar, T.leave);
    const query = new URLSearchParams(location.search);
    query.delete("history");
    leave.href = query.size ? `?${query}` : location.pathname;

    Object.assign(window, { sandtableHistory: this });
    void this.load(list);
  }

  private button(cls: string, parent: HTMLElement, text: string, title: string, click: () => void): HTMLButtonElement {
    const b = el("button", cls, parent, text);
    b.type = "button";
    if (title) b.title = title;
    b.addEventListener("click", click);
    return b;
  }

  private async load(list: HTMLElement) {
    try {
      const r = await fetch(url);
      if (!r.ok) throw new Error(`GET ${url}: ${r.status}`);
      this.record = read((await r.json()) as HistoryFile);
    } catch (e) {
      console.error(e);
      this.message.textContent = T.failed;
      return;
    }
    this.message.hidden = true;
    this.map = new HistoryMap(this.canvas, this.record);
    this.record.days.forEach((d, i) => {
      const b = this.button(d.large ? "" : "small", list, T.short(d.date), d.large ? T.date(d.date) : `${T.date(d.date)} · ${T.smallHint}`, () => this.show(i));
      b.setAttribute("aria-label", T.date(d.date) + (d.large ? "" : `, ${T.small}`));
      this.days.push(b);
    });
    this.show(0);
    this.attach();
    new ResizeObserver(() => this.layout()).observe(this.canvas);
    this.layout();
  }

  private attach() {
    const { cam, canvas } = this;
    const { geo } = this.record!;
    attachInput(canvas, cam, {
      moved: () => {
        if (cam.scale !== this.scale) {
          this.scale = cam.scale;
          this.zooming = performance.now() + ZOOM_MS;
        }
        this.point(this.pointer);
        this.requestDraw();
      },
      glide: (dx, dy) => {
        cam.glide(dx, dy, geo.bounds, this.map!.width, this.map!.height);
        this.requestDraw();
      },
      hover: (p) => {
        if (p || performance.now() > this.tapped + TAP_MS) this.point(p);
      },
      // A finger does not hover, and leaves the map as it goes up: what it tapped on stays until the next tap.
      click: (p) => {
        this.tapped = performance.now();
        this.point(p);
      },
      key: (e) => {
        if (e.ctrlKey || e.metaKey || e.altKey) return;
        if (e.key === ",") this.show(this.at - 1);
        else if (e.key === ".") this.show(this.at + 1);
      },
    });
  }

  show(i: number) {
    const { record, map } = this;
    if (!record || !map || !record.days[i]) return;
    this.at = i;
    const [day, before] = [record.days[i], record.days[i - 1] as Day | undefined];
    map.show(day, before);
    this.date.textContent = T.date(day.date);
    const went = changed(day, before);
    this.news.textContent = before ? T.changed(T.short(before.date), went.axis.length, went.soviet.length) : "";
    this.days.forEach((b, k) => {
      if (k === i) b.setAttribute("aria-current", "date");
      else b.removeAttribute("aria-current");
    });
    this.days[i]?.scrollIntoView({ block: "nearest", inline: "nearest" });
    this.earlier.disabled = i === 0;
    this.later.disabled = i === record.days.length - 1;
    this.tell(day);
    this.point(this.pointer);
    this.requestDraw();
  }

  // ---- The panel ----

  private fold(away: boolean) {
    this.panel.hidden = away;
    this.toggle.setAttribute("aria-expanded", String(!away));
  }

  private tell(day: Day) {
    const { trust } = this;
    trust.replaceChildren();
    el("h2", "", trust, T.trust);
    const p = (text: string, cls = "") => el("p", cls, trust, text);
    p(day.large ? T.large : T.quarter, day.large ? "" : "warn");
    p(T.german);
    const unread = day.divisions.filter((d) => d.states.includes("unread")).length;
    if (unread) p(T.unreadCount(unread));
    if (day.again) p((day.large ? T.again : T.againFirst)(day.again.units, day.again.number));
    p(T.error(day.error));
    p(T.cell);
    for (const [title, items] of [[T.guessed, day.guessed], [T.missing, day.missing]] as const) {
      if (!items.length) continue;
      el("h3", "", trust, title);
      const list = el("ul", "", trust);
      for (const item of items) el("li", "", list, item);
    }
    p(T.page(day.page), "muted");
  }

  private legend() {
    el("h2", "", this.panel, T.legend);
    const list = el("ul", "history-legend", this.panel);
    const row = (cls: string, text: string, style: Partial<CSSStyleDeclaration>, inner = "") => {
      const li = el("li", "", list);
      Object.assign(el("span", `key ${cls}`, li, inner).style, style);
      el("span", "", li, text);
    };
    row("line", T.line.read, { color: INK });
    row("line dashed", T.line.between, { color: INK });
    row("line", T.line.before, { color: FRONT_BEFORE });
    row("land", T.line.ring, { borderColor: SIDE.soviet, background: "rgba(156, 40, 32, 0.15)" });
    row("land", T.land.axis, { background: LAND.axis.held });
    row("land", T.land.axisNew, { background: LAND.axis.taken });
    row("land", T.land.soviet, { background: LAND.soviet.held });
    row("land", T.land.sovietNew, { background: LAND.soviet.taken });
    row("land", T.land.other, { background: ELSEWHERE });
    const nations = el("li", "history-nations", list);
    for (const [nation, color] of Object.entries(NATION)) {
      const one = el("span", "", nations);
      el("span", "key unit", one).style.background = color;
      one.append(T.nations[nation]);
    }
    row("unit small", T.marker.brigade, { background: NATION.ger });
    row("unit", T.marker.quick, { background: NATION.ger, outline: `2px solid ${INK}` });
    row("unit", T.marker.hollow, { background: "#fff", outline: `2px solid ${NATION.sov}` });
    row("text", T.marker.unread, { color: SIDE.soviet }, "?");
    row("unit", T.marker.listed, { background: NATION.sov, outline: "2px dashed #fff" });
  }

  private sources() {
    el("h2", "", this.panel, T.sources);
    const cite = el("p", "", this.panel, T.source.atlas);
    el("br", "", cite);
    el("b", "", cite, T.source.credit);
    el("p", "", this.panel, T.source.pamphlet);
  }

  // ---- What is under the pointer ----

  private point(p: Point | null) {
    this.pointer = p;
    const { map, record, tip } = this;
    if (!map || !record) return;
    const marks = p ? map.marksAt(p, this.cam) : [];
    if (marks.length !== this.picked.length || marks.some((m, i) => Object.values(m)[0] !== Object.values(this.picked[i])[0])) {
      this.picked = marks.slice(0, 1);
      this.requestDraw();
    }
    tip.replaceChildren();
    if (p) {
      for (const m of marks.slice(0, TOLD)) this.card(m);
      if (marks.length > TOLD) el("p", "muted", tip, T.more(marks.length - TOLD));
      if (!marks.length) this.ground(p);
    }
    tip.hidden = !tip.childElementCount;
    if (tip.hidden || !p) return;
    const [w, h] = [tip.offsetWidth, tip.offsetHeight];
    tip.style.left = `${Math.max(4, p.x + 16 + w > map.width ? p.x - 16 - w : p.x + 16)}px`;
    tip.style.top = `${Math.max(4, Math.min(p.y + 16, map.height - h - 4))}px`;
  }

  private card(m: Mark) {
    const box = el("div", "", this.tip);
    const line = (text: string) => el("p", "", box, text);
    if ("division" in m) {
      const d: HistoryDivision = m.division;
      el("b", "", box, divisionTitle(d));
      const over = [d.corps && corpsTitle({ nation: d.nation, number: d.corps }), d.army].filter(Boolean);
      if (over.length) line(T.of(over));
      for (const s of d.states) line(T.states[s]);
      if (!d.states.includes("listed")) line(T.placeRead);
      if (d.side === "soviet") line(T.seen);
    } else if ("formation" in m) {
      const f = m.formation;
      el("b", "", box, f.name);
      line(T.label(f.label));
      line(f.read ? T.placeRead : T.placeGuess);
      line(T.placeOf.formation);
      if (f.side === "soviet") line(T.seen);
    } else {
      const c = m.corps;
      el("b", "", box, corpsTitle(c));
      if (c.army) line(T.of([c.army]));
      line(T.placeRead);
      if (c.side === "soviet") line(T.seen);
    }
  }

  private ground(p: Point) {
    const { geo, st, days } = this.record!;
    const day = days[this.at];
    const at = this.cam.toWorld(p);
    const box = el("div", "");
    const ring = day.rings.find((r) => inside(at, r.points));
    if (ring) {
      el("b", "", box, T.ring(ring.name, T.sides[ring.side]));
      if (!ring.read) el("p", "", box, T.ringGuess);
      if (ring.note) el("p", "", box, ring.note);
    }
    const id = geo.find(at);
    if (id >= 0 && st.passable(id)) {
      const side: Side | undefined = day.held[id];
      el("p", "", box, `${st.provinces[id].name} · ${T.held[side ?? "other"]}`);
    }
    if (box.childElementCount) this.tip.append(box);
  }

  // ---- Drawing ----

  private layout() {
    const { cam, map, record, fitted } = this;
    if (!map || !record) return;
    map.resize();
    if (map.width > 1) {
      if (!fitted || (cam.x === fitted.x && cam.y === fitted.y && cam.scale === fitted.scale)) {
        // The panel lies over the map where there is room for both.
        const beside = !this.panel.hidden && map.width >= NARROW ? this.panel.offsetWidth + 12 : 0;
        cam.fit(record.field, map.width - beside, map.height, 40, record.geo.typical);
        this.fitted = { x: cam.x, y: cam.y, scale: cam.scale };
        this.scale = cam.scale;
      }
      cam.limit(record.geo.bounds, map.width, map.height, 16, record.geo.typical);
    }
    this.draw();
  }

  private requestDraw() {
    this.frame ||= requestAnimationFrame(() => {
      this.frame = 0;
      this.draw();
    });
  }

  private draw() {
    const now = performance.now();
    const hurry = now < this.zooming;
    this.map?.draw(this.cam, this.picked, hurry);
    if (hurry) {
      this.timer ??= setTimeout(() => {
        this.timer = null;
        this.requestDraw();
      }, this.zooming - now);
    }
  }
}
