// Who leads what in a nation that several lead together (docs/party-plan.md): the table the server sends to them, and to nobody
// else. Without it everything is the player's own. Knows the numbers, not the store.

import type { Charges, HandedOver, Handed as HandedView } from "./gen/sandtable/v1/sandtable_pb";

/** One who leads the nation, or did: their place stays theirs while they are away. */
export interface Partner {
  /** From 1, the same for as long as the match. */
  seat: number;
  name: string;
  present: boolean;
}

/** A corps by its number and the tick it was founded in: a later one can have the number. */
export interface CorpsRef {
  id: number;
  founded: number;
}

/** What goes from one to another. */
export interface Handed {
  corps: CorpsRef[];
  /** In no corps, warships too. */
  divisions: number[];
  /** Building, raising and supply. */
  works: boolean;
}

/** What somebody gave, or took. */
export interface HandOver {
  /** Seats. */
  by: number;
  from: number;
  to: number;
  what: Handed;
  /** It happened while this player was away. */
  away: boolean;
}

/** So many fleets, and field armies, one can have. Those of the others come under numbers above it, as many for each seat (crates/proto/src/staff.rs). */
export const EACH = 9;
/** The number of the first field army. */
const FIRST_FIELD = 2 ** 30;

const handedFrom = (w?: HandedView): Handed => ({
  corps: (w?.corps ?? []).map(({ armyId, founded }) => ({ id: armyId, founded: Number(founded) })),
  divisions: [...(w?.divisions ?? [])],
  works: !!w?.works,
});

export const handOverFrom = ({ by, from, to, what, away }: HandedOver): HandOver => ({ by, from, to, what: handedFrom(what), away });

export class Charge {
  readonly seats: readonly Partner[];
  /** Who leads the nation, as the first who came or by word of that one. They may be away. */
  readonly commander: number;
  /** Who was named to deal things out, 0 for nobody. */
  readonly personnel: number;
  /** Who can surrender now, and who deals out what the others have and lets others in. */
  readonly actingCommander: number;
  readonly actingPersonnel: number;
  /** Who builds, raises and supplies. */
  readonly works: number;
  private readonly corps: ReadonlyMap<number, { founded: number; seat: number }>;
  private readonly divisions: ReadonlyMap<number, number>;

  constructor(c: Charges, /** The seat of the player. */ readonly me: number) {
    this.seats = c.seats.map(({ seat, name, present }) => ({ seat, name, present }));
    this.commander = c.commander;
    this.personnel = c.personnel;
    this.actingCommander = c.actingCommander;
    this.actingPersonnel = c.actingPersonnel;
    this.works = c.works;
    this.corps = new Map(c.corps.flatMap(({ corps, seat }) => (corps ? [[corps.armyId, { founded: Number(corps.founded), seat }]] : [])));
    this.divisions = new Map(c.divisions.map(({ divisionId, seat }) => [divisionId, seat]));
  }

  /** Who was named to deal things out, and is not the commander: 0 for nobody. */
  get officer(): number {
    return this.personnel === this.commander ? 0 : this.personnel;
  }

  partner(seat: number): Partner | undefined {
    return this.seats.find((s) => s.seat === seat);
  }

  /** The others, in the order of their seats. */
  get others(): Partner[] {
    return this.seats.filter((s) => s.seat !== this.me);
  }

  /** The seat of who leads a corps or a field army. One that is not in the table yet is the player's. */
  ofArmy({ id, founded, field }: CorpsRef & { field: boolean }): number {
    if (field) return ownerOf(id - FIRST_FIELD) || this.me;
    const at = this.corps.get(id);
    return at?.founded === founded ? at.seat : this.me;
  }

  /** The seat of who leads a division: written down by itself, or with its corps, or else with what is made. */
  ofDivision(id: number, corps: CorpsRef | undefined): number {
    return this.divisions.get(id) ?? (corps ? this.ofArmy({ ...corps, field: false }) : this.works);
  }

  /** The seat of who has a fleet. */
  ofFleet(number: number): number {
    return ownerOf(number - 1) || this.me;
  }

  /** All that one has. */
  allOf(seat: number): Handed {
    return {
      corps: [...this.corps].flatMap(([id, at]) => (at.seat === seat ? [{ id, founded: at.founded }] : [])),
      divisions: [...this.divisions].flatMap(([id, at]) => (at === seat ? [id] : [])),
      works: this.works === seat,
    };
  }
}

/** Of those counted from 0 that are numbered for each seat. 0 for the player. */
const ownerOf = (nth: number) => Math.floor(nth / EACH);

/** The number of a fleet as the one who has it knows it. */
export const fleetName = (number: number) => ((number - 1) % EACH) + 1;

export const isNothing = ({ corps, divisions, works }: Handed) => !corps.length && !divisions.length && !works;
