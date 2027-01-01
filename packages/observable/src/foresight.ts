import { Alarm } from "./alarm.ts";
import { Failure, foresee, now, unknown, type Value } from "./graph.ts";
import { same } from "./same.ts";

/** What a value will be from a moment on. */
export interface Ahead<T> {
  /** As in `Date.now()`. */
  readonly at: number;
  readonly value: T;
}

/** So many moments are looked at, which is enough for a day of everything but a clock that shows the seconds. */
const MOST = 500;

/** Each change of a value in this time, if nothing happens but that the time goes on, or only the first `most` of them. */
export function changesOf(value: Value, within: number, most = Infinity): () => readonly Ahead<unknown>[] {
  const alarm = new Alarm();
  return () => {
    const found: Ahead<unknown>[] = [];
    const begin = now();
    const first = foresee(begin, begin + within, MOST, value, (content, at) => {
      if (content === unknown || content instanceof Failure) return false;
      if (!found.length || !same(found.at(-1)!.value, content)) found.push({ at, value: content });
      return found.length > most;
    });
    // What is ahead stays the same until the first of it is there, and by then something later may have come closer.
    alarm.hasCome(Math.min(first, begin + within / 4));
    return found.filter(({ at }) => at > begin);
  };
}
