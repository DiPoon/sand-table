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
  function pointer(type: string, pointerId: number, x: number, button = 0, held: Partial<Record<Modifier, boolean>> & { pointerType?: string; buttons?: number } = {}) {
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

  it("takes its keys back from what the mouse was last used on, and leaves Space to who came by Tab", () => {
    const { handlers, detach } = drawing();
    vi.stubGlobal("requestAnimationFrame", vi.fn(() => 0)); // no frame comes, so that each key moves the map by itself
    const glide = vi.fn();
    Object.assign(handlers, { glide });
    const press = (tagName: string, key: string, { open = false, code = "", type = "", ...held } = {} as Record<string, unknown>) => {
      const target = { tagName, type, matches: () => open, blur: vi.fn() };
      const send = (kind: string, more: object) => {
        const e = Object.assign(new Event(kind, { cancelable: true }), more);
        Object.defineProperty(e, "target", { value: target });
        window.dispatchEvent(e);
        return e;
      };
      handlers.key.mockClear();
      glide.mockClear();
      const e = send("keydown", { key, code, ...held });
      send("keyup", { key, code });
      return [
        e.defaultPrevented && "kept", target.blur.mock.calls.length && "left",
        handlers.key.mock.calls.length && "map", glide.mock.calls.length && "glides",
      ].filter(Boolean).join(" ");
    };
    const by = (how: "mouse" | "Tab") => window.dispatchEvent(Object.assign(new Event(how === "Tab" ? "keydown" : "pointerdown"), { key: "Tab" }));
    const arrow = { code: "ArrowDown" };
    for (const how of ["mouse", "Tab"] as const) {
      by(how);
      // Unfolded, the list has them all.
      for (const key of ["e", "ArrowDown", " ", "Escape", "3"]) expect(press("SELECT", key, { open: true }), key).toBe("");
      for (const key of ["e", "[", "Escape", "3"]) expect(press("SELECT", key), key).toBe("kept left map");
      expect(press("SELECT", "ㄷ", { code: "KeyE" })).toBe("kept left map");
      expect(press("SELECT", "s", { code: "KeyS" })).toBe("kept left glides");
      expect(press("SELECT", "Enter")).toBe("");
      expect(press("BUTTON", "Enter")).toBe("");
      expect(press("SELECT", "r", { code: "KeyR", ctrlKey: true }), "reload").toBe("");
      expect(press("SELECT", "2", { ctrlKey: true })).toBe("map");
      expect(press("SELECT", "ArrowDown", { altKey: true }), "unfolds it").toBe("");
      expect(press("SELECT", "ArrowLeft", { altKey: true }), "the page before").toBe("kept");
      for (const key of ["e", "ArrowDown", " "]) expect(press("INPUT", key, { type: "text" }), key).toBe("");
      expect(press("INPUT", "ArrowDown", { type: "checkbox", ...arrow })).toBe("kept glides");
    }
    const slider = { type: "range" };
    for (const how of ["mouse", "Tab"] as const) {
      by(how);
      for (const key of ["e", " ", "Escape", "3"]) expect(press("INPUT", key, slider), key).toBe("map");
    }
    for (const key of ["ArrowLeft", "PageUp", "Home", "End"]) expect(press("INPUT", key, slider), key).toBe("");
    by("mouse");
    expect(press("INPUT", "ArrowDown", { ...slider, ...arrow })).toBe("kept left glides");
    expect(press("INPUT", "Home", slider)).toBe("kept left map");
    expect(press("SELECT", "ArrowDown", arrow)).toBe("kept left glides");
    expect(press("SELECT", "Home")).toBe("kept left map");
    for (const kind of ["SELECT", "BUTTON", "SUMMARY"]) expect(press(kind, " "), kind).toMatch(/left map$/);
    expect(press("INPUT", " ", { type: "checkbox" })).toBe("left map");
    by("Tab");
    expect(press("SELECT", "ArrowDown", arrow), "it can still be unfolded from here").toBe("kept glides");
    for (const kind of ["SELECT", "BUTTON", "SUMMARY"]) expect(press(kind, " "), kind).toBe("");
    expect(press("INPUT", " ", { type: "checkbox" })).toBe("");
    // The input goes to another map and back when a match is watched again: whoever came by Tab still did.
    detach();
    attachInput(new EventTarget() as unknown as HTMLCanvasElement, new Camera(), handlers);
    expect(press("BUTTON", " ")).toBe("");
  });

  it("stops the map when a menu of the browser or a list may take what goes up, and not for an order", () => {
    const { handlers } = drawing();
    const frames: (() => void)[] = [];
    vi.stubGlobal("requestAnimationFrame", (f: () => void) => frames.push(f));
    const glide = vi.fn();
    Object.assign(handlers, { glide });
    const send = (type: string, more: object = {}, tagName = "BODY") => {
      const e = Object.assign(new Event(type, { cancelable: true }), more);
      Object.defineProperty(e, "target", { value: { tagName, matches: () => false, blur: () => {} } });
      if (type === "contextmenu" && tagName === "CANVAS") e.preventDefault(); // as the map does
      window.dispatchEvent(e);
    };
    const goesOn = (then: () => void) => {
      send("keydown", { key: "d", code: "KeyD" });
      then();
      glide.mockClear();
      frames.splice(0).forEach((f) => f());
      const on = glide.mock.calls.length > 0;
      send("keyup", { key: "d", code: "KeyD" });
      frames.splice(0).forEach((f) => f());
      return on;
    };
    expect(goesOn(() => {})).toBe(true);
    expect(goesOn(() => send("contextmenu", {}, "CANVAS"))).toBe(true);
    expect(goesOn(() => send("contextmenu", {}, "BUTTON"))).toBe(false);
    expect(goesOn(() => send("pointerdown", {}, "SELECT"))).toBe(false);
    for (const key of ["Enter", "F4"]) expect(goesOn(() => send("keydown", { key, code: key }, "SELECT")), key).toBe(false);
    expect(goesOn(() => send("keydown", { key: "ArrowDown", code: "ArrowDown", altKey: true }, "SELECT"))).toBe(false);
  });

  it("keeps the browser from its own use of the keys that move the map, and lets the player find, copy, zoom and load again", () => {
    const { handlers } = drawing();
    const kept = (key: string, held: object) => {
      const e = Object.assign(new Event("keydown", { cancelable: true }), { key, code: /^[a-z]$/.test(key) ? `Key${key.toUpperCase()}` : "", ...held });
      window.dispatchEvent(e);
      return e.defaultPrevented;
    };
    for (const held of [{ ctrlKey: true }, { metaKey: true }, { altKey: true }]) {
      for (const key of ["a", "s", "d", "x", "e", "[", "]", "ArrowLeft", "ArrowUp"]) expect(kept(key, held), key).toBe(true);
      for (const key of ["r", "f", "g", "c", "v", "+", "-", "0", "F5"]) expect(kept(key, held), key).toBe(false);
    }
    expect(handlers.key).not.toHaveBeenCalled();
    const drag = new Event("dragstart", { cancelable: true });
    window.dispatchEvent(drag);
    expect(drag.defaultPrevented).toBe(true);
  });
});

describe("the left button of the mouse where no tool draws", () => {
  function picking(on = true) {
    const got: string[] = [];
    vi.stubGlobal("window", new EventTarget());
    vi.stubGlobal("requestAnimationFrame", vi.fn(() => 1));
    const canvas = Object.assign(new EventTarget(), {
      style: { cursor: "" }, setPointerCapture: vi.fn(), releasePointerCapture: vi.fn(), getBoundingClientRect: () => ({ left: 10, top: 20 }),
    });
    const camera = new Camera();
    const at = ({ x, y }: { x: number; y: number }) => `${x},${y}`;
    attachInput(canvas as unknown as HTMLCanvasElement, camera, {
      moved: () => {}, picking: () => on,
      press: (p) => got.push(`press ${at(p)}`), click: (p, add) => got.push(`click ${at(p)} ${add}`), rightClick: () => got.push("order"),
      pickStart: () => got.push("start"), pickMove: (p) => got.push(`move ${at(p)}`),
      pickEnd: (p, add) => got.push(`end ${at(p)} ${add}`), pickCancel: () => got.push("cancel"), hover: (p) => p && got.push(`hover ${at(p)}`),
    });
    const send = (type: string, x: number, more: object = {}) => canvas.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), {
      pointerId: 1, pointerType: "mouse", clientX: x, clientY: 30, button: 0, buttons: 1, shiftKey: false, ctrlKey: false, metaKey: false, ...more,
    }));
    return { got, send, camera };
  }

  it("starts once the pointer is off that spot, and does not pan", () => {
    const { got, send, camera } = picking();
    send("pointerdown", 20);
    send("pointermove", 23);
    expect(got).toEqual(["press 10,10"]);
    send("pointermove", 24);
    send("pointermove", 60);
    send("pointerup", 70, { buttons: 0 });
    expect(got).toEqual(["press 10,10", "start", "move 14,10", "move 50,10", "end 60,10 false"]);
    expect(camera.x).toBe(0);
  });

  it("adds with Shift, Ctrl or Cmd down at either end", () => {
    for (const key of ["shiftKey", "ctrlKey", "metaKey"]) {
      for (const end of ["pointerdown", "pointerup"]) {
        const { got, send } = picking();
        send("pointerdown", 20, end === "pointerdown" ? { [key]: true } : {});
        send("pointermove", 60);
        send("pointerup", 60, { buttons: 0, ...(end === "pointerup" && { [key]: true }) });
        expect(got.at(-1), `${key} ${end}`).toBe("end 50,10 true");
      }
    }
  });

  it("is dropped when the browser takes the pointer, or the button went up unseen", () => {
    const { got, send } = picking();
    send("pointerdown", 20);
    send("pointermove", 60);
    send("pointercancel", 60);
    expect(got.at(-1)).toBe("cancel");
    send("pointerdown", 20);
    send("pointermove", 60);
    send("pointermove", 70, { buttons: 0 });
    expect(got.slice(-2), "and the pointer points again").toEqual(["cancel", "hover 60,10"]);
    // The next press counts, whether the pointer was seen before it or not.
    for (const seen of [true, false]) {
      send("pointerdown", 20);
      send("pointermove", 60);
      if (seen) send("pointermove", 70, { buttons: 0 });
      send("pointerdown", 30);
      expect(got.at(seen ? -3 : -2)).toBe("cancel");
      send("pointerup", 30, { buttons: 0 });
      expect(got.at(-1)).toBe("click 20,10 false");
    }
  });

  it("lets go of the map and of a stroke too when the button went up unseen", () => {
    const { got, send, camera } = picking();
    send("pointerdown", 20, { button: 1, buttons: 4 });
    send("pointermove", 60, { buttons: 4 });
    expect(camera.x).toBe(-40);
    send("pointermove", 90, { buttons: 0 });
    expect(camera.x).toBe(-40);
    expect(got).toEqual(["hover 80,10"]);

    const { pointer, handlers } = drawing();
    const mouse = { pointerType: "mouse" };
    pointer("pointerdown", 1, 20, 0, { ...mouse, buttons: 1 });
    pointer("pointermove", 1, 40, 0, { ...mouse, buttons: 1 });
    pointer("pointermove", 1, 60, 0, { ...mouse, buttons: 0 });
    expect(handlers.strokeMove).toHaveBeenCalledOnce();
    expect(handlers.strokeCancel).toHaveBeenCalledOnce();
  });

  it("ends a stroke, a click and a drag of the map when it goes up before another button", () => {
    for (const other of [2, 4]) {
      const { pointer, handlers } = drawing();
      const mouse = { pointerType: "mouse" };
      pointer("pointerdown", 1, 20, 0, { ...mouse, buttons: 1 });
      pointer("pointermove", 1, 40, 0, { ...mouse, buttons: 1 });
      pointer("pointermove", 1, 40, 2, { ...mouse, buttons: 1 | other });
      pointer("pointermove", 1, 60, 0, { ...mouse, buttons: other });
      pointer("pointerup", 1, 60, 2, { ...mouse, buttons: 0 });
      expect(handlers.strokeEnd).toHaveBeenCalledExactlyOnceWith({ x: 50, y: 10 });
      expect(handlers.strokeCancel).not.toHaveBeenCalled();
    }
    const { got, send, camera } = picking();
    send("pointerdown", 20);
    send("pointermove", 20, { buttons: 3 });
    send("pointermove", 20, { buttons: 2 });
    send("pointerup", 20, { buttons: 0 });
    expect(got.filter((g) => g.startsWith("click"))).toEqual(["click 10,10 false"]);
    send("pointerdown", 20, { button: 1, buttons: 4 });
    send("pointermove", 60, { buttons: 4 });
    send("pointermove", 60, { buttons: 2 });
    send("pointermove", 90, { buttons: 2 });
    expect(camera.x).toBe(-40);
  });

  it("is dropped by the right button, which gives no order then, whenever the menu comes", () => {
    for (const late of [false, true]) {
      const { got, send } = picking();
      send("pointerdown", 20);
      send("pointermove", 60);
      send("pointermove", 60, { button: 2, buttons: 3 });
      expect(got.at(-1)).toBe("cancel");
      if (!late) send("contextmenu", 60, { button: 2 });
      send("pointermove", 60, { buttons: 2 });
      send("pointerup", 60, { button: 2, buttons: 0 });
      if (late) send("contextmenu", 60, { button: 2 });
      expect(got).not.toContain("order");
      // The next one is an order again.
      send("pointerdown", 60, { button: 2, buttons: 2 });
      send("contextmenu", 60, { button: 2 });
      expect(got.at(-1)).toBe("order");
    }
  });

  it("pans with a finger or a pen, and where a tool takes a click", () => {
    for (const [on, pointerType] of [[true, "touch"], [true, "pen"], [false, "mouse"]] as const) {
      const { got, send, camera } = picking(on);
      send("pointerdown", 20, { pointerType });
      send("pointermove", 60, { pointerType });
      send("pointerup", 60, { pointerType, buttons: 0 });
      expect(got, pointerType).toEqual(["press 10,10"]);
      expect(camera.x).toBe(-40);
    }
  });
});
