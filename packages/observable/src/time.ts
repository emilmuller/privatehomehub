/** A length of time, such as `"30 s"`, `"5 min"` or `"2 h"`. */
export type Time = `${number} ${"ms" | "s" | "min" | "h" | "day" | "days"}`;

const UNITS: Record<string, number> = { ms: 1, s: 1000, min: 60_000, h: 3_600_000, day: 86_400_000, days: 86_400_000 };

/** The longest time that a timer of JavaScript can take. */
const LONGEST = 2 ** 31 - 1;

export function milliseconds(time: Time): number {
  const [, amount, unit] = /^(\d+(?:\.\d+)?) (ms|s|min|h|days?)$/.exec(time) ?? [];
  if (!unit) throw new TypeError(`${JSON.stringify(time)} isn't a time. Write it like "30 s", "5 min", "2 h" or "1 day".`);
  return Number(amount) * UNITS[unit]!;
}

/** Something that goes on until it is stopped. */
export interface Stoppable {
  stop(): void;
}

/** Runs something later, also after more than the 24 days that `setTimeout` can wait. */
export class Timer implements Stoppable {
  readonly #run: () => void;
  #timer: ReturnType<typeof setTimeout> | undefined = undefined;

  constructor(ms: number, run: () => void) {
    this.#run = run;
    this.#wait(ms);
  }

  #wait(left: number): void {
    this.#timer = left > LONGEST ? setTimeout(() => this.#wait(left - LONGEST), LONGEST) : setTimeout(this.#run, left);
  }

  stop(): void {
    clearTimeout(this.#timer);
  }
}
