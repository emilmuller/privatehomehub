import {
  once as runOnce, whenever as run, type Event, type OnceOptions, type Reaction, type Trigger, type WheneverOptions,
} from "../../observable/src/index.ts";
import type { Action } from "../../observable/src/reactions.ts";

/** An event says what it is, such as “Front door opened”. A condition doesn't, so it needs a `label` for people to read. */
type Named<W, O> = W extends Event<any> ? [options?: O] : [options: O & { label: string }];

/**
 * Runs the function each time that an event happens or a condition becomes true. A condition needs a label, which people
 * read in the app:
 *
 *     whenever(door.opened, () => light.turnOn());
 *     whenever(() => outside.temperature() < celsius(-10), () => tell("everyone", "It's very cold"), { label: "Very cold" });
 *
 * If the condition is true already, the function runs right away. `isCold.becameTrue` is an event and only happens later.
 */
export function whenever<W extends Trigger>(what: W, action: Action<W>, ...[options]: Named<W, WheneverOptions>): Reaction {
  return run(what, action, options);
}

/** Like `whenever`, but only a single time. */
export function once<W extends Trigger>(what: W, action: Action<W>, ...[options]: Named<W, OnceOptions>): Reaction {
  return runOnce(what, action, options);
}
