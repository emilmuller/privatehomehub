import { onErrors, report } from "./errors.ts";
import type { Reaction } from "./reactions.ts";
import { currentRun, DISPOSE, type RunContext, type Scope } from "./runs.ts";

/** Something that a reaction did, for an app that shows what is happening. */
export interface Activity {
  readonly what: "created" | "started" | "skipped" | "finished" | "failed" | "cancelled";
  readonly reaction: Reaction;
  /** The same object from `started` on, to tell runs apart that go on at the same time. */
  readonly run?: RunContext;
  readonly error?: unknown;
}

const onActivities = new Set<(activity: Activity) => void>();

function subscribe<T>(all: Set<(what: T) => void>, listener: (what: T) => void): Scope {
  const outer = currentRun();
  const own = (what: T) => listener(what);
  const cancel = () => {
    all.delete(own);
    outer?.remove(subscription);
  };
  const subscription = { cancel, [DISPOSE]: cancel } as Scope;
  if (!outer?.isCancelled) {
    all.add(own);
    outer?.add(subscription);
  }
  return subscription;
}

/** Calls the function for everything that `whenever` and `once` do from now on, and for each new one. */
export const onActivity = (listener: (activity: Activity) => void): Scope => subscribe(onActivities, listener);

/**
 * Calls the function for errors that no code can catch, such as one in a function that ran because something changed. As
 * long as somebody does this, they don't go to the console.
 */
export const onError = (listener: (error: unknown) => void): Scope => subscribe(onErrors, listener);

export function note(what: Activity["what"], reaction: Reaction, run?: RunContext, error?: unknown): void {
  if (!onActivities.size) return;
  const activity = { what, reaction, ...(run && { run }), ...(error !== undefined && { error }) };
  for (const listener of [...onActivities]) {
    try {
      listener(activity);
    } catch (problem) {
      report(problem);
    }
  }
}
