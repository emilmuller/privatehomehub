import { note } from "./activity.ts";
import { conditionOf, Happening, listen, type Before, type Changed, type Event, type Listener, type Past, type Trigger, type Truth } from "./events.ts";
import { change, enqueue, refuseInComputed, settle, type Value } from "./graph.ts";
import { report } from "./errors.ts";
import { currentRun, DISPOSE, Run, within, type Holder, type RunContext } from "./runs.ts";
import { milliseconds, Timer, type Stoppable, type Time } from "./time.ts";

/** How often a reaction may run after a single change. More than that means that reactions keep causing each other. */
const MOST_IN_A_ROW = 1000;
/** How many runs of one reaction can go on or wait for their turn. More than that means that they never end. */
const MOST_AT_ONCE = 1000;
/** Those that have run suspiciously often after the current change. */
let busy: string[] = [];
let isEndless = false;

function reportEndless(): void {
  report(new Error(`${busy.join(" and ")} kept causing each other, so they were stopped until the next change.`));
  isEndless = false;
}

interface Options {
  /** What people see for this, for example in an app. */
  label?: string;
  /** Cancels this and what it is doing, as `cancel()` does. One `AbortController` can cancel any number of things. */
  signal?: AbortSignal;
  /** Stops waiting when this happens or becomes true. What is running finishes. */
  stopWhen?: Trigger;
}

export interface WheneverOptions extends Options {
  /**
   * What to do if it happens again while the function is still waiting for something:
   * - `"skip"` ignores it. This is the default.
   * - `"restart"` cancels the run and starts a new one when the old one has ended.
   * - `"queue"` starts the next run afterwards.
   * - `"parallel"` starts another run right away.
   */
  ifRunning?: "skip" | "restart" | "queue" | "parallel";
  /** Ignores what happens within this time after the last run has started. */
  atMostEvery?: Time;
}

export interface OnceOptions extends Options {
  /** Stops waiting after this time. */
  maxWait?: Time;
}

/** Gets the value that the event came with, if there is one, and then the context. */
export type Action<W> = (...given: W extends Changed<infer T> ? [now: T, context: RunContext & Before<T>]
  : W extends Event<infer T> ? ([T] extends [void] ? [context: RunContext] : [value: T, context: RunContext])
  : [context: RunContext]) => unknown;

/** Something that has happened, and waits for its run. */
type Occasion = [payload: readonly unknown[], before: unknown];

/** Code that runs when something happens: what `whenever` and `once` give back. */
export interface Reaction {
  readonly label: string | undefined;
  /** Whether this waits for something to happen, or is doing something because it has. */
  readonly state: "waiting" | "running" | "ended";
  /** Ends this, what it is doing and what it has started. A `finally` in the function still runs. */
  cancel(): void;
  [Symbol.dispose](): void;
}

/** What is known about the time before the program started. */
export interface Memory {
  /** Whether a condition of `whenever` or `once` was true at the end. */
  truthOf(trigger: () => boolean, action: (...payload: never[]) => unknown): Truth | undefined;
  /** Up to when everything has happened of what only depends on the time. */
  pastOf(trigger: Event<any>, action: (...payload: never[]) => unknown): Past | undefined;
}
let memory: Memory | undefined;

/** For a program that ends and starts again while the world goes on, such as one for a home. */
export function remember(before: Memory | undefined): void {
  memory = before;
}

/** What is behind every reaction. */
export class OwnReaction implements Reaction, Listener, Holder {
  readonly label: string | undefined;
  readonly trigger: Trigger | Value;
  readonly #action: (...payload: unknown[]) => unknown;
  readonly #ifRunning: NonNullable<WheneverOptions["ifRunning"]>;
  readonly #rest: number;
  readonly #isOnce: boolean;
  /** What this was started in. */
  readonly #outer: Run | undefined;
  #signal: AbortSignal | undefined = undefined;
  #onAbort: (() => void) | undefined = undefined;
  /** What tells this that it has happened, or that it is over. */
  #parts: Stoppable[] = [];
  /** Whose function is still waiting for something. */
  #runs: Set<Run> | undefined = undefined;
  /** Whose function has ended, but what it has started goes on. */
  #left: Set<Run> | undefined = undefined;
  #latest = 0;
  #queue: Occasion[] | undefined = undefined;
  /** What has happened already, but runs only after everything that came before. */
  #planned = 0;
  #startedAt = 0;
  #change = 0;
  #inARow = 0;
  #isListening = true;
  #isCancelled = false;
  #isFull = false;

  constructor(trigger: Trigger, action: (...payload: never[]) => unknown, options: WheneverOptions & OnceOptions, isOnce: boolean) {
    refuseInComputed(isOnce ? "once" : "whenever");
    const { label, signal, stopWhen, maxWait, ifRunning = "skip", atMostEvery } = options;
    this.trigger = typeof trigger === "function" ? conditionOf(trigger) : trigger;
    this.label = label;
    this.#action = action as never;
    this.#ifRunning = ifRunning;
    this.#rest = atMostEvery ? milliseconds(atMostEvery) : 0;
    this.#isOnce = isOnce;
    this.#outer = currentRun();
    if (signal?.aborted || this.#outer?.isCancelled) {
      this.#isListening = false;
      return;
    }
    try {
      const truth = typeof trigger === "function" ? memory?.truthOf(trigger, action) : undefined;
      const isForeseen = trigger instanceof Happening && trigger.nextAt() !== undefined;
      this.#keep(listen(this.trigger, this, truth, isForeseen ? memory?.pastOf(trigger as never, action) : undefined));
      if (stopWhen && this.#isListening) this.#keep(listen(stopWhen, { hear: () => this.#stop() }));
      if (maxWait && this.#isListening) this.#keep(new Timer(milliseconds(maxWait), () => this.#stop()));
    } catch (error) {
      this.cancel();
      throw error;
    }
    if (signal) {
      this.#signal = signal;
      this.#onAbort = () => this.cancel();
      signal.addEventListener("abort", this.#onAbort);
    }
    this.#outer?.add(this);
    note("created", this);
    this.#letGo();
    settle();
  }

  get state(): Reaction["state"] {
    return this.#runs?.size ? "running" : this.#isListening ? "waiting" : "ended";
  }

  get isOnce(): boolean {
    return this.#isOnce;
  }

  /** The runs that wait for something in the middle of the function. */
  get runs(): Iterable<Run> {
    return this.#runs ?? [];
  }

  cancel(): void {
    this.#isCancelled = true;
    this.#queue = undefined;
    this.#stop();
    for (const run of [...(this.#runs ?? []), ...(this.#left ?? [])]) run.cancel();
  }

  [DISPOSE](): void {
    this.cancel();
  }

  get #name(): string {
    return this.label ? `“${this.label}”` : "a reaction without a label";
  }

  /** Something that was true already may have ended this before the part could be kept. */
  #keep(part: Stoppable): void {
    if (this.#isListening) this.#parts.push(part);
    else part.stop();
  }

  #stop(): void {
    if (!this.#isListening) return;
    this.#isListening = false;
    for (const part of this.#parts) part.stop();
    this.#parts = [];
    this.#letGo();
  }

  /** Once nothing can happen any more, nobody needs to know about this. */
  #letGo(): void {
    if (this.#isListening || this.#planned || this.#runs?.size || this.#left?.size) return;
    if (this.#onAbort) this.#signal?.removeEventListener("abort", this.#onAbort);
    this.#onAbort = undefined;
    this.#outer?.remove(this);
  }

  hold(run: Run): void {
    (this.#left ??= new Set()).add(run);
  }

  letGo(run: Run): void {
    this.#left?.delete(run);
    this.#letGo();
  }

  keeps(run: Run): boolean {
    return !this.#isCancelled && (this.#ifRunning === "parallel" || run.number === this.#latest);
  }

  /** What it has reacted to has happened. */
  hear(...occasion: Occasion): void {
    this.#planned++;
    enqueue(() => {
      this.#planned--;
      if (!this.#isCancelled && this.#isWanted(occasion)) this.#start(...occasion);
      this.#letGo();
    });
    if (this.#isOnce) this.#stop();
  }

  /** Whether to start now, or not at all, or later. */
  #isWanted(occasion: Occasion): boolean {
    if (this.#change !== change) {
      this.#change = change;
      this.#inARow = 0;
      if (busy.length) busy = [];
    }
    this.#inARow++;
    if (this.#inARow === MOST_IN_A_ROW / 2) busy.push(this.#name);
    if (this.#inARow > MOST_IN_A_ROW) {
      if (!isEndless) enqueue(reportEndless);
      isEndless = true;
      return false;
    }
    const isTooSoon = this.#rest !== 0 && this.#isResting();
    const running = this.#runs?.size ?? 0;
    if (!isTooSoon && !running) return true;
    if (isTooSoon || this.#ifRunning === "skip" || this.#isTooMuch(running + (this.#queue?.length ?? 0))) {
      note("skipped", this);
    } else if (this.#ifRunning === "parallel") {
      return true;
    } else if (this.#ifRunning === "queue") {
      (this.#queue ??= []).push(occasion);
    } else {
      this.#queue = [occasion];
      for (const run of this.#runs!) run.cancel();
    }
    return false;
  }

  #isResting(): boolean {
    const rested = Date.now() - this.#startedAt;
    // Less than nothing means that somebody has set the clock back.
    return rested >= 0 && rested < this.#rest;
  }

  #isTooMuch(count: number): boolean {
    const wasFull = this.#isFull;
    this.#isFull = count >= MOST_AT_ONCE;
    if (this.#isFull && !wasFull) {
      report(new Error(`${MOST_AT_ONCE} runs of ${this.#name} haven't ended, so it doesn't start any more until one of them has.`));
    }
    return this.#isFull;
  }

  #start(payload: readonly unknown[], before: unknown): void {
    const run = new Run(this, this.#outer, ++this.#latest);
    run.before = before;
    // What the last run has started would otherwise go on next to the same things from this one.
    if (this.#left?.size && this.#ifRunning !== "parallel") for (const old of [...this.#left]) old.cancel();
    if (this.#rest) this.#startedAt = Date.now();
    note("started", this, run);
    let result: unknown;
    try {
      result = within(run, this.#action, ...payload, run);
    } catch (error) {
      return this.#end(run, error);
    }
    if (typeof (result as PromiseLike<unknown> | null)?.then !== "function") return this.#end(run, undefined, true);
    run.startedAt = Date.now();
    (this.#runs ??= new Set()).add(run);
    if (this.#isCancelled) run.cancel();
    (result as PromiseLike<unknown>).then(
      () => this.#next(run),
      (error) => this.#next(run, error ?? new Error("Rejected without an error.")),
    );
  }

  #end(run: Run, error?: unknown, wasQuick = false): void {
    // If no next run takes its place, the run would be kept for the signal alone. A function that waits needs it only
    // for that, but one that doesn't can only have given it to something that goes on.
    run.end(this.#name, error, wasQuick || !(this.#isOnce || this.#ifRunning === "parallel"));
    note(run.isCancelled ? "cancelled" : error === undefined ? "finished" : "failed", this, run, error);
  }

  #next(run: Run, error?: unknown): void {
    this.#runs!.delete(run);
    this.#end(run, error);
    if (this.#queue?.length) {
      this.#planned++;
      enqueue(() => {
        this.#planned--;
        const occasion = this.#queue?.shift();
        if (occasion) this.#start(...occasion);
        this.#letGo();
      });
    }
    this.#letGo();
    settle();
  }
}

/**
 * Runs the function each time that an event happens or a condition becomes true:
 *
 *     whenever(door.opened, () => light.turnOn());
 *     whenever(() => temperature() > 25, () => fan.start());
 *
 * If the condition is true already, the function runs right away. `isHot.becameTrue` is an event and only happens later.
 */
export function whenever<W extends Trigger>(what: W, action: Action<W>, options: WheneverOptions = {}): Reaction {
  return new OwnReaction(what, action as never, options, false);
}

/** Like `whenever`, but only a single time. */
export function once<W extends Trigger>(what: W, action: Action<W>, options: OnceOptions = {}): Reaction {
  return new OwnReaction(what, action as never, options, true);
}
