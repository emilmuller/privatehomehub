// What belongs together when something is cancelled. A function that reacts to something can start more: it can wait, and it
// can make reactions of its own. All of that ends together with it, so nothing stays subscribed.

import { CancelledError, isCancelled, report } from "./errors.ts";
import type { Trigger } from "./events.ts";

/** What a function that reacts gets after the value of the event. */
export interface RunContext {
  /**
   * Cancels with this run, or when the next one takes its place. For everything that takes a signal, such as
   * `fetch(address, { signal })` or `addEventListener("click", …, { signal })`.
   */
  readonly signal: AbortSignal;
}

/** Older engines don't have it yet. */
export const DISPOSE: typeof Symbol.dispose = Symbol.dispose ?? Symbol.for("Symbol.dispose");

export interface Cancellable {
  cancel(): void;
}

/** Something that a run is waiting for. */
export interface Pause {
  readonly what?: Trigger;
  /** When it goes on in any case. */
  readonly endsAt?: number;
}

/** What a run belongs to, such as a reaction. It only has to know about a run after its function while something in it goes on. */
export interface Holder {
  hold(run: Run): void;
  letGo(run: Run): void;
  /** Whether what the run starts now can go on. If not, it was cancelled or another run has taken its place. */
  keeps(run: Run): boolean;
}

/** What a wait has to do when its run is cancelled. */
type Cancel = (reason: unknown) => void;

/** A single run of a function, with everything that it starts. */
export class Run implements RunContext, Cancellable {
  readonly #holder: Holder;
  /** The run that this was started in. */
  readonly outer: Run | undefined;
  /** The one that all of this comes from in the end, such as that of the outermost scope. */
  readonly root: Run;
  /** Counts the runs of the same holder. */
  readonly number: number;
  /** For a run that is about a change. */
  before: unknown = undefined;
  startedAt = 0;
  /** Reactions and scopes that it has started. */
  #parts: Set<Cancellable> | undefined = undefined;
  #waits: Map<Cancel, Pause> | undefined = undefined;
  /** Waits that nobody has awaited yet. */
  #loose: Set<Promise<unknown>> | undefined = undefined;
  #hasEnded = false;
  /** The run was cancelled while it waited for something that the library doesn't know. The next wait throws this. */
  #owed: CancelledError | undefined = undefined;
  #reason: CancelledError | undefined = undefined;
  #controller: AbortController | undefined = undefined;
  #isSignalUsed = false;

  constructor(holder: Holder, outer: Run | undefined, number = 1) {
    this.#holder = holder;
    this.outer = outer;
    this.root = outer?.root ?? this;
    this.number = number;
  }

  get signal(): AbortSignal {
    this.#controller ??= new AbortController();
    if (this.isCancelled) this.#controller.abort(this.#reason);
    return this.#controller.signal;
  }

  /** The holder may have let go of this before it was cancelled itself, so nobody has told this about it. */
  get isCancelled(): boolean {
    if (!this.#reason && !this.#holder.keeps(this)) this.cancel();
    return this.#reason !== undefined;
  }

  get pauses(): Iterable<Pause> {
    return this.#waits?.values() ?? [];
  }

  /** Throws in the function where it waits, but only once. So what it does in `finally` can wait for something again. */
  cancel(): void {
    if (this.#reason) return;
    this.#reason = new CancelledError();
    if (this.#waits?.size) for (const cancel of [...this.#waits.keys()]) cancel(this.#reason);
    else this.#owed = this.#reason;
    this.#controller?.abort(this.#reason);
    if (this.#parts) for (const part of [...this.#parts]) part.cancel();
    this.#tellHolder();
  }

  /** What the next wait has to throw, because the run was cancelled before it. */
  takeOwed(): CancelledError | undefined {
    if (!this.isCancelled) return undefined;
    const owed = this.#owed;
    this.#owed = undefined;
    return owed;
  }

  add(part: Cancellable): void {
    (this.#parts ??= new Set()).add(part);
    if (this.#hasEnded) this.#holder.hold(this);
  }

  remove(part: Cancellable): void {
    if (this.#parts?.delete(part)) this.#tellHolder();
  }

  addWait(cancel: Cancel, pause: Pause): void {
    (this.#waits ??= new Map()).set(cancel, pause);
    if (this.#hasEnded) this.#holder.hold(this);
  }

  removeWait(cancel: Cancel): void {
    if (this.#waits?.delete(cancel)) this.#tellHolder();
  }

  addLoose(wait: Promise<unknown>): void {
    (this.#loose ??= new Set()).add(wait);
  }

  removeLoose(wait: Promise<unknown>): void {
    this.#loose?.delete(wait);
  }

  /** The function has ended. What it has started goes on, and `isSignalUsed` says whether something may still need the signal. */
  end(name: string, error: unknown, isSignalUsed: boolean): void {
    this.#hasEnded = true;
    this.#isSignalUsed = isSignalUsed && this.#controller !== undefined;
    if (error !== undefined) {
      if (!isCancelled(error)) this.#report(error);
    } else if (this.#loose?.size) {
      // The error says it already. If this is cancelled later, that isn't one more.
      for (const wait of this.#loose) wait.catch(() => {});
      this.#report(new Error(`Write await in front of untilAsync and delayAsync: ${name} has ended without waiting for it.`));
    }
    this.#loose = undefined;
    // The function may have cancelled what it belongs to.
    if (this.isCancelled) this.#owed = undefined;
    this.#tellHolder();
  }

  /** Whoever hears of it can find out which run it was. */
  #report(error: unknown): void {
    within(this, report, error);
  }

  #tellHolder(): void {
    if (!this.#hasEnded) return;
    if (this.#waits?.size || this.#parts?.size || (this.#isSignalUsed && !this.#reason)) this.#holder.hold(this);
    else this.#holder.letGo(this);
  }
}

interface Carrier {
  run<G extends unknown[], T>(run: Run | undefined, work: (...given: G) => T, ...given: G): T;
  getStore(): Run | undefined;
}

/** For browsers, which can't tell yet. `Wait` says when code goes on after an `await` and which run it belongs to. */
class Simple implements Carrier {
  #run: Run | undefined = undefined;

  run<G extends unknown[], T>(run: Run | undefined, work: (...given: G) => T, ...given: G): T {
    const outer = this.#run;
    this.#run = run;
    try {
      return work(...given);
    } finally {
      this.#run = outer;
    }
  }

  getStore(): Run | undefined {
    return this.#run;
  }

  /**
   * The code after an `await` runs in a microtask of its own, which `goOn` adds to the queue. So the run is known in between
   * the two that are added right before and after it, whatever else is in the queue.
   */
  goOn(run: Run | undefined, goOn: () => void): void {
    queueMicrotask(() => (this.#run = run));
    this.run(run, goOn);
    queueMicrotask(() => (this.#run = undefined));
  }
}

type Global = {
  AsyncContext?: { Variable: new () => { run: Carrier["run"]; get(): Run | undefined } };
  process?: { getBuiltinModule?(name: string): { AsyncLocalStorage: new () => Carrier } | undefined };
};

let carrier: Carrier | undefined;

function findCarrier(): Carrier {
  const { AsyncContext, process } = globalThis as unknown as Global;
  if (AsyncContext) {
    const variable = new AsyncContext.Variable();
    return { run: (run, work, ...given) => variable.run(run, work, ...given), getStore: () => variable.get() };
  }
  const hooks = process?.getBuiltinModule?.("node:async_hooks");
  return hooks ? new hooks.AsyncLocalStorage() : new Simple();
}

/** Runs a function so that everything it starts, also later, belongs to this run. */
export function within<G extends unknown[], T>(run: Run, work: (...given: G) => T, ...given: G): T {
  return (carrier ??= findCarrier()).run(run, work, ...given);
}

export const currentRun = (): Run | undefined => carrier?.getStore();

/** Something that goes on until somebody cancels it. */
export interface Subscription {
  cancel(): void;
  /** For `using`, which cancels this at the end of the block. */
  [Symbol.dispose](): void;
}

/** Everything that was started in a `scope`. */
export interface Scope extends Subscription {
  /** Ends everything that was started in it. */
  cancel(): void;
  /** Runs one more function, and what that starts belongs to the scope, too. In a cancelled scope, nothing starts any more. */
  run<T>(work: () => T): T;
}

class OwnScope implements Scope, Holder {
  readonly #outer = currentRun();
  readonly #run = new Run(this, this.#outer);
  #isCancelled = false;

  start(work: () => unknown): void {
    if (this.#outer?.isCancelled) this.#isCancelled = true;
    let result: unknown;
    try {
      result = within(this.#run, work);
    } catch (error) {
      this.cancel();
      throw error;
    }
    const end = (error?: unknown) => this.#run.end("a scope", error, false);
    if (typeof (result as PromiseLike<unknown> | null)?.then !== "function") return end();
    this.hold();
    (result as PromiseLike<unknown>).then(() => end(), (error) => end(error ?? new Error("Rejected without an error.")));
  }

  hold(): void {
    if (!this.#isCancelled) this.#outer?.add(this);
  }

  letGo(): void {
    this.#outer?.remove(this);
  }

  keeps(): boolean {
    return !this.#isCancelled;
  }

  run<T>(work: () => T): T {
    return within(this.#run, work);
  }

  cancel(): void {
    this.#isCancelled = true;
    this.#run.cancel();
    this.letGo();
  }

  [DISPOSE](): void {
    this.cancel();
  }
}

/**
 * Runs a function and keeps everything together that it starts, also later. `cancel()` ends all of it:
 *
 *     const page = scope(() => {
 *       whenever(search.changed, () => list.reload());
 *       once(user.isKnown, () => greet());
 *     });
 *     page.cancel();
 */
export function scope(work: () => unknown): Scope {
  const found = new OwnScope();
  found.start(work);
  return found;
}

/** The promise of a wait. It notices whether somebody awaits it, so that a forgotten `await` doesn't go unnoticed. */
export class Wait<T> extends Promise<T> {
  #run: Run | undefined = undefined;

  static override get [Symbol.species]() {
    return Promise;
  }

  belongsTo(run: Run | undefined): this {
    this.#run = run;
    run?.addLoose(this);
    return this;
  }

  /**
   * For engines that can't tell which run the code after an `await` belongs to, if somebody changes the code beforehand:
   * `await x` becomes `await carry(x)`.
   */
  static carry(value: unknown): unknown {
    const run = currentRun();
    if (!run || value instanceof Wait) return value;
    const wait = new Wait<unknown>((resolve) => resolve(value));
    wait.#run = run;
    return wait;
  }

  override then<A = T, B = never>(
    done?: ((value: T) => A | PromiseLike<A>) | null,
    failed?: ((reason: any) => B | PromiseLike<B>) | null,
  ): Promise<A | B> {
    const run = this.#run;
    // An `await` listens for errors, too. A bare `.then(…)` doesn't hold up the function, so it doesn't count.
    if (failed) run?.removeLoose(this);
    if (!run || !(carrier instanceof Simple)) return super.then(done, failed);
    const simple = carrier;
    const inRun = <I, O>(goOn: ((input: I) => O) | null | undefined) =>
      goOn && ((input: I) => {
        let result!: O;
        simple.goOn(run, () => (result = goOn(input)));
        return result;
      });
    return super.then(inRun(done), inRun(failed));
  }
}
