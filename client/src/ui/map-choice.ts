// Which map a match is played on, as a row of buttons: in the lobby, and where one who opens a match picks a nation.

import type { MapInfo } from "../menu";
import { S } from "../strings";
import { el } from "./dom";

export class MapChoice {
  readonly root: HTMLFieldSetElement;
  private readonly choices: HTMLElement;

  constructor(parent: HTMLElement, pick: (scenario: string) => void) {
    this.root = el("fieldset", "lobby-limit map-choice", parent);
    el("legend", "", this.root, S.map.title);
    this.choices = el("div", "map-choices", this.root);
    this.choices.addEventListener("click", (e) => {
      const scenario = (e.target as HTMLElement).closest<HTMLElement>("button")?.dataset.scenario;
      if (scenario !== undefined) pick(scenario);
    });
  }

  /** The buttons stay while the maps do: one may be under a press. */
  update(maps: MapInfo[], picked: string, host: boolean) {
    const key = maps.map((m) => m.scenario).join();
    if (key !== this.choices.dataset.maps) {
      this.choices.dataset.maps = key;
      this.choices.replaceChildren();
      for (const { scenario, factions } of maps) {
        const b = el("button", "", this.choices);
        b.type = "button";
        b.dataset.scenario = scenario;
        el("strong", "", b, S.maps[scenario] ?? scenario);
        el("span", "", b, S.map.hints[scenario] ?? S.map.nations(factions.length));
      }
    }
    for (const b of this.choices.children as HTMLCollectionOf<HTMLButtonElement>) {
      const chosen = b.dataset.scenario === picked;
      b.setAttribute("aria-pressed", String(chosen));
      b.classList.toggle("active", chosen);
      b.disabled = !host;
      b.title = host ? "" : S.map.hostOnly;
    }
  }
}
