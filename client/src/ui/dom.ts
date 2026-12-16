// Small DOM helpers shared by the screens.

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls?: string,
  parent?: HTMLElement,
  text?: string,
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  parent?.appendChild(e);
  return e;
}

/** A coloured dot for a faction. */
export function swatch(color: string, parent?: HTMLElement): HTMLSpanElement {
  const s = el("span", "swatch", parent);
  s.style.background = color;
  return s;
}

/** A number of products as the screen shows it: whole, with separators. */
export const whole = (n: number) => Math.floor(n + 1e-6).toLocaleString("ko-KR");
