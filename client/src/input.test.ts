import { afterEach, describe, expect, it, vi } from "vitest";
import { Camera } from "./geometry";
import { attachInput, letterOf } from "./input";

// Node's EventTarget is enough to exercise pointer capture, cancellation and
// event routing without a browser or the canvas renderer.
function drawing(on = true) {
  vi.stubGlobal("window", new EventTarget());
  const canvas = Object.assign(new EventTarget(), {
    style: { cursor: "" },
    setPointerCapture: vi.fn(),
    releasePointerCapture: vi.fn(),
    getBoundingClientRect: () => ({ left: 10, top: 20 }),
  });
  const handlers = {
    drawing: () => on,
    key: vi.fn(),
    shift: vi.fn(),
    moved: vi.fn(),
    click: vi.fn(),
    rightClick: vi.fn(),
    strokeStart: vi.fn(),
    strokeMove: vi.fn(),
    strokeEnd: vi.fn(),
    strokeCancel: vi.fn(),
  };
  const camera = new Camera();
  const detach = attachInput(canvas as unknown as HTMLCanvasElement, camera, handlers);
  function pointer(type: string, pointerId: number, x: number, button = 0, held: Partial<Record<Modifier, boolean>> = {}) {
    return canvas.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), {
      pointerId, clientX: x, clientY: 30, button, shiftKey: false, ctrlKey: false, metaKey: false, ...held,
    }));
  }
  return { camera, pointer, handlers, detach };
}

type Modifier = "shiftKey" | "ctrlKey" | "metaKey";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("map input while drawing", () => {
  it("discards a cancelled stroke and lets the next gesture start cleanly", () => {
    const { pointer, handlers } = drawing();
    pointer("pointerdown", 1, 20);
    pointer("pointermove", 1, 40);
    pointer("pointercancel", 1, 50);
    pointer("pointerup", 1, 60);
    expect(handlers.strokeCancel).toHaveBeenCalledOnce();
    expect(handlers.strokeEnd).not.toHaveBeenCalled();
    pointer("pointerdown", 2, 30);
    pointer("pointerup", 2, 32);
    expect(handlers.strokeStart).toHaveBeenLastCalledWith({ x: 20, y: 10 }, false);
    expect(handlers.strokeEnd).toHaveBeenCalledExactlyOnceWith({ x: 22, y: 10 });
    expect(handlers.click).not.toHaveBeenCalled();
  });

  it("keeps the original pointer in charge when a second touch arrives or is cancelled", () => {
    const { pointer, handlers } = drawing();
    pointer("pointerdown", 1, 20);
    pointer("pointerdown", 2, 50);
    pointer("pointermove", 2, 70);
    pointer("pointercancel", 2, 70);
    pointer("pointermove", 1, 80);
    pointer("pointerup", 1, 90);
    expect(handlers.strokeStart).toHaveBeenCalledOnce();
    expect(handlers.strokeCancel).not.toHaveBeenCalled();
    expect(handlers.strokeMove).toHaveBeenCalledExactlyOnceWith({ x: 70, y: 10 });
    expect(handlers.strokeEnd).toHaveBeenCalledExactlyOnceWith({ x: 80, y: 10 });
    expect(handlers.moved).not.toHaveBeenCalled();
  });

  it("still pans with the middle button and hands a right click to the order handler", () => {
    const { pointer, handlers, camera, detach } = drawing();
    pointer("pointerdown", 1, 20, 1);
    pointer("pointermove", 1, 50, 1);
    pointer("pointerup", 1, 50, 1);
    expect(camera.x).toBe(-30);
    expect(handlers.moved).toHaveBeenCalledOnce();
    expect(pointer("contextmenu", 1, 40, 2)).toBe(false);
    expect(handlers.rightClick).toHaveBeenCalledExactlyOnceWith({ x: 30, y: 10 }, false);
    detach();
    pointer("pointerdown", 1, 20);
    expect(handlers.strokeStart).not.toHaveBeenCalled();
  });
});

describe("letters of the shortcuts", () => {
  it("reads the key, and its place when an input method gives no Latin letter", () => {
    expect(letterOf({ key: "S", code: "KeyS" })).toBe("s");
    expect(letterOf({ key: "s", code: "KeyO" })).toBe("s"); // another layout
    expect(letterOf({ key: "ㄴ", code: "KeyS" })).toBe("s");
    expect(letterOf({ key: "Process", code: "KeyS" })).toBe("s");
    for (const [key, code] of [["1", "Digit1"], ["Shift", "ShiftLeft"], ["[", "BracketLeft"]]) expect(letterOf({ key, code })).toBe("");
  });
});

describe("modifier keys on the map", () => {
  it("adds to the selection with Shift, Ctrl or Cmd, and queues a right click with Shift only", () => {
    const { pointer, handlers } = drawing(false);
    for (const key of [undefined, "shiftKey", "ctrlKey", "metaKey"] as const) {
      pointer("pointerdown", 1, 20);
      pointer("pointerup", 1, 20, 0, key && { [key]: true });
      expect(handlers.click, key).toHaveBeenLastCalledWith({ x: 10, y: 10 }, key !== undefined);
      pointer("contextmenu", 1, 20, 2, key && { [key]: true });
      expect(handlers.rightClick, key).toHaveBeenLastCalledWith({ x: 10, y: 10 }, key === "shiftKey");
    }
  });

  it("takes the digits with Ctrl or Cmd, and leaves the browser its other shortcuts", () => {
    const { handlers } = drawing();
    const press = (key: string, held: object = {}) =>
      window.dispatchEvent(Object.assign(new Event("keydown"), { key, ctrlKey: false, metaKey: false, altKey: false, ...held }));
    for (const held of [{}, { ctrlKey: true }, { metaKey: true }]) press("3", held);
    expect(handlers.key).toHaveBeenCalledTimes(3);
    for (const key of ["0", "s", "+", "f"]) press(key, { ctrlKey: true });
    press("3", { altKey: true });
    expect(handlers.key).toHaveBeenCalledTimes(3);
    press("+");
    expect(handlers.key).toHaveBeenCalledTimes(4);
  });

  it("tells when Shift goes down and up, even if the key itself was not seen", () => {
    const { pointer, handlers } = drawing();
    const send = (type: string, key?: string) => window.dispatchEvent(Object.assign(new Event(type), { key }));
    const last = () => handlers.shift.mock.lastCall;
    send("keydown", "Shift");
    expect(last()).toEqual([true]);
    expect(handlers.key).not.toHaveBeenCalled();
    send("keyup", "a");
    expect(last()).toEqual([true]);
    send("keyup", "Shift");
    expect(last()).toEqual([false]);
    // Let go while another window had the focus.
    send("keydown", "Shift");
    send("blur");
    expect(last()).toEqual([false]);
    // Pressed while a list of the bar had it: the pointer says so, before the stroke starts or moves.
    pointer("pointermove", 1, 20, 0, { shiftKey: true });
    expect(last()).toEqual([true]);
    handlers.strokeStart.mockImplementation(() => expect(last()).toEqual([false]));
    pointer("pointerdown", 1, 20);
    handlers.strokeMove.mockImplementation(() => expect(last()).toEqual([true]));
    pointer("pointermove", 1, 60, 0, { shiftKey: true });
    expect(handlers.strokeStart).toHaveBeenCalledOnce();
    expect(handlers.strokeMove).toHaveBeenCalledOnce();
  });

  it("takes its keys back from a list that was closed without a new choice", () => {
    const { handlers } = drawing();
    const press = (key: string, open: boolean, code = "", ctrlKey = false) => {
      const list = { tagName: "SELECT", matches: () => open, blur: vi.fn() };
      const e = Object.assign(new Event("keydown", { cancelable: true }), { key, code, ctrlKey });
      Object.defineProperty(e, "target", { value: list });
      window.dispatchEvent(e);
      expect(e.defaultPrevented).toBe(list.blur.mock.calls.length > 0);
      return { left: list.blur.mock.calls.length > 0, seen: handlers.key.mock.lastCall?.[0] === e };
    };
    expect(press("e", true)).toEqual({ left: false, seen: false });
    for (const key of ["e", "[", "Escape", "3"]) expect(press(key, false), key).toEqual({ left: true, seen: true });
    expect(press("ㄷ", false, "KeyE")).toEqual({ left: true, seen: true });
    expect(press("r", false, "KeyR", true), "reload").toEqual({ left: false, seen: false });
    for (const key of ["ArrowDown", "Enter", "Tab", " "]) expect(press(key, false), key).toEqual({ left: false, seen: false });
  });
});
