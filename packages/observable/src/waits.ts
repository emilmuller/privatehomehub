import { listen, type Event, type Trigger } from "./events.ts";
import { refuseInComputed } from "./graph.ts";
import { currentRun, Wait, type Pause } from "./runs.ts";
import { milliseconds, Timer, type Stoppable, type Time } from "./time.ts";

export interface DelayOptions {
  /** Cancels the wait. It then throws, so that the code after it doesn't run. */
  signal?: AbortSignal;
}

export interface UntilOptions extends DelayOptions {
  /** Stops waiting after this time. The result is then `false`. */
  maxWait?: Time;
  /** Stops waiting when this happens or becomes true. The result is then `false`. */
  stopWhen?: Trigger;
}

/** What an event came with, or `true` if there is nothing. */
type Got<W> = W extends Event<infer T> ? ([T] extends [void] ? true : T) : true;

function wait<T>(
  name: string, signal: AbortSignal | undefined, pause: Pause, begin: (done: (value: T) => void, parts: Stoppable[]) => void,
): Promise<T> {
  refuseInComputed(name);
  const run = currentRun();
  return new Wait<T>((resolve, reject) => {
    const parts: Stoppable[] = [];
    let isOver = false;
    const stop = () => {
      isOver = true;
      for (const part of parts) part.stop();
    };
    const cancel = (reason: unknown) => {
      if (isOver) return;
      stop();
      reject(reason);
    };
    if (signal?.aborted) return cancel(signal.reason);
    const owed = run?.takeOwed();
    if (owed) return cancel(owed);
    try {
      begin((value) => {
        if (isOver) return;
        stop();
        resolve(value);
      }, parts);
    } catch (error) {
      return cancel(error);
    }
    // What it waits for was there already, before all the parts were.
    if (isOver) return stop();
    if (run) {
      run.addWait(cancel, pause);
      parts.push({ stop: () => run.removeWait(cancel) });
    }
    if (signal) {
      const abort = () => cancel(signal.reason);
      signal.addEventListener("abort", abort);
      parts.push({ stop: () => signal.removeEventListener("abort", abort) });
    }
  }).belongsTo(run);
}

/**
 * Waits until an event happens or a condition is true:
 *
 *     await untilAsync(washer.isDone);
 *     const isWet = await untilAsync(soil.isWet, { maxWait: "30 min" });
 *
 * A condition that is true already doesn't wait. In `whenever` and `once` the wait is cancelled together with the run.
 */
export function untilAsync<W extends Trigger>(what: W): Promise<Got<W>>;
export function untilAsync<W extends Trigger>(what: W, options: { signal?: AbortSignal; maxWait?: never; stopWhen?: never }): Promise<Got<W>>;
export function untilAsync<W extends Trigger>(what: W, options: UntilOptions): Promise<Got<W> | false>;
export function untilAsync(what: Trigger, { signal, maxWait, stopWhen }: UntilOptions = {}): Promise<unknown> {
  const ms = maxWait && milliseconds(maxWait);
  const pause = ms === undefined ? { what } : { what, endsAt: Date.now() + ms };
  return wait<unknown>("untilAsync", signal, pause, (done, parts) => {
    parts.push(listen(what, { hear: (payload) => done(payload.length ? payload[0] : true) }));
    if (stopWhen) parts.push(listen(stopWhen, { hear: () => done(false) }));
    if (ms !== undefined) parts.push(new Timer(ms, () => done(false)));
  });
}

/** Waits this long: `await delayAsync("5 min")`. */
export function delayAsync(time: Time, { signal }: DelayOptions = {}): Promise<void> {
  const ms = milliseconds(time);
  return wait<void>("delayAsync", signal, { endsAt: Date.now() + ms }, (done, parts) => parts.push(new Timer(ms, done)));
}
