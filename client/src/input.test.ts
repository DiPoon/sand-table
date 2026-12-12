import { afterEach, describe, expect, it, vi } from "vitest";
import { Camera } from "./geometry";
import { attachInput } from "./input";

// Node's EventTarget is enough to exercise pointer capture, cancellation and
// event routing without a browser or the canvas renderer.
function drawing() {
  vi.stubGlobal("window", new EventTarget());
  const canvas = Object.assign(new EventTarget(), {
    style: { cursor: "" },
    setPointerCapture: vi.fn(),
    releasePointerCapture: vi.fn(),
    getBoundingClientRect: () => ({ left: 10, top: 20 }),
  });
  const handlers = {
    drawing: () => true,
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
  function pointer(type: string, pointerId: number, x: number, button = 0) {
    return canvas.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), {
      pointerId, clientX: x, clientY: 30, button, shiftKey: false,
    }));
  }
  return { camera, pointer, handlers, detach };
}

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
    expect(handlers.rightClick).toHaveBeenCalledExactlyOnceWith({ x: 30, y: 10 });
    detach();
    pointer("pointerdown", 1, 20);
    expect(handlers.strokeStart).not.toHaveBeenCalled();
  });
});
