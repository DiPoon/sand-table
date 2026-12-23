// The screen where a match that is over is watched again: the whole map without fog, and a bar to
// go to any moment of it. It lies over the game and has a map, a camera and a store of its own:
// nothing here can give an order, and the game is as it was when the player comes back.

import { type Snapshot } from "../gen/sandtable/v1/sandtable_pb";
import { Camera, type MapGeometry, type Point } from "../geometry";
import { attachInput } from "../input";
import { factionColor, type Highlight, type MapMode, Renderer } from "../render";
import { fetchFrame, PACES, Replay, type Viewer } from "../replay";
import { countOf } from "../roster";
import { type Division, type StaticInfo, Store } from "../store";
import { clock, S } from "../strings";
import { el, swatch } from "./dom";
import { provinceName } from "./works";

/** While the wheel turns, and this long after, the map is stretched rather than painted anew (as in game.ts). */
const ZOOM_MS = 150;
const BLINK_MS = 150;

export class ReplayScreen {
  readonly root: HTMLElement;
  readonly store = new Store();
  readonly cam = new Camera();
  readonly replay: Replay;
  private readonly canvas: HTMLCanvasElement;
  private readonly renderer: Renderer;
  private readonly message: HTMLElement;
  private readonly panel: HTMLElement;
  private readonly panelTitle: HTMLElement;
  private readonly panelBody: HTMLElement;
  private readonly slider: HTMLInputElement;
  private readonly playButton: HTMLButtonElement;
  private readonly time: HTMLElement;
  private readonly first: HTMLButtonElement;
  private readonly paceButtons: HTMLButtonElement[] = [];
  private readonly modeButtons = new Map<MapMode, HTMLButtonElement>();
  private readonly hl: Highlight = {
    province: -1, hover: -1, selected: new Set(), pending: [], rings: new Set(), site: null, offered: [], loose: false,
    mode: "political", armies: [], army: 0, picked: new Set(), stroke: null,
  };
  /** The provinces whose divisions are listed: one, or those under a marker of divisions that stand together. */
  private cells: readonly number[] = [];
  /** What was under the button when it went down: the map may have moved on by the time it is up. */
  private pressed: readonly number[] = [];
  /** Under this screen, and out of reach meanwhile. */
  private readonly under: HTMLElement[];
  private readonly stopped = new AbortController();
  private readonly cleanup: (() => void)[] = [];
  private fitted: { x: number; y: number; scale: number } | null = null;
  private held = false;
  private frame = 0;
  private zooming = 0;
  private scale = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  /** Waits for the map to be drawn. */
  private drawnThen: (() => void)[] = [];

  constructor(
    parent: HTMLElement,
    private readonly st: StaticInfo,
    private readonly geo: MapGeometry,
    readonly matchKey: string,
    private readonly game: { who(): Omit<Viewer, "matchKey">; closed(byKey: boolean): void },
  ) {
    this.store.static = st;
    this.under = ([...parent.children] as HTMLElement[]).filter((e) => !e.inert);
    for (const e of this.under) e.inert = true;
    this.root = el("section", "replay", parent);
    this.root.setAttribute("aria-label", S.replay.title);
    const wrap = el("div", "mapwrap", this.root);
    this.canvas = el("canvas", "map", wrap);
    this.renderer = new Renderer(this.canvas, () => this.requestDraw());
    this.renderer.setMap(geo, st);

    const button = (cls: string, parent: HTMLElement, text: string, title: string, click: (e: MouseEvent) => void) => {
      const b = el("button", cls, parent, text);
      b.type = "button";
      b.title = title;
      b.addEventListener("pointerdown", (e) => e.preventDefault()); // keep Space for playing
      b.addEventListener("click", click);
      return b;
    };
    const bar = el("div", "mapbar", wrap);
    const modes = el("div", "mapmodes", bar);
    modes.setAttribute("role", "group");
    modes.setAttribute("aria-label", S.mapMode);
    // What the economy map shows is what this one does not: stocks and what is on the way.
    for (const mode of ["political", "terrain"] as MapMode[]) {
      const b = button("", modes, S.modes[mode], "", () => this.setMode(mode));
      b.dataset.mode = mode;
      this.modeButtons.set(mode, b);
    }
    const nations = el("ul", "replay-nations", wrap);
    nations.setAttribute("aria-label", S.replay.nations);
    for (const f of st.factions) {
      const li = el("li", "", nations);
      swatch(factionColor(f.id), li);
      li.append(f.name || f.key);
    }
    el("div", "hint", wrap, S.replay.pick);

    this.panel = el("aside", "panel replay-panel", wrap);
    this.panel.hidden = true;
    const head = el("div", "replay-head", this.panel);
    this.panelTitle = el("h2", "", head);
    button("close", head, "×", S.replay.close, () => this.pick([])).setAttribute("aria-label", S.replay.close);
    this.panelBody = el("div", "panel-body", this.panel);

    this.message = el("div", "replay-message", wrap);
    this.message.setAttribute("role", "status");

    const row = el("div", "replay-bar", this.root);
    this.first = button("first", row, "⏮", S.replay.first, () => this.replay.seek(0));
    this.first.setAttribute("aria-label", S.replay.first);
    this.playButton = button("play", row, "", S.replay.playHint, () => this.replay.play(!this.replay.playing));
    this.slider = el("input", "", row);
    this.slider.type = "range";
    this.slider.min = this.slider.value = "0";
    this.slider.setAttribute("aria-label", S.replay.bar);
    this.slider.addEventListener("input", () => this.replay.seek(Number(this.slider.value)));
    this.slider.addEventListener("pointerdown", () => this.grab());
    this.time = el("output", "replay-time", row);
    const paces = el("div", "replay-paces", row);
    paces.setAttribute("role", "group");
    paces.setAttribute("aria-label", S.replay.pace);
    PACES.forEach((_, i) => {
      const what = S.replay.paces[i];
      this.paceButtons.push(button("", paces, what, S.replay.paceHint(what), () => this.replay.setPace(i)));
    });
    button("primary leave-replay", row, S.replay.leave, S.replay.leaveHint, (e) => this.close(e.detail === 0));

    this.replay = new Replay({
      ask: (tick) => fetchFrame({ ...game.who(), matchKey }, tick, this.stopped.signal),
      show: (view) => this.show(view),
      changed: () => this.update(),
    });
    this.setMode("political");
    this.update();

    const ro = new ResizeObserver(() => this.layout());
    ro.observe(wrap);
    this.cleanup.push(() => ro.disconnect());
    this.cleanup.push(
      attachInput(this.canvas, this.cam, {
        moved: () => {
          if (this.cam.scale !== this.scale) this.zooming = performance.now() + ZOOM_MS;
          this.scale = this.cam.scale;
          this.requestDraw();
        },
        glide: (dx, dy) => {
          this.cam.glide(dx, dy, this.geo.bounds, this.renderer.width, this.renderer.height);
          this.requestDraw();
        },
        hover: (p) => this.hover(p),
        press: (p) => (this.pressed = this.cellsAt(p)),
        click: () => this.pick(this.pressed),
        key: (e) => this.key(e),
      }),
    );
  }

  /** Back to the game. `byKey`: whoever leaves works the page by the keyboard. */
  close(byKey = false) {
    if (this.stopped.signal.aborted) return;
    this.stopped.abort();
    this.replay.stop();
    for (const f of this.cleanup) f();
    if (this.frame) cancelAnimationFrame(this.frame);
    if (this.timer) clearTimeout(this.timer);
    this.root.remove();
    for (const e of this.under) e.inert = false;
    this.game.closed(byKey);
  }

  /** Whether what is asked for is on the screen, for tests. */
  get drawn(): boolean {
    return this.replay.state === "ready" && this.replay.shown === this.replay.target && this.frame === 0 && !this.drawnThen.length;
  }

  /** Screen position of a province's site, for tests. */
  screenOf(province: number): Point {
    const r = this.canvas.getBoundingClientRect();
    const s = this.cam.toScreen(this.geo.sites[province]);
    return { x: s.x + r.left, y: s.y + r.top };
  }

  // ---- Time ----

  private show(view: Snapshot): Promise<void> {
    this.store.snapshot(view);
    this.fill();
    return new Promise((done) => {
      this.drawnThen.push(done);
      this.requestDraw();
    });
  }

  /** The mouse has the bar until it lets go, wherever that is. Then the keys are the map's again. */
  private grab() {
    this.held = true;
    this.replay.hold(true);
    const over = new AbortController();
    const release = () => {
      over.abort();
      this.held = false;
      this.replay.hold(false);
      this.slider.blur();
    };
    const signal = AbortSignal.any([over.signal, this.stopped.signal]);
    window.addEventListener("pointerup", release, { signal });
    window.addEventListener("pointercancel", release, { signal });
    window.addEventListener("pointermove", (e) => e.buttons || release(), { signal }); // let go where nobody saw it
  }

  private key(e: KeyboardEvent) {
    if (e.code === "Space" || e.key === " ") {
      e.preventDefault();
      if (!e.repeat) this.replay.play(!this.replay.playing);
    } else if ("+=-_".includes(e.key)) this.replay.setPace(this.replay.pace + ("+=".includes(e.key) ? 1 : -1));
    else if (e.key === "Escape") this.pick([]);
  }

  private update() {
    const { state, end, checked, target, shown, unheard, playing, pace } = this.replay;
    const ready = state === "ready";
    this.message.hidden = ready && !unheard;
    this.message.textContent = unheard ? S.replay.unheard : state === "broken" ? S.replay.broken
      : ready ? "" : S.replay.checking(end ? Math.floor((100 * checked) / end) : 0);
    this.slider.disabled = this.playButton.disabled = this.first.disabled = !ready;
    this.slider.max = String(end);
    if (!this.held) this.slider.value = String(target);
    this.playButton.textContent = playing ? S.replay.pause : S.replay.play;
    this.playButton.classList.toggle("active", playing);
    // The moment of the map, not that of the bar: an answer may take long.
    this.time.textContent = ready ? S.replay.of(clock(shown), clock(end)) : "";
    this.slider.setAttribute("aria-valuetext", ready ? S.replay.of(clock(target), clock(end)) : "");
    this.paceButtons.forEach((b, i) => {
      b.classList.toggle("active", i === pace);
      b.setAttribute("aria-pressed", String(i === pace));
    });
  }

  // ---- What stands where ----

  private cellsAt(p: Point): number[] {
    if (this.replay.shown < 0) return []; // nothing is known yet of who stands there
    const hit = this.renderer.hit(p);
    // From far a marker stands for the divisions of the provinces around it.
    if (hit && "stack" in hit) {
      const cells = new Map<number, number>();
      for (const id of hit.stack) {
        const at = this.store.division(id)?.province;
        if (at === undefined) continue; // gone since the map was drawn
        cells.set(at, (cells.get(at) ?? 0) + 1);
      }
      return [...cells].sort(([a, n], [b, m]) => m - n || a - b).map(([at]) => at);
    }
    const at = this.geo.find(this.cam.toWorld(p));
    return at >= 0 ? [at] : [];
  }

  private pick(cells: readonly number[]) {
    this.cells = cells;
    this.hl.province = cells.length === 1 ? cells[0] : -1;
    this.hl.listed = cells.length > 1 ? cells : [];
    this.panelBody.scrollTop = 0;
    this.fill();
    this.requestDraw();
  }

  /** Lists the divisions of the chosen provinces as they stand now, by nation. The provinces stay chosen while time moves. */
  private fill() {
    const { cells, store, st } = this;
    this.panel.hidden = !cells.length;
    if (!cells.length) return;
    this.panelTitle.textContent = S.replay.cells(provinceName(store, cells[0]), cells.length - 1);
    const { scrollTop } = this.panelBody;
    this.panelBody.replaceChildren();
    if (cells.length === 1) {
      const p = store.provinces[cells[0]];
      const owner = st.faction(p?.controller ?? 0);
      const line = el("p", "replay-owner", this.panelBody);
      if (owner) {
        swatch(factionColor(owner.id), line);
        line.append(owner.name || owner.key);
      }
      const facts = [p?.factory && S.replay.level(S.factory, p.factory), p?.hub && S.replay.level(S.supplyHub, p.hub)];
      for (const fact of facts) if (fact) el("span", "muted", line, fact);
    }
    const chosen = new Set(cells);
    const by = new Map<number, Division[]>();
    for (const d of store.divisions) {
      if (!chosen.has(d.province)) continue;
      const list = by.get(d.faction);
      if (list) list.push(d);
      else by.set(d.faction, [d]);
    }
    if (!by.size) el("p", "muted", this.panelBody, S.replay.empty);
    for (const [id, list] of [...by].sort(([a, x], [b, y]) => y.length - x.length || a - b)) {
      const faction = st.faction(id);
      const title = el("h3", "", this.panelBody);
      title.dataset.faction = faction?.key;
      swatch(factionColor(id), title);
      title.append(`${faction?.name || faction?.key} · ${countOf(store, list)}`);
      const rows = el("ul", "replay-divisions", this.panelBody);
      for (const d of list) {
        const li = el("li", "", rows);
        const type = st.unitTypes[d.type];
        el("span", "name", li, d.name);
        el("span", "muted", li, [type?.name || type?.key, d.retreating && S.replay.retreating].filter(Boolean).join(" · "));
        el("span", "state", li, S.replay.condition(d.strength, type?.maxStrength ?? 0, d.org, type?.maxOrg ?? 0));
      }
    }
    this.panelBody.scrollTop = scrollTop;
  }

  private hover(p: Point | null) {
    const at = p ? this.geo.find(this.cam.toWorld(p)) : -1;
    this.canvas.style.cursor = p && this.renderer.hit(p) ? "pointer" : "";
    if (at === this.hl.hover) return;
    this.hl.hover = at;
    this.requestDraw();
  }

  // ---- Drawing ----

  private setMode(mode: MapMode) {
    this.hl.mode = mode;
    for (const [m, b] of this.modeButtons) {
      b.classList.toggle("active", m === mode);
      b.setAttribute("aria-pressed", String(m === mode));
    }
    this.requestDraw();
  }

  private layout() {
    this.renderer.resize();
    const { cam, geo, renderer, fitted } = this;
    if (renderer.width > 1) {
      if (!fitted || (cam.x === fitted.x && cam.y === fitted.y && cam.scale === fitted.scale)) {
        cam.fit(geo.bounds, renderer.width, renderer.height, 16, geo.typical);
        this.fitted = { x: cam.x, y: cam.y, scale: cam.scale };
        this.scale = cam.scale;
      } else cam.limit(geo.bounds, renderer.width, renderer.height, 16, geo.typical);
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
    const start = performance.now();
    const hurry = start < this.zooming;
    const animating = this.renderer.draw(this.store, this.cam, this.hl, start, hurry);
    const drawn = this.drawnThen.splice(0);
    // Once the browser has painted it, and has let through what the player did meanwhile.
    if (drawn.length) setTimeout(() => drawn.forEach((done) => done()));
    if ((hurry || animating) && !this.timer) {
      this.timer = setTimeout(() => {
        this.timer = null;
        this.requestDraw();
      }, hurry ? this.zooming - start : BLINK_MS);
    }
  }
}
