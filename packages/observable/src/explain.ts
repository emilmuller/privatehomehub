import { Alarm } from "./alarm.ts";
import { Happening, type Event } from "./events.ts";
import { Derived, Failure, look, Value, valueOf, Watcher } from "./graph.ts";
import { OwnReaction, type Reaction } from "./reactions.ts";
import type { Readable } from "./values.ts";

/** Why something is as it is. Everything in it is what it was at this moment. */
export interface Explanation {
  readonly kind: "observable" | "computed" | "event" | "changed" | "became true" | "where" | "any of" | "every" | "reaction";
  readonly label: string | undefined;
  /** What was explained, to compare it or to follow it live. */
  readonly of: unknown;
  /** For an observable and a computed. It is `unknown` while nobody knows it. */
  readonly value?: unknown;
  /** For a computed whose function failed. */
  readonly error?: unknown;
  /** When the value has changed last, or when a reaction has started what it is doing. */
  readonly since?: Date;
  /** When the value may change just because of the time, such as that of `hasBeenTrueFor("5 min")`, or when an event happens. */
  readonly changesAt?: Date;
  /** For a reaction. */
  readonly state?: Reaction["state"];
  /** Where the functions of a reaction are waiting. */
  readonly waitingFor?: readonly Waiting[];
  /** What it comes from. */
  readonly because: readonly Explanation[];
}

/** An `untilAsync` or `delayAsync` in the middle of a function. */
export interface Waiting {
  /** Not there for a `delayAsync`. */
  readonly what?: Explanation;
  /** When it goes on in any case. */
  readonly endsAt?: Date;
}

/**
 * Says what something comes from, down to the values that your code sets. An app can show it as a picture:
 *
 *     explain(light).because   // [{ label: "It's dark", value: true, since: …, because: […] }, …]
 */
export function explain(what: Readable<any> | Event<any> | Reaction): Explanation {
  const known = new Map<unknown, Explanation>();
  const watchers: Watcher[] = [];
  try {
    return describe(what);
  } finally {
    for (const watcher of watchers) watcher.stop();
  }

  function describe(thing: unknown): Explanation {
    const value = thing instanceof Value ? thing : valueOf(thing);
    const key = value ?? thing;
    let found = known.get(key);
    if (!found) known.set(key, (found = value ? ofValue(value) : ofOther(thing)));
    return found;
  }

  function ofValue(value: Value): Explanation {
    // Only a value that is watched knows what it has read.
    const watcher = new Watcher();
    watchers.push(watcher);
    watcher.track(() => look(value));
    const because: Explanation[] = [];
    let changesAt = Infinity;
    for (let link = value.deps; link; link = link.nextDep) {
      if (link.dep instanceof Alarm) changesAt = Math.min(changesAt, link.dep.at);
      else because.push(describe(link.dep));
    }
    const { label, content } = value;
    return {
      kind: value instanceof Derived ? "computed" : "observable",
      label,
      of: value.accessor,
      ...(content instanceof Failure ? { error: content.error } : { value: content }),
      since: new Date(value.changedAt),
      ...(changesAt < Infinity && { changesAt: new Date(changesAt) }),
      because,
    };
  }

  function ofOther(thing: unknown): Explanation {
    if (thing instanceof Happening) {
      const { kind, label, from } = thing;
      const next = thing.nextAt();
      return { kind, label, of: thing, ...(next !== undefined && { changesAt: new Date(next) }), because: from.map(describe) };
    }
    if (thing instanceof OwnReaction) {
      const { label, state, trigger } = thing;
      const runs = [...thing.runs];
      const waitingFor = runs.flatMap((run) => [...run.pauses]).map(({ what, endsAt }): Waiting => ({
        ...(what && { what: describe(what) }),
        ...(endsAt !== undefined && { endsAt: new Date(endsAt) }),
      }));
      return {
        kind: "reaction", label, of: thing, state,
        ...(runs.length && { since: new Date(runs[0]!.startedAt), waitingFor }),
        because: [describe(trigger)],
      };
    }
    throw new TypeError("Only an observable, a computed, an event or what whenever and once return can be explained.");
  }
}
