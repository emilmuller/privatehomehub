// What depends on what. The algorithm that finds out what is outdated comes from alien-signals. This file adds values that
// are still unknown, errors, the time of a change, and the order in which things happen after one.

import { createReactiveSystem, type Link, type ReactiveNode } from "alien-signals/system";

import { report } from "./errors.ts";
import { freeze, same } from "./same.ts";

const MUTABLE = 1;
const WATCHING = 2;
const RUNNING = 4;
const DIRTY = 16;
const PENDING = 32;
// alien-signals leaves the others alone.
/** The content is unknown or a failure. */
const BAD = 64;
/** Something watches this computed, directly or through others. */
const HOT = 128;
/** A computed that nobody watches, so its flags don't say whether it is up to date. */
const COLD = 256;
/** It has read itself, so it doesn't know everything that it depends on. */
const LOOP = 512;
/** It depends on the time and nobody watches it, so the content only counts for the moment. */
const VOLATILE = 1024;

/** The value of an observable that has none yet, such as a sensor that hasn't reported. */
export const unknown: unique symbol = Symbol("unknown");
export type Unknown = typeof unknown;

export class UnknownValueError extends Error {
  override name = "UnknownValueError";
}

/** What a computed holds after its function threw. Whoever reads it gets the error. */
export class Failure {
  readonly error: unknown;
  constructor(error: unknown) {
    this.error = error;
  }
}

/** Thrown inside a computed, where nobody reads the text, so one is enough for all. */
const STILL_UNKNOWN = new UnknownValueError("A value that this depends on is still unknown.");
const NOTHING_YET = Symbol("nothing yet");

/** How many computeds can be worked out inside each other. Many more would fill the stack, which is small in some engines. */
const DEEPEST = 50;
/** After this many times of going deeper, it isn't a long chain but one without an end. */
const LONGEST = 10_000;
const TOO_DEEP = new Error("Too many values depend on each other.");
/** What couldn't be worked out, because it was too deep. */
let tooDeep: Derived | undefined;
let isUnrolling = false;
/** The computeds that are being worked out, each of them needed for the one before. */
const running: Derived[] = [];
/** What each of them, and before that whoever is outside, has asked for last. */
const asked: (Value | undefined)[] = [];
/** What the values that are read now belong to: a computed that is worked out, or something that watches. */
let tracking: ReactiveNode | undefined;
/** When the latest of the values that `tracking` has read changed. */
let newest = 0;
let round = 0;
/** Counts how often any source has changed. */
let version = 0;
/** The time of the last change. */
let changedLast = 0;

let batches = 0;
let isSettling = false;
let watchers: Watcher[] = [];
let actions: (() => void)[] = [];
/** Counts the changes from outside, so that a reaction can tell how often it ran after the same one. */
export let change = 0;

const { link, unlink, propagate, checkDirty, shallowPropagate } = createReactiveSystem({
  update: (node) => (node as Value).update(),
  notify(node) {
    node.flags &= ~WATCHING;
    watchers.push(node as Watcher);
  },
  unwatched(node) {
    // A long chain is let go of one after the other, because each one inside the one before would need too much of the stack.
    letGo.push(node as Value);
    if (letGo.length > 1) return;
    for (let index = 0; index < letGo.length; index++) letGo[index]!.unwatched();
    letGo.length = 0;
  },
});
const letGo: Value[] = [];

/** Something with a value: a `Source`, which is set, or a `Derived`, which is worked out. */
export abstract class Value implements ReactiveNode {
  flags: number;
  subs: Link | undefined = undefined;
  subsTail: Link | undefined = undefined;
  deps: Link | undefined = undefined;
  depsTail: Link | undefined = undefined;
  content: unknown;
  changedAt = 0;
  readonly label: string | undefined;
  /** The function that people call for this. */
  accessor: (() => unknown) | undefined = undefined;

  constructor(flags: number, content: unknown, label: string | undefined) {
    this.flags = flags;
    this.content = content;
    this.label = label;
  }

  get isGood(): boolean {
    return !(this.flags & BAD);
  }

  /** Brings `content` up to date and says whether it changed. */
  abstract update(): boolean;
  /** Nobody watches this any more. */
  unwatched(): void {}
}

const goodOrBad = (content: unknown) => (content === unknown || content instanceof Failure ? BAD : 0);

export class Source extends Value {
  /** The content, also in the middle of a batch. */
  latest: unknown;
  #latestAt: number;

  constructor(content: unknown, label: string | undefined) {
    super(MUTABLE | goodOrBad(content), freeze(content), label);
    this.latest = content;
    this.changedAt = this.#latestAt = Date.now();
  }

  /** `at` is for a value that has been so for longer than this program knows it. */
  /** What somebody knows about later, such as a plan: gives back the content at the time of this look into the future. */
  ahead: ((content: unknown, foresight: Foresight) => unknown) | undefined = undefined;

  set(content: unknown, at = Date.now()): void {
    if (same(this.latest, content)) return;
    this.latest = freeze(content);
    this.#latestAt = changedLast = at;
    version++;
    if (this.subs) {
      this.flags |= DIRTY;
      propagate(this.subs, false);
      settle();
    } else {
      this.update();
    }
  }

  update(): boolean {
    this.flags = MUTABLE | goodOrBad(this.latest);
    if (same(this.content, this.latest)) return false;
    this.content = this.latest;
    this.changedAt = this.#latestAt;
    return true;
  }
}

/**
 * A value that is worked out. It is hot while something watches it, directly or through others: only then the values that it
 * reads know about it. Otherwise it holds on to nothing and nothing holds on to it, and it is worked out when somebody reads
 * it, unless nothing has changed since the last time.
 */
export class Derived extends Value {
  readonly #work: () => unknown;
  /** Its function keeps something from one time to the next, so it must not run for a time that isn't there yet. */
  readonly remembers: boolean;
  /** The `version` that the content belongs to while this isn't hot. */
  #version = -1;

  constructor(work: () => unknown, label: string | undefined, remembers = false) {
    super(MUTABLE | COLD, NOTHING_YET, label);
    this.#work = work;
    this.remembers = remembers;
  }

  /** What the function gives back in a look into the future, where nothing of it is kept. */
  foresee(): unknown {
    if (running.includes(this)) throw new Error(`This depends on itself: ${[...running.slice(running.indexOf(this)), this].map(describe).join(" → ")}.`);
    if (running.length >= DEEPEST) throw TOO_DEEP;
    const depth = running.length;
    running[depth] = this;
    try {
      return usable(this.#work());
    } catch (error) {
      return error instanceof UnknownValueError ? unknown : new Failure(error);
    } finally {
      running.length = depth;
      asked.length = depth + 1;
    }
  }

  /** Brings this up to date where the flags of the algorithm alone don't say how. */
  prepare(): void {
    const { flags } = this;
    if (flags & RUNNING) this.#refuseCircle();
    if (flags & HOT || (tracking && !(tracking.flags & COLD))) {
      this.flags = MUTABLE | HOT | DIRTY;
      refresh(this);
    } else if (this.#version !== version || (flags & VOLATILE && !isUnrolling)) {
      this.update();
    }
  }

  #refuseCircle(): never {
    running.at(-1)!.flags |= LOOP;
    // The last ones may be up to date, so they are only on the way from what was asked for.
    const circle = [...running.slice(running.indexOf(this)), ...wayTo(this, asked[running.length]), this];
    throw new Error(`This depends on itself: ${circle.map(describe).join(" → ")}.`);
  }

  update(): boolean {
    // While its function runs, a computed counts as outdated, so whatever depends on it asks for it and ends up here.
    if (this.flags & RUNNING) this.#refuseCircle();
    if (running.length >= DEEPEST) {
      this.#putOff();
      tooDeep = this;
      throw TOO_DEEP;
    }
    const hasChanged = this.#workOut();
    if (!tooDeep) return hasChanged;
    if (running.length || isUnrolling) throw TOO_DEEP;
    return this.#unroll();
  }

  /** Runs the function. If something was too deep, there is no result, even if the function has caught the error. */
  #workOut(): boolean {
    const depth = running.length;
    const outer = tracking;
    const outerNewest = newest;
    const heat = this.flags & (HOT | COLD);
    let content: unknown = NOTHING_YET;
    let readNewest = 0;
    try {
      running[depth] = this;
      tracking = this;
      newest = 0;
      this.depsTail = undefined;
      this.flags = MUTABLE | RUNNING | DIRTY | heat;
      this.#version = version;
      round++;
      content = usable(this.#work());
    } catch (error) {
      content = error instanceof UnknownValueError ? unknown : new Failure(error);
    } finally {
      // Nothing here calls anything, so it also works when the stack is full.
      readNewest = newest;
      newest = outerNewest;
      tracking = outer;
      running.length = depth;
      asked.length = depth + 1;
      this.flags = MUTABLE | heat | (this.flags & (LOOP | VOLATILE));
      if (content === NOTHING_YET || tooDeep) this.#putOff();
    }
    if (heat === HOT) forgetOld(this);
    if (tooDeep) return false;
    this.flags |= goodOrBad(content);
    return this.#keep(content, readNewest);
  }

  #keep(content: unknown, changedAt: number): boolean {
    if (same(this.content, content) || isSameFailure(this.content, content)) return false;
    this.content = freeze(content);
    this.changedAt = changedAt;
    return true;
  }

  /** Has it worked out again the next time. */
  #putOff(): void {
    this.#version = -1;
    if (this.flags & HOT) this.flags |= DIRTY;
  }

  /**
   * Works out a long chain without filling the stack: starts with what was too deep and then goes back up. That is possible
   * because a computed changes nothing, so its function can be stopped and run again.
   */
  #unroll(): boolean {
    const chain = [this as Derived];
    const inChain = new Set(chain);
    const watchers: Watcher[] = [];
    isUnrolling = true;
    version++;
    try {
      for (;;) {
        const deeper: Derived = tooDeep!;
        tooDeep = undefined;
        if (inChain.has(deeper) || chain.length > LONGEST) {
          this.flags = MUTABLE | (this.flags & (HOT | COLD)) | LOOP | BAD;
          const problem = inChain.has(deeper) ? `This depends on itself: ${describe(deeper)} → … → ${describe(deeper)}.`
            : `What ${describe(this)} depends on never ends.`;
          return this.#keep(new Failure(new Error(problem)), changedLast);
        }
        chain.push(deeper);
        inChain.add(deeper);
        while (!tooDeep) {
          const next = chain.at(-1)!;
          if (next === this) {
            const hasChanged = this.#workOut();
            if (!tooDeep) return hasChanged;
            break;
          }
          const watcher = new Watcher();
          watchers.push(watcher);
          if (this.flags & COLD) watcher.flags |= COLD;
          try {
            watcher.track(() => bring(next));
          } catch (error) {
            if (error !== TOO_DEEP) throw error;
          }
          if (!tooDeep) inChain.delete(chain.pop()!);
        }
      }
    } finally {
      tooDeep = undefined;
      isUnrolling = false;
      for (const watcher of watchers) watcher.stop();
    }
  }

  override unwatched(): void {
    this.flags = MUTABLE | COLD;
    this.#version = -1;
    this.depsTail = undefined;
    forgetOld(this);
  }
}

/**
 * What values will be if nothing happens but that the time goes on. It reads them at one moment after the other, and each
 * time it finds out which one is the next where something may be different.
 */
export class Foresight {
  /** The moment that it looks at. */
  at: number;
  /** The next one that is worth a look. */
  #next = Infinity;
  #now = new Map<Value, unknown>();
  /** What each value was at the last of the moments before that it was needed for. */
  readonly #last = new Map<Value, { readonly content: unknown; readonly at: number }>();
  readonly #changedAt = new Map<Value, number>();

  constructor(at: number) {
    this.at = at;
  }

  goOn(): number {
    for (const [value, content] of this.#now) this.#last.set(value, { content, at: this.at });
    [this.at, this.#next, this.#now] = [this.#next, Infinity, new Map()];
    return this.at;
  }

  last(value: Value): { readonly content: unknown; readonly at: number } | undefined {
    return this.#last.get(value);
  }

  /** Something may be different from this moment on, if it isn't over yet. Says whether it is. */
  comes(at: number): boolean {
    if (at <= this.at) return true;
    this.#next = Math.min(this.#next, at);
    return false;
  }

  look(value: Value): unknown {
    if (this.#now.has(value)) return this.#now.get(value);
    const content = value instanceof Derived && !value.remembers ? value.foresee() : this.#really(value);
    this.#now.set(value, content);
    const last = this.#last.get(value);
    if (last && !same(last.content, content)) this.#changedAt.set(value, this.at);
    return content;
  }

  /** As it is now. Whoever looks into the future hears when that changes. */
  #really(value: Value): unknown {
    const content = lookReally(value);
    return value instanceof Source && value.ahead ? value.ahead(content, this) : content;
  }

  changedAt(value: Value): number {
    return this.#changedAt.get(value) ?? (lookReally(value), value.changedAt);
  }
}
let foresight: Foresight | undefined;

function lookReally(value: Value): unknown {
  const outer = foresight;
  foresight = undefined;
  try {
    bring(value);
    return value.content;
  } finally {
    foresight = outer;
  }
}

/**
 * Looks at a value at each moment until then where it may be different, but not at more than `most`, and not at any after
 * `see` has said that it's enough. Gives back the first one after the beginning.
 */
export function foresee(from: number, until: number, most: number, value: Value, see: (content: unknown, at: number) => boolean): number {
  const outer = foresight;
  const ahead = new Foresight(from);
  foresight = ahead;
  let first = Infinity;
  try {
    for (let count = 0; count < most && ahead.at <= until; count++) {
      const isEnough = see(ahead.look(value), ahead.at);
      const next = ahead.goOn();
      if (!count) first = next;
      if (isEnough) break;
    }
  } finally {
    foresight = outer;
  }
  return first;
}

/** This moment, or in a look into the future the one that it's about. */
export const now = (): number => foresight?.at ?? Date.now();
/** See `Foresight.comes`. Undefined if this isn't a look into the future. */
export const comes = (at: number): boolean | undefined => foresight?.comes(at);
/** When a value has become what it is. Whoever asks has read it. */
export const changedAt = (value: Value): number => foresight?.changedAt(value) ?? value.changedAt;

let ages = 0;

/** Calls `look` each time that a value has changed. */
export class Watcher implements ReactiveNode {
  /** Whoever was there first hears about a change first. */
  readonly age = ++ages;
  flags = WATCHING;
  deps: Link | undefined = undefined;
  depsTail: Link | undefined = undefined;

  constructor(look?: () => void) {
    if (look) this.look = look;
  }

  look(): void {}

  check(): void {
    const { flags } = this;
    if (!flags) return;
    const hasChanged = flags & DIRTY || (flags & PENDING && checkDirty(this.deps!, this));
    this.flags = WATCHING;
    if (hasChanged) this.look();
  }

  stop(): void {
    this.flags = 0;
    this.depsTail = undefined;
    forgetOld(this);
  }

  /** Runs something and watches every value that it reads right away. */
  track<T>(work: () => T): T {
    const outer = tracking;
    const outerNewest = newest;
    tracking = this;
    this.depsTail = undefined;
    this.flags = (this.flags & COLD) | WATCHING | RUNNING;
    round++;
    try {
      return work();
    } finally {
      tracking = outer;
      newest = outerNewest;
      if (this.flags) this.flags = WATCHING;
      else this.depsTail = undefined;
      forgetOld(this);
    }
  }
}

/** Watches a single value. In a batch, `see` may also be called for a value that has changed and then changed back. */
export abstract class ValueWatcher extends Watcher {
  readonly value: Value;

  constructor(value: Value) {
    super();
    this.value = value;
    const outer = tracking;
    const outerNewest = newest;
    tracking = this;
    round++;
    bring(value);
    tracking = outer;
    newest = outerNewest;
  }

  override look(): void {
    // Whoever has read the value in the middle of a batch has brought it up to date for that moment only.
    bring(this.value);
    this.see(this.value.content);
  }

  abstract see(content: unknown): void;
}

/** Unlinks what the last run didn't read again. */
function forgetOld(node: ReactiveNode): void {
  let old = node.depsTail ? node.depsTail.nextDep : node.deps;
  while (old) old = unlink(old, node);
}

/** The values that `to` was found through, starting with `from`. */
function wayTo(to: Value, from: Value | undefined): Value[] {
  const before = new Map<Value, Value | undefined>();
  if (from && from !== to) before.set(from, undefined);
  for (const value of before.keys()) {
    for (let dep = value.deps; dep; dep = dep.nextDep) {
      const next = dep.dep as Value;
      if (next === to) {
        const way: Value[] = [];
        for (let step: Value | undefined = value; step; step = before.get(step)) way.unshift(step);
        return way;
      }
      if (!before.has(next)) before.set(next, value);
    }
  }
  return [];
}

function refresh(value: Value): void {
  const { flags } = value;
  if (flags & DIRTY || (flags & PENDING && checkDirty(value.deps!, value))) {
    if (value.update() && value.subs) shallowPropagate(value.subs);
  } else if (flags & PENDING) {
    value.flags = flags & ~PENDING;
  }
}

/** Brings a value up to date. Whatever is being worked out depends on it from now on. */
function bring(value: Value): void {
  const { flags } = value;
  if (flags !== MUTABLE && flags !== (MUTABLE | HOT)) {
    asked[running.length] = value;
    if (flags & (COLD | LOOP | RUNNING)) (value as Derived).prepare();
    else if (flags & (DIRTY | PENDING)) refresh(value);
    asked[running.length] = undefined;
  }
  if (!tracking) return;
  if (value.changedAt > newest) newest = value.changedAt;
  if (!(tracking.flags & COLD)) link(value, tracking, round);
  else if (value.flags & VOLATILE) tracking.flags |= VOLATILE;
}

export function read(value: Value): unknown {
  if (foresight) {
    const content = foresight.look(value);
    if (content instanceof Failure) throw content.error;
    if (content === unknown) throw STILL_UNKNOWN;
    return content;
  }
  bring(value);
  return value.flags & BAD ? fail(value) : value.content;
}

/** Reads the content as it is, also if it is unknown or a failure. */
export function look(value: Value): unknown {
  if (foresight) return foresight.look(value);
  bring(value);
  return value.content;
}

function fail(value: Value): never {
  if (value.content instanceof Failure) throw value.content.error;
  if (tracking || running.length) throw STILL_UNKNOWN;
  throw new UnknownValueError(`${describe(value)} is still unknown. Use ifUnknown(…) to say what counts until then.`);
}

/** Whether something is being worked out or watched that depends on what is read now. */
export const depends = (): boolean => tracking !== undefined;

/**
 * Whether something is watching what is being worked out. If not, the result only counts for this moment, because nobody
 * would hear about it when the time comes.
 */
export function isWatched(): boolean {
  if (!tracking) return false;
  if (!(tracking.flags & COLD)) return true;
  tracking.flags |= VOLATILE;
  return false;
}

/** Finds what can't be a result, because the function of a computed is easy to get wrong in these two ways. */
function usable(content: unknown): unknown {
  if (typeof content === "function" && valueOf(content)) {
    throw new TypeError(`The result is ${describe(valueOf(content)!)} itself. Write () after it to get its value.`);
  }
  if (typeof (content as PromiseLike<unknown> | null)?.then === "function") {
    throw new TypeError("A computed can't wait for something. Use loaded for that.");
  }
  return content;
}

const isSameFailure = (one: unknown, other: unknown) =>
  one instanceof Failure && other instanceof Failure && String(one.error) === String(other.error);

/** Where the function that people call keeps the value behind it. */
export const NODE = Symbol("node");
export const valueOf = (accessor: unknown) => (accessor as { [NODE]?: Value })[NODE];

export const describe = (value: Value) => (value.label ? `“${value.label}”` : "a value without a label");

/** A computed only says what something is. If it could change anything, the result would depend on who asks and when. */
export function refuseInComputed(what: string): void {
  if (running.length) throw new Error(`${what} can't be used while ${describe(running.at(-1)!)} is worked out. Use whenever for that.`);
}

/** Reads values without depending on them. */
export function untracked<T>(work: () => T): T {
  const outer = tracking;
  tracking = undefined;
  try {
    return work();
  } finally {
    tracking = outer;
  }
}

/** Changes several values as one step: everything that depends on them sees only the end. */
export function batch<T>(work: () => T): T {
  batches++;
  try {
    return work();
  } finally {
    batches--;
    settle();
  }
}

/** Whether several changes are being made that count as one. */
export const isInBatch = (): boolean => batches > 0;

/** Lets something run after the current change, one after the other. */
export function enqueue(action: () => void): void {
  actions.push(action);
}

/**
 * Runs everything that a change leads to: first those who watch find out, in the order in which they started to, and then the
 * actions run one after the other, each of them as one step.
 */
export function settle(): void {
  if (batches || isSettling || running.length || !(watchers.length || actions.length)) return;
  const outer = tracking;
  tracking = undefined;
  isSettling = true;
  change++;
  for (let acted = 0; watchers.length || acted < actions.length;) {
    // What goes wrong in one of them must not keep the others from running.
    if (watchers.length) {
      const found = watchers;
      watchers = [];
      if (found.length > 1) found.sort((one, other) => one.age - other.age);
      for (const watcher of found) {
        try {
          watcher.check();
        } catch (error) {
          report(error);
        }
      }
    } else {
      try {
        actions[acted++]!();
      } catch (error) {
        report(error);
      }
    }
  }
  actions = [];
  isSettling = false;
  tracking = outer;
}
