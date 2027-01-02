// The time of day at home, and the sun.

import { computed, observable, untracked, type Event } from "../../observable/src/index.ts";
import { Alarm, Happening, now, settle, Timer, valueOf, ValueWatcher, type Listener, type Past, type Stoppable } from "../../observable/src/inside.ts";
import { host } from "./host.ts";

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;
/** What was missed because the hub restarted still happens, but not any later: that was meant for another time. */
const LATE = 10 * MINUTE;
/** After a start, devices need a moment until they answer. */
const SETTLES = MINUTE / 2;

/** A time of day, such as `"07:00"` or `"22:30"`. */
export type TimeOfDay = `${number}:${number}`;
export type Weekday = "Monday" | "Tuesday" | "Wednesday" | "Thursday" | "Friday" | "Saturday" | "Sunday";
const WEEKDAYS: readonly Weekday[] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/** In milliseconds after midnight. */
export function sinceMidnight(time: string): number {
  const [, hours, minutes] = /^(\d\d?):(\d\d)$/.exec(time) ?? [];
  if (!minutes || Number(hours) > 23 || Number(minutes) > 59) throw new TypeError(`${JSON.stringify(time)} isn't a time of day. Write it like "07:00" or "22:30".`);
  return (Number(hours) * 60 + Number(minutes)) * MINUTE;
}

/** What the clocks at home show, as if they were in Greenwich. So the functions of `Date` that begin with `getUTC` say it. */
const shownAt = (at: number): number => at + host().offset(at) * MINUTE;

/** When clocks at home will show this. An hour that is left out in spring counts as the one after it. */
function whenShown(shown: number): number {
  const guess = shown - host().offset(shown) * MINUTE;
  return shown - host().offset(guess) * MINUTE;
}

const midnight = (shown: number): number => Math.floor(shown / DAY) * DAY;

/** The next time that the clocks at home show this time of day. */
export function next(time: number, after: number): number {
  const today = midnight(shownAt(after));
  for (let day = 0; ; day++) {
    const found = whenShown(today + day * DAY + time);
    if (found > after) return found;
  }
}

/** The last time that the clocks at home showed this time of day, in milliseconds after midnight. Now counts. */
export function last(time: number, until: number): number {
  const today = midnight(shownAt(until));
  for (let day = 0; ; day--) {
    const found = whenShown(today + day * DAY + time);
    if (found <= until) return found;
  }
}

/** The next time that the clocks at home show this. */
export const nextTime = (time: TimeOfDay): number => next(sinceMidnight(time), Date.now());

/** Something that happens at moments that can be worked out. */
class Moments extends Happening {
  readonly kind = "every";
  readonly from = [];
  readonly #next: (after: number) => number | undefined;
  readonly #isAboutPlace: boolean;

  constructor(label: string, next: (after: number) => number | undefined, isAboutPlace = false) {
    super(label);
    this.#next = next;
    this.#isAboutPlace = isAboutPlace;
  }

  override nextAt(): number | undefined {
    return this.#next(Date.now());
  }

  listen(listener: Listener, past?: Past): Stoppable {
    let timer: Timer | undefined;
    let isOver = false;
    const start = Date.now();
    const plan = (after: number) => {
      timer?.stop();
      const at = this.#next(after);
      const wait = at !== undefined && at <= start ? SETTLES : (at ?? after + DAY) - Date.now();
      // Where the sun doesn't rise for weeks, it's worth looking again tomorrow.
      timer = new Timer(wait, () => {
        const until = Math.max(Date.now(), at ?? 0);
        plan(until);
        if (isOver || at === undefined) return;
        past?.note(until);
        listener.hear([]);
        settle();
      });
    };
    if (past && past.until === undefined) past.note(start);
    plan(Math.min(start, Math.max(past?.until ?? start, start - LATE)));
    // The sun is up at another time where somebody has moved to.
    const moved = this.#isAboutPlace ? placeChanged(() => plan(Date.now())) : undefined;
    return {
      stop() {
        isOver = true;
        timer?.stop();
        moved?.stop();
        past?.note(undefined);
      },
    };
  }
}

export interface AtOptions {
  /** Only on these days: `at("07:00", { on: ["Saturday", "Sunday"] })`. */
  on?: readonly Weekday[];
}

/** Happens every day at this time: `whenever(at("07:00"), …)`. */
export function at(time: TimeOfDay, { on }: AtOptions = {}): Event {
  const ms = sinceMidnight(time);
  const isWanted = (moment: number) => !on || on.includes(WEEKDAYS[new Date(shownAt(moment)).getUTCDay()]!);
  if (on && !on.length) throw new TypeError("This needs at least one day.");
  const find = (after: number) => {
    let found = next(ms, after);
    while (!isWanted(found)) found = next(ms, found);
    return found;
  };
  const isDaily = !on || WEEKDAYS.every((day) => on.includes(day));
  return new Moments(isDaily ? `Every day at ${time}` : `${time}, ${inWords(on)}`, find) as never;
}

/** Days of the week in a few words, such as `Monday to Friday, Sunday`. */
function inWords(days: readonly Weekday[]): string {
  const runs: Weekday[][] = [];
  let run: Weekday[] | undefined;
  for (const day of [...WEEKDAYS.slice(1), WEEKDAYS[0]!]) {
    if (!days.includes(day)) run = undefined;
    else if (run) run.push(day);
    else runs.push((run = [day]));
  }
  return runs.flatMap((run) => (run.length > 2 ? [`${run[0]} to ${run.at(-1)}`] : run)).join(", ");
}

/** One value for each time span that people ask for. */
const spans = new Map<string, () => boolean>();

export const time = {
  /**
   * Whether it's between these two times of day at home, also over midnight:
   *
   *     const isNight = computed(() => time.isBetween("23:00", "06:00"));
   */
  isBetween(from: TimeOfDay, to: TimeOfDay): boolean {
    const key = `${from} ${to}`;
    let found = spans.get(key);
    if (!found) {
      const [begins, ends] = [sinceMidnight(from), sinceMidnight(to)];
      const alarm = new Alarm();
      found = computed(() => {
        const at = now();
        const [begin, end] = [next(begins, at), next(ends, at)];
        alarm.hasCome(Math.min(begin, end));
        return end < begin;
      }, { label: `Between ${from} and ${to}` });
      spans.set(key, found);
    }
    return found();
  },

  /** The day of the week at home. */
  weekday(): Weekday {
    return today();
  },

  isWeekend(): boolean {
    return ["Saturday", "Sunday"].includes(today());
  },
};

const dayAlarm = new Alarm();
const today = computed(() => {
  const at = now();
  dayAlarm.hasCome(next(0, at));
  return WEEKDAYS[new Date(shownAt(at)).getUTCDay()]!;
}, { label: "Day of the week" });

/** Where the home is, if that is known. The host sets it. */
export const place = observable<{ latitude: number; longitude: number } | undefined>(undefined);

class PlaceWatcher extends ValueWatcher {
  readonly #moved: () => void;

  constructor(moved: () => void) {
    super(valueOf(place)!);
    this.#moved = moved;
  }

  see(): void {
    this.#moved();
  }
}
const placeChanged = (moved: () => void): Stoppable => new PlaceWatcher(moved);

const RADIANS = Math.PI / 180;

/** How many degrees the middle of the sun is over the horizon. Right to a tenth of a degree, which is half a minute. */
export function heightOfSun(at: number, latitude: number, longitude: number): number {
  const days = at / DAY + 2_440_587.5 - 2_451_545;
  const anomaly = (357.529 + 0.98560028 * days) * RADIANS;
  const mean = 280.459 + 0.98564736 * days;
  const along = (mean + 1.915 * Math.sin(anomaly) + 0.02 * Math.sin(2 * anomaly)) * RADIANS;
  const tilt = (23.439 - 0.00000036 * days) * RADIANS;
  const ascension = Math.atan2(Math.cos(tilt) * Math.sin(along), Math.cos(along));
  const declination = Math.asin(Math.sin(tilt) * Math.sin(along));
  const sidereal = (280.46061837 + 360.98564736629 * days + longitude) * RADIANS;
  const hour = sidereal - ascension;
  const wide = latitude * RADIANS;
  return Math.asin(Math.sin(wide) * Math.sin(declination) + Math.cos(wide) * Math.cos(declination) * Math.cos(hour)) / RADIANS;
}

/** When the upper edge of the sun is at the horizon, because the air bends its light and it isn't a point. */
const HORIZON = -0.833;
const STEP = 5 * MINUTE;

/** When the sun passes this height next, going up or down. Undefined if it doesn't within a day. */
function passes(height: number, after: number, isRising?: boolean): number | undefined {
  const home = untracked(place);
  if (!home) return undefined;
  const isOver = (at: number) => heightOfSun(at, home.latitude, home.longitude) > height;
  let was = isOver(after);
  for (let from = after; from < after + DAY + STEP; from += STEP) {
    const is = isOver(from + STEP);
    if (is === was) continue;
    was = is;
    if (isRising !== undefined && isRising !== is) continue;
    let [before, behind] = [from, from + STEP];
    while (behind - before > 1000) {
      const middle = (before + behind) / 2;
      if (isOver(middle) === is) behind = middle;
      else before = middle;
    }
    return Math.ceil(behind);
  }
  return undefined;
}

const heights = new Map<number, () => boolean>();

function isOver(height: number): boolean {
  let found = heights.get(height);
  if (!found) {
    const alarm = new Alarm();
    found = computed(() => {
      const home = place();
      if (!home) throw new Error("The hub doesn't know where the home is. Set the address in the settings first.");
      const at = now();
      alarm.hasCome(passes(height, at) ?? at + DAY);
      return heightOfSun(at, home.latitude, home.longitude) > height;
    }, { label: height === HORIZON ? "The sun is up" : `The sun is above ${height}°` });
    heights.set(height, found);
  }
  return found();
}

/** The sun at home. */
export const sun = {
  isUp: (): boolean => isOver(HORIZON),
  isDown: (): boolean => !isOver(HORIZON),
  /** Whether it's lower than this many degrees. At -6 it's too dark outside to read, and at 0 it has just set. */
  isBelow: (degrees: number): boolean => !isOver(degrees),
  /** Happens each morning when it comes up. */
  rises: new Moments("Sunrise", (after) => passes(HORIZON, after, true), true) as unknown as Event,
  /** Happens each evening when it goes down. */
  sets: new Moments("Sunset", (after) => passes(HORIZON, after, false), true) as unknown as Event,
};
