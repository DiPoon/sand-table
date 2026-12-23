// Mouse, touch and keyboard on the map: a left drag of the mouse picks with a
// rectangle, a middle drag and one finger pan, the wheel zooms, the arrow keys
// and WASD move the map, and clicks and shortcuts are handed to the game as
// screen points and keys. While a drawing tool is on, a left drag (or a
// one-finger drag) draws a line instead; the rest still moves the map.

import type { Camera, Point } from "./geometry";
import { Glide, wayOf } from "./glide";

export interface InputHandlers {
  /** The camera moved; redraw. */
  moved(): void;
  /** The left button went down, outside of a drawing. A click may follow, several ticks later. */
  press?(p: Point): void;
  /** Left click without dragging. `add` is with Shift, Ctrl or Cmd. */
  click?(p: Point, add: boolean): void;
  /** A left click before anything else, in window coordinates. True when something above the map took it. */
  over?(x: number, y: number): boolean;
  /** Right click. The browser menu is suppressed on the map. */
  rightClick?(p: Point, shift: boolean): void;
  /** Mouse over the map, or null when it left. */
  hover?(p: Point | null): void;
  /** A key pressed while no text field has focus. With Ctrl or Cmd only the digits: the rest is the browser's. */
  key?(e: KeyboardEvent): void;
  /** Shift went down or up, wherever that was seen first: a key, or a pointer event after a key that went elsewhere. */
  shift?(down: boolean): void;
  /** Whether a drawing tool is on: then a left drag draws. */
  drawing?(): boolean;
  /** Whether a left drag of the mouse picks with a rectangle. Otherwise it pans, as a finger always does. */
  picking?(): boolean;
  /** The rectangle: it starts where `press` was, once the pointer has moved off, and ends. `add` is with Shift, Ctrl or Cmd. */
  pickStart?(): void;
  pickMove?(p: Point): void;
  pickEnd?(p: Point, add: boolean): void;
  pickCancel?(): void;
  /** The keys or the edge of the screen take the view so many pixels right and down. */
  glide?(dx: number, dy: number): void;
  /** A drawing stroke: it starts where the button went down, moves, and ends. */
  strokeStart?(p: Point, shift: boolean): void;
  strokeMove?(p: Point): void;
  strokeEnd?(p: Point): void;
  strokeCancel?(): void;
}

/**
 * The Latin letter of a key, in lower case, or "" for other keys. While an input method writes
 * another script the key has no such letter, and its place on the keyboard tells.
 */
export function letterOf({ key, code }: Pick<KeyboardEvent, "key" | "code">): string {
  if (/^[a-z]$/i.test(key)) return key.toLowerCase();
  return /^Key[A-Z]$/.test(code) ? code[3].toLowerCase() : "";
}

/** Whether a list is unfolded. A browser that cannot tell keeps its keys to the list. */
function isOpen(list: HTMLElement): boolean {
  try {
    return list.matches(":open");
  } catch {
    return true;
  }
}

/** What has the focus: a place to write in, a list, a slider, or something that a key sets off. Rows are none of these. */
function controlOf(e: HTMLElement | null): "text" | "list" | "slider" | "button" | null {
  if (!e) return null;
  if (e.tagName === "SELECT") return "list";
  if (e.tagName === "BUTTON" || e.tagName === "SUMMARY") return "button";
  if (e.tagName === "INPUT") {
    const { type } = e as HTMLInputElement;
    return type === "checkbox" ? "button" : type === "range" ? "slider" : "text";
  }
  return e.tagName === "TEXTAREA" || e.isContentEditable ? "text" : null;
}

/**
 * Keys of the map that a browser takes for its own while Ctrl, Cmd or Alt is down, as after a click
 * that adds: they mark all text, ask to save the page or to keep its address, go back to the page
 * before, or take the focus to the address bar. What a player may well mean is left alone: to load
 * the page again, find, copy and zoom. Ctrl+W closes the tab, and no page can keep it from that.
 */
const SPOILS = /^([adesx[\]]|Arrow.*)$/;

const DRAG_THRESHOLD = 4; // px before a press becomes a drag

interface Press {
  id: number;
  x: number;
  y: number;
  button: number;
  dragging: boolean;
  drawing: boolean;
  /** A drag picks. */
  picking: boolean;
  /** With Shift, Ctrl or Cmd down. */
  add: boolean;
  still: boolean;
}

const adds = (e: MouseEvent) => e.shiftKey || e.ctrlKey || e.metaKey;

/** The focus came by the Tab key, not by the mouse, and what has it is worked by the keyboard: whichever map has the input. */
let tabbed = false;

export function attachInput(canvas: HTMLCanvasElement, cam: Camera, h: InputHandlers): () => void {
  let press: Press | null = null;
  /** Where the pointer was last seen over the map, or in a drag that began there. */
  let at: Point | null = null;
  /** The right button has dropped a rectangle: the menu that it asks for is no order. */
  let dropped = false;

  const glide = new Glide((dx, dy) => {
    h.glide?.(dx, dy);
    // The land goes by under a pointer that rests.
    if (!at) return;
    if (press?.picking && press.dragging) h.pickMove?.(at);
    else if (press?.drawing) h.strokeMove?.(at);
    else if (!press) h.hover?.(at);
  });

  const local = (e: MouseEvent): Point => {
    const r = canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const down = (e: PointerEvent) => {
    h.shift?.(e.shiftKey);
    dropped = false;
    // A button goes down alone: the one before went up unseen.
    if (press?.id === e.pointerId && e.pointerType === "mouse") cancel(e);
    if (press || (e.button !== 0 && e.button !== 1)) return;
    if (e.button === 1) e.preventDefault(); // no autoscroll
    const drawing = e.button === 0 && (h.drawing?.() ?? false);
    const picking = e.button === 0 && !drawing && e.pointerType === "mouse" && (h.picking?.() ?? false);
    press = { id: e.pointerId, x: e.clientX, y: e.clientY, button: e.button, dragging: false, drawing, picking, add: adds(e), still: true };
    at = local(e);
    canvas.setPointerCapture(e.pointerId);
    if (drawing) h.strokeStart?.(local(e), e.shiftKey);
    else if (e.button === 0) h.press?.(local(e));
  };

  const move = (e: PointerEvent) => {
    h.shift?.(e.shiftKey);
    if (press?.id === e.pointerId && Math.hypot(e.clientX - press.x, e.clientY - press.y) >= DRAG_THRESHOLD) press.still = false;
    if (!press || press.id === e.pointerId) at = local(e);
    if (press?.id === e.pointerId && e.pointerType === "mouse" && !(e.buttons & (press.button === 1 ? 4 : 1))) {
      // With another one still down this is how a button goes up; with none, it did so where nobody saw it.
      const rectangle = press.picking && press.dragging; // the other one has dropped it
      dropped = rectangle && (e.buttons & 2) > 0;
      if (e.buttons && !rectangle) up(e);
      else cancel(e);
      return h.hover?.(local(e));
    }
    if (press?.id === e.pointerId && press.picking) return pick(e, press);
    if (press && press.id === e.pointerId && press.drawing) {
      h.strokeMove?.(local(e));
      return;
    }
    if (press && press.id === e.pointerId) {
      const dx = e.clientX - press.x;
      const dy = e.clientY - press.y;
      if (!press.dragging && Math.hypot(dx, dy) >= DRAG_THRESHOLD) {
        press.dragging = true;
        canvas.style.cursor = "grabbing";
      }
      if (press.dragging) {
        cam.pan(dx, dy);
        press.x = e.clientX;
        press.y = e.clientY;
        h.moved();
      }
      return;
    }
    h.hover?.(local(e));
  };

  const pick = (e: PointerEvent, p: Press) => {
    if (!p.dragging) {
      if (p.still) return;
      p.dragging = true;
      h.pickStart?.();
    }
    if (e.buttons === 1) h.pickMove?.(local(e));
    else {
      // Another one went down on top of it.
      dropped = (e.buttons & 2) > 0;
      h.pickCancel?.();
    }
  };

  const up = (e: PointerEvent) => {
    if (!press || press.id !== e.pointerId) return;
    const p = press;
    press = null;
    canvas.releasePointerCapture(e.pointerId);
    canvas.style.cursor = "";
    const still = p.still && Math.hypot(e.clientX - p.x, e.clientY - p.y) < DRAG_THRESHOLD;
    if (p.button === 0 && still && h.over?.(e.clientX, e.clientY)) {
      if (p.drawing) h.strokeCancel?.();
    } else if (p.drawing) h.strokeEnd?.(local(e));
    else if (p.picking && p.dragging) h.pickEnd?.(local(e), p.add || adds(e));
    else if (!p.dragging && p.button === 0) h.click?.(local(e), adds(e));
  };

  const cancel = (e: PointerEvent) => {
    if (press?.id !== e.pointerId) return;
    if (press.drawing) h.strokeCancel?.();
    if (press.picking) h.pickCancel?.();
    press = null;
    canvas.style.cursor = "";
  };

  const leave = () => {
    if (press) return;
    at = null;
    h.hover?.(null);
  };

  const wheel = (e: WheelEvent) => {
    e.preventDefault();
    // Line-based deltas (some mice) are much smaller numbers than pixel deltas.
    const dy = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaY;
    cam.zoomAt(local(e), Math.exp(-dy * 0.0015));
    h.moved();
  };

  const menu = (e: MouseEvent) => {
    e.preventDefault();
    if (dropped || (press?.picking && press.dragging)) {
      dropped = false;
      return;
    }
    h.rightClick?.(local(e), e.shiftKey);
  };

  // The key that goes up while another window has the focus is never seen.
  const keyup = (e: KeyboardEvent) => {
    if (e.key === "Shift") h.shift?.(false);
    glide.release(e.code);
  };
  const blur = () => {
    h.shift?.(false);
    glide.stop();
    if (press?.picking) h.pickCancel?.();
  };

  // Anywhere on the page: the bars at the top and at the bottom are at the edge too.
  const point = (e: PointerEvent) => {
    if (e.pointerType !== "mouse") return;
    const busy = e.buttons !== 0 && !(press?.picking && press.dragging);
    if (busy || (e.target as Element | null)?.closest?.("dialog")) glide.unpoint();
    else glide.point(e.clientX, e.clientY);
  };
  const out = (e: PointerEvent) => {
    if (!e.relatedTarget) glide.unpoint();
  };

  const tab = (e: KeyboardEvent) => {
    if (e.key === "Tab") tabbed = true;
  };
  const mouse = (e: Event) => {
    tabbed = false;
    // The list unfolds, and what goes up meanwhile is not seen.
    if (controlOf(e.target as HTMLElement) === "list") glide.stop();
  };

  const key = (e: KeyboardEvent) => {
    const t = e.target as HTMLElement | null;
    const kind = controlOf(t);
    // Whoever writes, or chooses from an unfolded list, has all the keys.
    if (kind === "text" || (kind === "list" && isOpen(t!))) return glide.stop();
    const chord = e.ctrlKey || e.metaKey || e.altKey; // the browser's
    const unfolds = kind === "list" && e.altKey && /^Arrow(Up|Down)$/.test(e.key);
    if (unfolds || (kind === "list" && /^(Enter| |F4)$/.test(e.key))) glide.stop(); // what goes up meanwhile is not seen
    if (chord && !e.shiftKey && SPOILS.test(letterOf(e) || e.key) && !unfolds) e.preventDefault();
    if (kind === "slider" && /^(Arrow|Page|Home$|End$)/.test(e.key)) {
      // Whoever came to it by Tab moves it. To the others the arrows are the map's, as always.
      if (tabbed && !chord) return;
      e.preventDefault();
      t!.blur();
    } else if (kind && kind !== "slider") {
      if (e.key === "Enter" || (e.key === " " && tabbed)) return; // works it
      // What the mouse was last used on keeps the focus, but none of the keys of the map. A closed
      // list would change its choice unseen: by the arrows, by a first letter, by Home and End.
      const typed = !!letterOf(e) || e.key.length === 1;
      const chooses = kind === "list" && !chord && (typed || /^(Arrow|Page|Home$|End$|Escape$)/.test(e.key));
      const arrow = e.key.startsWith("Arrow");
      if (chooses) e.preventDefault();
      if (tabbed ? chooses && !arrow : chooses || e.key === " ") t!.blur();
    }
    if (e.key === "Meta") glide.stop(); // the Mac does not tell which keys go up meanwhile
    if (e.altKey || ((e.ctrlKey || e.metaKey) && !/^[1-9]$/.test(e.key))) return;
    const way = wayOf(letterOf(e) || e.key);
    if (way && !chord) {
      if (e.key.startsWith("Arrow")) e.preventDefault(); // a list that was clicked would scroll
      glide.press(e.code, way);
    } else if (e.key === "Shift") h.shift?.(true);
    else h.key?.(e);
  };

  /** The browser shows a menu of its own, beside the map: what goes up meanwhile is not seen. */
  const context = (e: Event) => {
    if (!e.defaultPrevented) glide.stop();
  };

  // The browser would drag marked text, and take the pointer away from what is dragged here.
  const native = (e: Event) => e.preventDefault();

  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  canvas.addEventListener("pointerup", up);
  canvas.addEventListener("pointercancel", cancel);
  canvas.addEventListener("pointerleave", leave);
  canvas.addEventListener("wheel", wheel, { passive: false });
  canvas.addEventListener("contextmenu", menu);
  window.addEventListener("keydown", tab, true);
  window.addEventListener("pointerdown", mouse, true);
  window.addEventListener("dragstart", native);
  window.addEventListener("contextmenu", context);
  window.addEventListener("keydown", key);
  window.addEventListener("keyup", keyup);
  window.addEventListener("blur", blur);
  window.addEventListener("pointermove", point);
  window.addEventListener("pointerout", out);
  return () => {
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
    canvas.removeEventListener("pointerup", up);
    canvas.removeEventListener("pointercancel", cancel);
    canvas.removeEventListener("pointerleave", leave);
    canvas.removeEventListener("wheel", wheel);
    canvas.removeEventListener("contextmenu", menu);
    window.removeEventListener("keydown", tab, true);
    window.removeEventListener("pointerdown", mouse, true);
    window.removeEventListener("dragstart", native);
    window.removeEventListener("contextmenu", context);
    window.removeEventListener("keydown", key);
    window.removeEventListener("keyup", keyup);
    window.removeEventListener("blur", blur);
    window.removeEventListener("pointermove", point);
    window.removeEventListener("pointerout", out);
    glide.stop();
  };
}
