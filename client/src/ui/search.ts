// While a player looks for an opponent: how long it goes on, and how the match is told to one who has turned to another tab.

import type { Store } from "../store";
import { S } from "../strings";
import { el } from "./dom";
import { lasts } from "./limit";

const SHOW_MS = 250;

export class Search {
  readonly root: HTMLElement;
  private readonly what: HTMLElement;
  private readonly text: HTMLElement;
  private readonly now: HTMLButtonElement;
  /** When it is over, by the clock that never jumps. */
  private until = 0;
  /** The state that was last read: what it says counts from when it came. */
  private read: Store["status"] = null;
  private timer: ReturnType<typeof setInterval> | null = null;

  /** `start`: not to wait any longer. `leave`: to give it up. */
  constructor(parent: HTMLElement, start: () => void, leave: () => void) {
    this.root = el("div", "search", parent);
    this.root.hidden = true;
    const card = el("div", "lobby-card", this.root);
    el("h2", "", card, S.versus.looking);
    this.what = el("p", "search-what", card);
    this.text = el("p", "search-left", card);
    const row = el("div", "lobby-buttons", card);
    const stop = el("button", "", row, S.versus.stop);
    stop.type = "button";
    stop.addEventListener("click", leave);
    this.now = el("button", "primary", row, S.versus.now);
    this.now.type = "button";
    this.now.addEventListener("click", start);
  }

  /** `lost`: the connection is, for now. */
  update({ status, joined }: Store, lost: boolean) {
    const left = status?.searchLeft;
    this.now.disabled = !joined || lost; // nothing can be said of a match that is still to come
    this.root.hidden = left === undefined;
    if (left === undefined) {
      this.now.blur(); // a Space pressed next is to pause the match
      this.stop();
    } else {
      this.what.textContent = S.versus.what(S.maps[status!.scenario] ?? status!.scenario, lasts(status!.timeLimit));
      if (status !== this.read) this.until = performance.now() + left;
      if (lost) {
        this.stop();
        this.text.textContent = S.versus.lost;
      } else {
        this.timer ??= setInterval(() => this.show(), SHOW_MS);
        this.show();
      }
    }
    this.read = status;
  }

  private show() {
    const text = S.versus.left(Math.max(0, Math.ceil((this.until - performance.now()) / 1000)));
    if (this.text.textContent !== text) this.text.textContent = text;
  }

  private stop() {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
  }

  destroy() {
    this.stop();
  }
}

/** Calls a player back who is in another tab: by the title of this one, and by a sound. */
export class Call {
  private readonly title = document.title;
  private audio: AudioContext | null;
  private readonly seen = () => {
    if (!document.hidden) document.title = this.title;
  };

  /**
   * `sound`: it is made while a button is being pressed, and a sound is to come soon. The browser lets no page make a sound that
   * nobody asked for. Without it the sound is made ready at the first call, which works in most browsers once the page was pressed.
   */
  constructor(sound: boolean) {
    this.audio = sound && typeof AudioContext !== "undefined" ? new AudioContext() : null;
    document.addEventListener("visibilitychange", this.seen);
  }

  /** What it called for is over. */
  hush() {
    document.title = this.title;
  }

  /** It is about something else by now: no reason for another sound. */
  retitle(text: string) {
    if (document.title !== this.title) document.title = text;
  }

  ring(text: string) {
    if (!document.hidden) return;
    document.title = text;
    if (typeof AudioContext === "undefined") return;
    const audio = (this.audio ??= new AudioContext());
    if (audio.state === "running") this.sound(audio);
    // Where no sound is allowed this waits, perhaps for good. Late it is of no use.
    else void audio.resume().then(() => document.hidden && document.title === text && this.sound(audio), () => {});
  }

  private sound(audio: AudioContext) {
    [660, 880].forEach((pitch, i) => {
      const at = audio.currentTime + 0.18 * i;
      const tone = audio.createOscillator();
      const loud = audio.createGain();
      tone.frequency.value = pitch;
      loud.gain.setValueAtTime(0.15, at);
      loud.gain.exponentialRampToValueAtTime(0.001, at + 0.3);
      tone.connect(loud).connect(audio.destination);
      tone.start(at);
      tone.stop(at + 0.3);
    });
  }

  destroy() {
    document.removeEventListener("visibilitychange", this.seen);
    document.title = this.title;
    void this.audio?.close();
  }
}
