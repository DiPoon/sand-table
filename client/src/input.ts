// Mouse, touch and keyboard on the map: drag to pan, wheel to zoom, clicks
// and shortcuts handed to the game as screen points and keys. While a drawing
// tool is on, a left drag (or a one-finger drag) draws a line instead of
// panning; a middle drag and the wheel still move the map.

import type { Camera, Point } from "./geometry";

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
  /** Whether a drawing tool is on: then a left drag draws instead of panning. */
  drawing?(): boolean;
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

const DRAG_THRESHOLD = 4; // px before a press becomes a drag

export function attachInput(canvas: HTMLCanvasElement, cam: Camera, h: InputHandlers): () => void {
  let press: { id: number; x: number; y: number; button: number; dragging: boolean; drawing: boolean; still: boolean } | null = null;

  const local = (e: MouseEvent): Point => {
    const r = canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };

  const down = (e: PointerEvent) => {
    h.shift?.(e.shiftKey);
    if (press || (e.button !== 0 && e.button !== 1)) return;
    if (e.button === 1) e.preventDefault(); // no autoscroll
    const drawing = e.button === 0 && (h.drawing?.() ?? false);
    press = { id: e.pointerId, x: e.clientX, y: e.clientY, button: e.button, dragging: false, drawing, still: true };
    canvas.setPointerCapture(e.pointerId);
    if (drawing) h.strokeStart?.(local(e), e.shiftKey);
    else if (e.button === 0) h.press?.(local(e));
  };

  const move = (e: PointerEvent) => {
    h.shift?.(e.shiftKey);
    if (press?.id === e.pointerId && Math.hypot(e.clientX - press.x, e.clientY - press.y) >= DRAG_THRESHOLD) press.still = false;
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
    else if (!p.dragging && p.button === 0) h.click?.(local(e), e.shiftKey || e.ctrlKey || e.metaKey);
  };

  const cancel = (e: PointerEvent) => {
    if (press?.id !== e.pointerId) return;
    if (press.drawing) h.strokeCancel?.();
    press = null;
    canvas.style.cursor = "";
  };

  const leave = () => {
    if (!press) h.hover?.(null);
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
    h.rightClick?.(local(e), e.shiftKey);
  };

  // The key that goes up while another window has the focus is never seen.
  const keyup = (e: KeyboardEvent) => {
    if (e.key === "Shift") h.shift?.(false);
  };
  const blur = () => h.shift?.(false);

  const key = (e: KeyboardEvent) => {
    const t = e.target as HTMLElement | null;
    // A list closed without a new choice keeps the focus. The keys of the map belong to the map again;
    // the arrows, Enter and Tab still work the list for those who came to it by the keyboard.
    const chord = e.ctrlKey || e.metaKey || e.altKey; // the browser's
    if (t?.tagName === "SELECT" && !chord && !isOpen(t) && (letterOf(e) || /^([0-9+=_[\]-]|Escape)$/.test(e.key) || e.code.startsWith("Bracket"))) {
      t.blur();
      e.preventDefault(); // no choice by its first letter
    } else if (t && (t.tagName === "SELECT" || t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
    // A focused button activates itself on Space and Enter.
    if (t?.tagName === "BUTTON" && (e.key === " " || e.key === "Enter")) return;
    if (e.altKey || ((e.ctrlKey || e.metaKey) && !/^[1-9]$/.test(e.key))) return;
    if (e.key === "Shift") h.shift?.(true);
    else h.key?.(e);
  };

  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  canvas.addEventListener("pointerup", up);
  canvas.addEventListener("pointercancel", cancel);
  canvas.addEventListener("pointerleave", leave);
  canvas.addEventListener("wheel", wheel, { passive: false });
  canvas.addEventListener("contextmenu", menu);
  window.addEventListener("keydown", key);
  window.addEventListener("keyup", keyup);
  window.addEventListener("blur", blur);
  return () => {
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
    canvas.removeEventListener("pointerup", up);
    canvas.removeEventListener("pointercancel", cancel);
    canvas.removeEventListener("pointerleave", leave);
    canvas.removeEventListener("wheel", wheel);
    canvas.removeEventListener("contextmenu", menu);
    window.removeEventListener("keydown", key);
    window.removeEventListener("keyup", keyup);
    window.removeEventListener("blur", blur);
  };
}
