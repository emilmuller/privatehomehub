import { Alarm } from "./alarm.ts";
import { changesOf, type Ahead } from "./foresight.ts";
import { becameTrue, ChangedEvent, type Changed, type Event } from "./events.ts";
import {
  changedAt, describe, Derived, Failure, look, NODE, now, read, refuseInComputed, Source, unknown, untracked, type Unknown, type Value,
} from "./graph.ts";
import { same } from "./same.ts";
import { milliseconds, type Time } from "./time.ts";

export interface ValueOptions {
  /** What people see for this, for example in an app. It also makes errors easier to understand. */
  label?: string;
}

type Became<T> = IsAny<T> extends true ? any : [T] extends [boolean] ? Event : "Only what is true or false can become true or false";
type IsAny<T> = 0 extends 1 & T ? true : false;

/** Something with a value. Call it to get the value: `temperature()`. */
export interface Readable<T> {
  /** Reads the value. A computed that does this is worked out again when the value changes. */
  (): T;
  /** The value, or this one while the value is unknown: `temperature.ifUnknown(20)`. */
  ifUnknown<F>(fallback: F): T | F;
  /** Whether there is a value. */
  readonly isKnown: Computed<boolean>;
  /** Happens each time that the value has changed. */
  readonly changed: Changed<T>;
  /** Happens each time that the value turns from false to true. */
  readonly becameTrue: Became<T>;
  /** Happens each time that the value turns from true to false. */
  readonly becameFalse: Became<T>;
  /** Whether this has been true for this time without a break: `whenever(door.isOpen.hasBeenTrueFor("5 min"), …)`. */
  hasBeenTrueFor(this: Readable<boolean>, time: Time): Computed<boolean>;
  /** Whether this has been false for this time without a break: `whenever(hall.hasMotion.hasBeenFalseFor("5 min"), …)`. */
  hasBeenFalseFor(this: Readable<boolean>, time: Time): Computed<boolean>;
  /** Follows this value as soon as it hasn't changed for this time, such as after someone stopped typing. */
  debounced(time: Time): Computed<T>;
  /** Follows this value, but changes at most once in this time. */
  atMostEvery(time: Time): Computed<T>;
  /**
   * Each change of this in the coming time, if nothing happens but that the time goes on: `heating.ahead("24 h")`. What
   * isn't known until then is left out.
   */
  ahead(time: Time): Computed<readonly Ahead<T>[]>;
  readonly label: string | undefined;
}

/** A value that is worked out from others. */
export interface Computed<T> extends Readable<T> {}

/** A value that your code sets. */
export interface Observable<T> extends Readable<T> {
  set(value: T | Unknown): void;
  /** Sets a value that depends on the one before: `count.update((before) => before + 1)`. */
  update(change: (before: T) => T): void;
  /** Turns true into false, and false into true. */
  toggle(this: Readable<boolean> & { set(value: boolean): void }): void;
}

export type Accessor = (() => unknown) & { readonly [NODE]: Value };

/** What the function of a computed gives back for a content that it passes on. */
function pass(content: unknown): unknown {
  if (content instanceof Failure) throw content.error;
  return content;
}

/** A computed that belongs to a value, such as `door.isOpen.hasBeenTrueFor("5 min")`. There is one of each, so asking twice is fine. */
function own(source: Value, name: string, make: () => () => unknown, remembers = false): Accessor {
  let all = owned.get(source);
  if (!all) owned.set(source, (all = new Map()));
  let found = all.get(name);
  if (!found) all.set(name, (found = accessor(new Derived(make(), source.label && `${source.label} ${name}`, remembers), readable)));
  return found;
}
const owned = new WeakMap<Value, Map<string, Accessor>>();

export const readable = {
  __proto__: Function.prototype,

  get label() {
    return (this as unknown as Accessor)[NODE].label;
  },

  get changed() {
    return new ChangedEvent((this as unknown as Accessor)[NODE]);
  },

  get becameTrue() {
    return becameTrue(this as unknown as Accessor as () => boolean);
  },

  get becameFalse() {
    const source = (this as unknown as Accessor)[NODE];
    return becameTrue(own(source, "is false", () => () => !pass(look(source))) as () => boolean);
  },

  get isKnown() {
    const source = (this as unknown as Accessor)[NODE];
    return own(source, "is known", () => () => pass(look(source)) !== unknown);
  },

  ifUnknown(this: Accessor, fallback: unknown) {
    return look(this[NODE]) === unknown ? fallback : this();
  },

  hasBeenTrueFor(this: Accessor, time: Time) {
    const source = this[NODE];
    const ms = milliseconds(time);
    return own(source, `for ${time}`, () => {
      const alarm = new Alarm();
      return () => (this() ? alarm.hasCome(changedAt(source) + ms) : false);
    });
  },

  hasBeenFalseFor(this: Accessor, time: Time) {
    const source = this[NODE];
    const ms = milliseconds(time);
    return own(source, `false for ${time}`, () => {
      const alarm = new Alarm();
      return () => (this() ? false : alarm.hasCome(changedAt(source) + ms));
    });
  },

  debounced(this: Accessor, time: Time) {
    const source = this[NODE];
    const ms = milliseconds(time);
    return own(source, `debounced ${time}`, () => {
      const alarm = new Alarm();
      let settled = untracked(() => look(source));
      return () => {
        const now = look(source);
        if (!same(now, settled) && alarm.hasCome(source.changedAt + ms)) settled = now;
        return pass(settled);
      };
    }, true);
  },

  atMostEvery(this: Accessor, time: Time) {
    const source = this[NODE];
    const ms = milliseconds(time);
    return own(source, `at most every ${time}`, () => {
      const alarm = new Alarm();
      let shown = untracked(() => look(source));
      let shownAt = -Infinity;
      return () => {
        const now = look(source);
        if (!same(now, shown) && alarm.hasCome(shownAt + ms)) {
          shown = now;
          shownAt = Date.now();
        }
        return pass(shown);
      };
    }, true);
  },

  ahead(this: Accessor, time: Time) {
    const source = this[NODE];
    return own(source, `ahead for ${time}`, () => changesOf(source, milliseconds(time)), true);
  },

  /** `temperature > 25` would compare the function itself, which is always false. */
  [Symbol.toPrimitive](this: Accessor): never {
    throw new TypeError(`This uses ${describe(this[NODE])} itself. Write () after it to get its value.`);
  },
};

const settable = {
  __proto__: readable,

  set(this: Accessor, value: unknown) {
    refuseInComputed("set");
    (this[NODE] as Source).set(value);
  },

  update(this: Accessor, change: (before: unknown) => unknown) {
    refuseInComputed("update");
    (this[NODE] as Source).set(change(untracked(this)));
  },

  toggle(this: Accessor) {
    refuseInComputed("toggle");
    (this[NODE] as Source).set(!untracked(this));
  },
};

function readThis(this: Value): unknown {
  return read(this);
}

export function accessor(value: Value, methods: object): Accessor {
  const get = readThis.bind(value) as Accessor;
  (get as { [NODE]: Value })[NODE] = value;
  value.accessor = get;
  return Object.setPrototypeOf(get, methods);
}

/**
 * Makes a value that your code sets:
 *
 *     const guests = observable(false);
 *     guests.set(true);
 *     guests();              // true
 *
 * Without a value, or with `unknown`, everything that depends on it is unknown, too, until there is one.
 */
export function observable<T>(value: T | Unknown, options?: ValueOptions): Observable<T>;
export function observable<T>(): Observable<T>;
export function observable(...[value, options]: [value?: unknown, options?: ValueOptions]): unknown {
  return accessor(new Source(arguments.length ? value : unknown, options?.label), settable);
}

/** Says in an error of TypeScript what is wrong with the result of a computed. */
type Usable<T> = T extends Readable<any> ? "Write () after it to get its value"
  : T extends PromiseLike<any> ? "A computed can't wait. Use loaded(…) for this"
  : T;

/**
 * Makes a value that is worked out from others, and again whenever one of them has changed:
 *
 *     const isDark = computed(() => sun.isDown() && !lamp.isOn());
 *
 * The function only works something out. It can't set or start anything.
 */
export function computed<T>(work: () => Usable<T>, options?: ValueOptions): Computed<Exclude<T, Unknown>> {
  return accessor(new Derived(work, options?.label), readable) as unknown as Computed<Exclude<T, Unknown>>;
}

/** The time, as a value that changes with each full step: `const now = clock("1 min")`. */
export function clock(step: Time = "1 s"): Computed<Date> {
  const ms = milliseconds(step);
  if (3_600_000 % ms) throw new RangeError(`An hour can't be divided into steps of ${step}. Use one like "1 s", "5 min" or "1 h".`);
  let found = clocks.get(ms);
  if (!found) {
    const alarm = new Alarm();
    found = computed(() => {
      const at = now();
      // In some countries an hour doesn't begin when it does elsewhere.
      const offset = new Date(at).getTimezoneOffset() * 60_000;
      const begin = Math.floor((at - offset) / ms) * ms + offset;
      alarm.hasCome(begin + ms);
      return new Date(begin) as Usable<Date>;
    }, { label: "Time" });
    clocks.set(ms, found);
  }
  return found;
}
const clocks = new Map<number, Computed<Date>>();
