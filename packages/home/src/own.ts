// Values of the home's own, which people, rules and the assistant set: "We have guests", or the mode of the house.

import { observable as settable, unknown, type Observable as Settable, type Unknown } from "../../observable/src/index.ts";
import { NODE, type Accessor } from "../../observable/src/inside.ts";
import { currentFile, register, type File, type Resident } from "./file.ts";
import { publishValue } from "./publish.ts";

/** A value of the home's own. With `export`, people see it in the app and can set it. It keeps its value over a restart. */
export interface Observable<T> extends Settable<T> {
  setAsync(value: T): Promise<void>;
  /** The same as the value, because nothing has to answer first. */
  expected(): T;
}

export interface ValueOptions {
  /** What people see for this in the app. Without it, they see its name in words. */
  label?: string;
}

/** A value that people see and set, once its file exports it. */
class Own implements Resident {
  readonly file: File | undefined = currentFile();
  readonly ownKey = undefined;
  readonly #value: Accessor;
  readonly #options: readonly string[] | undefined;
  #stop: (() => void) | undefined;

  constructor(value: Accessor, options: readonly string[] | undefined) {
    this.#value = value;
    this.#options = options;
  }

  moveIn(key: string): void {
    if (this.file) this.#stop = publishValue(this.file.name, key, this.#value, this.#options);
  }

  parts(): Iterable<readonly [string, unknown]> {
    return [["", this.#value]];
  }

  leave(): void {
    this.#stop?.();
  }
}

/**
 * Makes a value of the home's own:
 *
 *     export const guests = observable(false, { label: "We have guests" });
 *
 * With `export`, people see it in the app and can set it, and other files can use it. It keeps its value over a restart.
 */
export function observable<T>(value: T | Unknown, options?: ValueOptions): Observable<T>;
export function observable<T>(): Observable<T>;
export function observable(...given: [value?: unknown, options?: ValueOptions]): unknown {
  return make(given.length ? given[0] : unknown, given[1]);
}

function make(first: unknown, options: ValueOptions | undefined, choices?: readonly string[]): Accessor {
  const value = settable<unknown>(first, options);
  const own = value as unknown as Accessor;
  Object.assign(value, { expected: () => value(), setAsync: async (next: unknown) => value.set(next) });
  const fits = (next: unknown) => !choices || choices.includes(next as string);
  currentFile()?.keep({ node: own[NODE], set: (next) => value.set(next), fits });
  register(own, new Own(own, choices));
  return own;
}

/** One of a few modes, such as how the house is used. */
export interface Mode<T extends string> extends Observable<T> {
  set(value: T): void;
  /** All that there are. */
  readonly modes: readonly T[];
}

const modes = new WeakSet<object>();

class OwnMode {
  static [Symbol.hasInstance](it: unknown): boolean {
    return typeof it === "function" && modes.has(it);
  }

  constructor(name: string, all: readonly string[]) {
    if (!all.length) throw new TypeError(`The mode “${name}” needs something to choose from.`);
    const value = make(all[0], { label: name }, all);
    const set = (value as unknown as Settable<string>).set;
    Object.assign(value, {
      modes: Object.freeze([...all]),
      set(next: string) {
        if (!all.includes(next)) throw new RangeError(`“${next}” isn't a mode of “${name}”. There are: ${all.join(", ")}.`);
        set.call(value as never, next);
      },
    });
    modes.add(value);
    return value as never;
  }
}

/**
 * Makes a mode that people choose in the app. It begins with the first one:
 *
 *     export const houseMode = new Mode("House", ["Normal", "Vacation", "Guests"]);
 */
export const Mode = OwnMode as unknown as new <const T extends string>(name: string, modes: readonly [T, ...T[]]) => Mode<T>;
