// When a room has to begin to get warmer or colder, so that it's as it should be in time. The hub learns from the history
// how fast that goes in each room, see `hub-house/src/learning.rs`. Until it knows, it goes by a careful assumption.

import type { Readable } from "../../observable/src/index.ts";
import { accessor, Alarm, Derived, now, readable, Source } from "../../observable/src/inside.ts";
import type { Temperature } from "./units.ts";

export type Work = "heat" | "cool";

/** How fast a room gets warmer or colder while everything in it that can works as much as it can. */
export interface Speed {
  /** °C in an hour, if it's as warm outside as inside. */
  readonly gain: number;
  /** °C in an hour that are lost for each degree of difference to outside. */
  readonly loss: number;
}

/** What the hub has learned about a room. */
export interface Learned {
  readonly heat?: Speed;
  readonly cool?: Speed;
  /** How warm it will be outside in the next hours, in °C. */
  readonly outside?: number;
}

/** Nothing is learned yet. Most rooms are faster than that. */
const CAREFUL: Speed = { gain: 1, loss: 0 };
const HOUR = 3_600_000;
/** Never earlier than this, also if a room can't get so warm. */
const MOST = 12 * HOUR;

/** So close a room gets to the temperature that it would have in the end, if it isn't enough. */
const CLOSE = 0.5;

// What cools a room works like what heats it, with the other sign.
const signOf = (work: Work): number => (work === "heat" ? 1 : -1);

/** How warm a room gets in the end if everything works as much as it can. Undefined if nobody knows. */
const endOf = (work: Work, { gain, loss }: Speed, outside: number | undefined): number | undefined =>
  outside === undefined || loss <= 0 ? undefined : outside + (signOf(work) * gain) / loss;

/** In how many hours a room gets from one temperature to the other, or as close as it can. */
export function hours(work: Work, from: number, to: number, speed: Speed, outside: number | undefined): number {
  const sign = signOf(work);
  const missing = (to - from) * sign;
  if (missing <= 0) return 0;
  const end = endOf(work, speed, outside);
  const careful = missing / CAREFUL.gain;
  if (end === undefined) return speed.gain > 0 ? missing / speed.gain : careful;
  const inHours = (to: number) => Math.log((end - from) / (end - to)) / speed.loss;
  const near = end - sign * CLOSE;
  if ((near - to) * sign >= 0) return inHours(to);
  return (near - from) * sign > 0 ? Math.max(careful, inHours(near)) : careful;
}

/** How fast a room gets warmer or colder right now, for people. */
export interface Pace {
  readonly work: Work;
  /** In °C per hour. */
  readonly perHour: number;
  /** The most that it reaches in this weather, or the least if it's cooled. Undefined if nobody knows. */
  readonly most?: number;
  /** Otherwise it's only an assumption. */
  readonly isLearned: boolean;
}

/** What a room gets ready for. */
export interface Early {
  /** When it should be as warm as this. */
  readonly at: number;
  readonly target: Temperature;
  readonly starts: number;
  readonly hasBegun: boolean;
}

interface Room {
  readonly work: () => Work | undefined;
  readonly temperature: Readable<Temperature>;
  readonly target: Readable<Temperature>;
}

/** Says whether the target is another one than it was last time, and not because that was planned: somebody has set it. */
export function setByHand(target: Readable<Temperature>): () => boolean {
  const ahead = target.ahead("24 h");
  let before: ReturnType<typeof ahead> = [];
  let last: Temperature | undefined;
  return () => {
    const [is, changes] = [target.ifUnknown(undefined), ahead()];
    const isPlanned = !is || !last || is.equals(last) || before.some(({ at, value }) => at <= now() && value.equals(is));
    [before, last] = [changes, is];
    return !isPlanned;
  };
}

/** Looks at what a room should be later, and begins in time. */
export class EarlyStart {
  readonly #learned = new Source({}, undefined);
  /** What the room gets ready for next. */
  readonly next: () => Early | undefined;
  /** Undefined while nothing is heated or cooled. */
  readonly pace: () => Pace | undefined;

  constructor({ work, temperature, target }: Room) {
    const alarm = new Alarm();
    const ahead = target.ahead("24 h");
    const learned = accessor(this.#learned, readable) as () => Learned;
    const isSet = setByHand(target);
    let begun: { readonly at: number; readonly starts: number } | undefined;
    /** Somebody has set another target by hand in the meantime, so they don't want it. */
    let refused: number | undefined;
    const next = (): Early | undefined => {
      const [does, is, wanted] = [work(), temperature.ifUnknown(undefined), target.ifUnknown(undefined)];
      const [changes, isByHand] = [ahead(), isSet()];
      if (begun && (!changes.some(({ at }) => at === begun!.at) || !does)) begun = undefined;
      if (begun && isByHand) [refused, begun] = [begun.at, undefined];
      if (!does || !is || !wanted) return undefined;
      const { [does]: speed = CAREFUL, outside } = learned();
      const sign = signOf(does);
      let first: Early | undefined;
      let wakes = Infinity;
      for (const [index, { at, value }] of changes.entries()) {
        if (at === refused || (value.celsius - wanted.celsius) * sign <= 0) continue;
        const starts = begun?.at === at ? begun.starts : at - Math.min(MOST, hours(does, is.celsius, value.celsius, speed, outside) * HOUR);
        if (starts <= now()) {
          begun ??= { at, starts };
          return { at, target: value, starts, hasBegun: true };
        }
        wakes = Math.min(wakes, starts);
        // Before a later one the room cools down, and nobody knows yet how far.
        if (!index) first = { at, target: value, starts, hasBegun: false };
      }
      if (wakes < Infinity) alarm.hasCome(wakes);
      return first;
    };
    this.next = accessor(new Derived(next, undefined, true), readable) as unknown as () => Early | undefined;
    this.pace = () => {
      const [does, is] = [work(), temperature.ifUnknown(undefined)];
      if (!does || !is) return undefined;
      const { [does]: speed = CAREFUL, outside } = learned();
      const sign = signOf(does);
      const perHour = Math.max(0, speed.gain - (outside === undefined ? 0 : speed.loss * (is.celsius - outside) * sign));
      const end = endOf(does, speed, outside);
      return { work: does, perHour, ...(end !== undefined && { most: end - sign * CLOSE }), isLearned: speed !== CAREFUL };
    };
  }

  learn(what: Learned | undefined): void {
    this.#learned.set(what ?? {});
  }
}

const all = new WeakMap<object, EarlyStart>();
const byRow = new Map<string, EarlyStart>();

export const startsEarly = (device: object, early: EarlyStart): void => void all.set(device, early);
export const earlyOf = (device: object): EarlyStart | undefined => all.get(device);

/** The hub knows a device by its row, until that is withdrawn. */
export function hasRow(device: object, row: string): () => void {
  const early = all.get(device);
  if (early) byRow.set(row, early);
  return () => void byRow.delete(row);
}

/** The hub has learned something about a room. */
export const learned = (row: string, what: Learned | null): void => byRow.get(row)?.learn(what ?? undefined);
