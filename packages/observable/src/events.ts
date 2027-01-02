import { report } from "./errors.ts";
import { Derived, enqueue, Failure, isInBatch, refuseInComputed, settle, unknown, untracked, valueOf, ValueWatcher, Value } from "./graph.ts";
import { same } from "./same.ts";
import { milliseconds, Timer, type Stoppable, type Time } from "./time.ts";

/** Whoever wants to know that something has happened. */
export interface Listener {
  /** `payload` is empty or the value that the event came with. */
  hear(payload: readonly unknown[], before?: unknown): void;
}

/** Something that happens, such as a button being pressed. */
export interface Event<T = void> {
  /** Only the times that pass the test: `key.pressed.where((key) => key === "Enter")`. */
  where(test: (value: T) => boolean): Event<T>;
}

/** An event that your code can fire. */
export interface FireableEvent<T = void> extends Event<T> {
  fire(...value: [T] extends [void] ? [] : [value: T]): void;
}

/** The value before a change, if there was one. */
export interface Before<T> {
  readonly before: T | undefined;
}

/** Happens each time that a value has changed. It comes with the value, and knows the one before. */
export interface Changed<T> extends Event<T> {
  where(test: (now: T, context: Before<T>) => boolean): Changed<T>;
}

/** What code can wait for: an event, or a condition. */
export type Trigger = Event<any> | (() => boolean);

/** What is behind every event. */
export abstract class Happening {
  abstract readonly kind: "event" | "changed" | "became true" | "where" | "any of" | "every";
  /** What it comes from, for whoever wants to show it. */
  abstract readonly from: readonly unknown[];
  readonly label: string | undefined;

  constructor(label?: string) {
    this.label = label;
  }

  /** With a past, what was missed while the program was off can still happen. Only those that depend on the time know it. */
  abstract listen(listener: Listener, past?: Past): Stoppable;

  /** For those that only depend on the time. */
  nextAt(): number | undefined {
    return undefined;
  }

  where(test: (value: unknown, context: Before<unknown>) => boolean): Happening {
    return new Where(this, test);
  }
}

class Where extends Happening {
  readonly kind = "where";
  readonly from: readonly [Happening];
  readonly #test: (value: unknown, context: Before<unknown>) => boolean;

  constructor(from: Happening, test: (value: unknown, context: Before<unknown>) => boolean) {
    super();
    this.from = [from];
    this.#test = test;
  }

  listen(listener: Listener): Stoppable {
    return this.from[0].listen({ hear: (payload, before) => this.#passes(payload[0], before) && listener.hear(payload, before) });
  }

  #passes(value: unknown, before: unknown): boolean {
    try {
      return untracked(() => this.#test(value, { before }));
    } catch (error) {
      report(error);
      return false;
    }
  }
}

class Subscription implements Stoppable {
  readonly listener: Listener;
  readonly #all: Set<Subscription>;

  constructor(all: Set<Subscription>, listener: Listener) {
    this.listener = listener;
    this.#all = all;
    all.add(this);
  }

  stop(): void {
    this.#all.delete(this);
  }
}

export class OwnEvent extends Happening {
  readonly kind = "event";
  readonly from = [];
  readonly #all = new Set<Subscription>();

  listen(listener: Listener): Stoppable {
    return new Subscription(this.#all, listener);
  }

  fire(...payload: unknown[]): void {
    refuseInComputed("fire");
    // Whoever starts to listen because of this only hears the next one.
    for (const { listener } of [...this.#all]) listener.hear(payload);
    settle();
  }
}

/** Makes an event that your code fires: `const pressed = event()`, or `event<string>()` if it comes with a value. */
export function event<T = void>(options?: { label?: string }): FireableEvent<T> {
  return new OwnEvent(options?.label) as unknown as FireableEvent<T>;
}

export class ChangedEvent extends Happening {
  readonly kind = "changed";
  readonly value: Value;

  constructor(value: Value) {
    super();
    this.value = value;
  }

  get from() {
    return [this.value];
  }

  listen(listener: Listener): Stoppable {
    return new ChangeWatcher(this.value, listener);
  }
}

class ChangeWatcher extends ValueWatcher {
  readonly #listener: Listener;
  #before: unknown;

  constructor(value: Value, listener: Listener) {
    super(value);
    this.#listener = listener;
    this.#before = value.isGood ? value.content : unknown;
  }

  see(now: unknown): void {
    if (now === unknown || now instanceof Failure || same(this.#before, now)) return;
    const before = this.#before === unknown ? undefined : this.#before;
    this.#before = now;
    this.#listener.hear([now], before);
  }
}

class TruthEvent extends Happening {
  readonly kind = "became true";
  readonly value: Value;

  constructor(value: Value) {
    super();
    this.value = value;
  }

  get from() {
    return [this.value];
  }

  listen(listener: Listener): Stoppable {
    return new TruthWatcher(this.value, false, listener);
  }
}

/** Remembers whether a condition was true, for a program that goes on after a restart where it was. */
export interface Truth {
  /** Whether it was true when the program ended. Then it hasn't become true just because the program starts again. */
  readonly wasTrue: boolean;
  /** It has become true or false. */
  note(isTrue: boolean): void;
}

/** Remembers up to when everything has happened, such as at a time of day, for a program that goes on after a restart. */
export interface Past {
  /** Everything until then has happened. Left out if it's new. */
  readonly until: number | undefined;
  /** Nothing if it has ended, so that it's new if somebody starts it again. */
  note(until: number | undefined): void;
}

/**
 * A condition that is unknown for a while and then still true hasn't become true again. In a batch, only what it is at the
 * end counts.
 */
class TruthWatcher extends ValueWatcher {
  readonly #listener: Listener;
  readonly #truth: Truth | undefined;
  #wasTrue = false;
  #isOver = false;

  constructor(value: Value, isNowEnough: boolean, listener: Listener, truth?: Truth) {
    super(value);
    this.#listener = listener;
    this.#truth = truth;
    if (truth) this.#wasTrue = truth.wasTrue;
    if (isNowEnough && isInBatch()) enqueue(() => !this.#isOver && this.look());
    else if (isNowEnough || !value.isGood) this.see(value.content);
    else this.#wasTrue = Boolean(value.content);
  }

  override stop(): void {
    this.#isOver = true;
    super.stop();
  }

  see(now: unknown): void {
    if (now instanceof Failure) return report(now.error);
    if (now === unknown) return;
    const isTrue = Boolean(now);
    const isNew = isTrue && !this.#wasTrue;
    if (isTrue !== this.#wasTrue) this.#truth?.note(isTrue);
    this.#wasTrue = isTrue;
    if (isNew) this.#listener.hear([]);
  }
}

/** A function as a value that can be watched. */
export const conditionOf = (condition: () => boolean): Value => valueOf(condition) ?? new Derived(condition, undefined);

/** Happens each time that a condition turns from false to true: `whenever(becameTrue(() => temperature() > 25), …)`. */
export function becameTrue(condition: () => boolean): Event {
  return new TruthEvent(conditionOf(condition)) as never;
}

/** What listens to several events. */
class Several implements Stoppable {
  readonly #parts: readonly Stoppable[];

  constructor(parts: readonly Stoppable[]) {
    this.#parts = parts;
  }

  stop(): void {
    for (const part of this.#parts) part.stop();
  }
}

class AnyEvent extends Happening {
  readonly kind = "any of";
  readonly from: readonly Event<any>[];

  constructor(from: readonly Event<any>[]) {
    super();
    this.from = from;
  }

  listen(listener: Listener, past?: Past): Stoppable {
    return new Several(this.from.map((event) => (event as unknown as Happening).listen(listener, past)));
  }

  /** Only if all of them know it. */
  override nextAt(): number | undefined {
    const all = this.from.map((event) => (event as unknown as Happening).nextAt());
    return all.includes(undefined) ? undefined : Math.min(...(all as number[]));
  }
}

/** Happens each time that any of these events happens. */
export function anyOf<const E extends readonly Event<any>[]>(...events: E): Event<E[number] extends Event<infer T> ? T : void> {
  if (!events.every((event) => event instanceof Happening)) {
    throw new TypeError("anyOf only takes events. For conditions, use || in a function: () => isOpen() || isWarm().");
  }
  return new AnyEvent(events) as never;
}

class Ticks implements Stoppable {
  readonly #ms: number;
  readonly #listener: Listener;
  #next = Date.now();
  #timer!: Timer;

  constructor(ms: number, listener: Listener) {
    this.#ms = ms;
    this.#listener = listener;
    this.#plan();
  }

  #plan(): void {
    // After the computer was asleep, it happens once and not once for each time that was missed.
    this.#next = Math.max(this.#next + this.#ms, Date.now());
    this.#timer = new Timer(this.#next - Date.now(), () => {
      this.#plan();
      this.#listener.hear([]);
      settle();
    });
  }

  stop(): void {
    this.#timer.stop();
  }
}

class EveryEvent extends Happening {
  readonly kind = "every";
  readonly from = [];
  readonly #ms: number;

  constructor(time: Time) {
    super(`Every ${time}`);
    this.#ms = milliseconds(time);
    if (!this.#ms) throw new RangeError("Something can't happen every 0 ms.");
  }

  listen(listener: Listener): Stoppable {
    return new Ticks(this.#ms, listener);
  }
}

/** Happens again and again, the first time after this time: `whenever(every("10 min"), …)`. */
export function every(time: Time): Event {
  return new EveryEvent(time) as never;
}

/** Tells the listener each time that something happens. If it is a condition, one that is true already counts, too. */
export function listen(trigger: Trigger | Value, listener: Listener, truth?: Truth, past?: Past): Stoppable {
  if (trigger instanceof Value) return new TruthWatcher(trigger, true, listener, truth);
  if (trigger instanceof Happening) return trigger.listen(listener, past);
  if (typeof trigger === "function") return new TruthWatcher(conditionOf(trigger), true, listener, truth);
  throw new TypeError("This needs an event, an observable or a function, such as () => temperature() > 25.");
}
