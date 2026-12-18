// Small pictures that the map shows again and again: names, the faces of counters. Each is drawn
// once and then copied, which takes a fraction of the time of its text, outline or shadow.

/** How many are kept. At another zoom most are of no use any more. */
const KEPT = 1500;

interface Stamp {
  canvas: HTMLCanvasElement;
  c: CanvasRenderingContext2D;
  w: number;
  h: number;
}

export class Stamps {
  private readonly known = new Map<string, Stamp>();
  private dpr = 1;

  constructor(private readonly to: CanvasRenderingContext2D) {}

  /** Before the frame: pictures for another kind of screen are drawn again. */
  ready(dpr: number) {
    if (dpr !== this.dpr || this.known.size > KEPT) this.known.clear();
    this.dpr = dpr;
  }

  clear() {
    this.known.clear();
  }

  /**
   * Puts the picture of `key` with its middle at a point. `paint` draws it the first time, around
   * the middle of a canvas of that size.
   */
  put(key: string, x: number, y: number, w: number, h: number, paint: (c: CanvasRenderingContext2D) => void) {
    const { dpr } = this;
    let s = this.known.get(key);
    if (!s || s.c.isContextLost()) {
      const canvas = document.createElement("canvas");
      // An even number of pixels, so that the middle lies between two of them.
      canvas.width = 2 * Math.ceil((w * dpr) / 2);
      canvas.height = 2 * Math.ceil((h * dpr) / 2);
      const c = canvas.getContext("2d")!;
      c.setTransform(dpr, 0, 0, dpr, canvas.width / 2, canvas.height / 2);
      paint(c);
      this.known.set(key, (s = { canvas, c, w: canvas.width / dpr, h: canvas.height / dpr }));
    }
    // On whole pixels: between them the copy would blur.
    const left = Math.round((x - s.w / 2) * dpr) / dpr;
    const top = Math.round((y - s.h / 2) * dpr) / dpr;
    this.to.drawImage(s.canvas, left, top, s.w, s.h);
  }
}
