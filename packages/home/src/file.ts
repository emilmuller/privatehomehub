// A file with rules while it runs: what it has made, and the name of each part, so that everything is the same after a
// restart as before.

import { batch, scope, type Reaction, type Scope } from "../../observable/src/index.ts";
import { currentRun, report, ValueWatcher, type Past, type Stoppable, type Truth, type Value } from "../../observable/src/inside.ts";
import { host } from "./host.ts";
import type { Test } from "./tests.ts";
import { pack, unpack } from "./units.ts";

/** Something of a file that has a value and keeps it: an observable. */
export interface Kept {
  readonly node: Value;
  set(value: unknown): void;
  /** Whether the value can be one of this, such as one of the options of a mode. */
  fits(value: unknown): boolean;
  /** What is planned for it goes on with what was saved, and is saved from now on. */
  plan(saved: unknown, save: (plan: unknown) => void): Stoppable;
}

/** Something that a file has made and that has a name at home: a virtual device, or a value that people can set. */
export interface Resident {
  readonly file: File | undefined;
  /** The name behind `export const`, or what else tells it apart from the others in this file. */
  moveIn(key: string): void;
  /** For those that aren't exported. */
  readonly ownKey: string | undefined;
  /** Its values, by the names that they have in it. */
  parts(): Iterable<readonly [name: string, value: unknown]>;
  leave(): void;
}

/** What was saved the last time that the file ran. */
export interface Saved {
  readonly [name: string]: unknown;
}

class Saver extends ValueWatcher {
  readonly #save: (value: unknown) => void;

  constructor(value: Value, save: (value: unknown) => void) {
    super(value);
    this.#save = save;
  }

  see(now: unknown): void {
    this.#save(this.value.isGood ? now : undefined);
  }
}

/** A rule in a file: a `whenever`, a `once` or a `keep`. */
export interface Rule {
  readonly reaction: Reaction | { readonly label: string | undefined };
  /** Where in the code it is. */
  readonly at: string | undefined;
  /** How often it ran. */
  times: number;
  startedAt?: number;
  endedAt?: number;
  /** Why it failed the last time. */
  problem: string | undefined;
}

/** What modules of rules are called in the engine. The host gives them these names. */
export const RULES = "rules/";

/** The first place in the code of whoever uses this, and not in the code around it. */
export function fileAt(stack: string | undefined): string | undefined {
  return stack?.split("\n").map((line) => /rules\/[^\s()]+:\d+:\d+/.exec(line)?.[0]).find(Boolean);
}

const loaded = new Map<string, File>();
/** By the run that everything in a file comes from in the end. */
const byRoot = new WeakMap<object, File>();
let loading: File | undefined;

/** Which file and which rule does what is done right now. */
export function origin(): { file: string; at?: string } | undefined {
  const file = currentFile();
  if (!file) return undefined;
  for (let run = currentRun(); run; run = run.outer) {
    const rule = file.runs.get(run);
    if (rule) return { file: file.name, ...(rule.at && { at: rule.at }) };
  }
  return { file: file.name };
}

/** The file that the code belongs to that runs right now. */
export function currentFile(): File | undefined {
  const root = currentRun()?.root;
  return (root && byRoot.get(root)) ?? loading;
}

/** A file says what it should do when it starts, and not later. */
export function addTest(test: Test): void {
  if (!loading) throw new Error("A test has to be directly in the file, and not inside of a function.");
  loading.tests.push(test);
}

export class File {
  readonly name: string;
  readonly #saved: Saved;
  /** The version of the file. What has no name is only known by its place, and so only as long as nothing is different. */
  readonly #version: string;
  #scope: Scope | undefined = undefined;
  #kept: Kept[] | undefined = [];
  readonly #residents = new Set<Resident>();
  readonly #counts = new Map<string, number>();
  readonly #rules = new Map<object, Rule>();
  #mostRules = 64;
  /** Which rule a run is of. */
  readonly runs = new WeakMap<object, Rule>();
  /** What was saved and is still in the file. */
  readonly #used = new Set<string>();
  #savers: Saver[] = [];
  /** What files elsewhere use of it. */
  readonly #lent = new Set<string>();
  /** What ends with it. */
  readonly #ends: Stoppable[] = [];
  /** What it brings along to try itself out. */
  readonly tests: Test[] = [];
  /** What it gives to others, by name. */
  exports: Readonly<Record<string, unknown>> = {};

  constructor(name: string, version: string, saved: Saved) {
    this.name = name;
    this.#version = version;
    this.#saved = saved;
  }

  /** Runs the file. Whatever it wants to do at once waits until everything has the value from before. */
  start(evaluate: () => Readonly<Record<string, unknown>>): void {
    loaded.get(this.name)?.stop();
    loaded.set(this.name, this);
    try {
      this.#scope = scope(() => {
        const root = currentRun()?.root;
        if (root) byRoot.set(root, this);
        batch(() => {
          loading = this;
          try {
            this.exports = evaluate();
            this.#name();
          } finally {
            loading = undefined;
          }
        });
      });
    } catch (error) {
      this.stop();
      throw error;
    }
  }

  /** Ends everything in it. Code that waits goes on with its `finally`, and devices with their `dispose`. */
  stop(): void {
    this.#scope?.cancel();
    for (const saver of this.#savers) saver.stop();
    this.#savers = [];
    for (const resident of [...this.#residents]) resident.leave();
    for (const one of this.#ends.splice(0)) one.stop();
    if (loaded.get(this.name) === this) loaded.delete(this.name);
  }

  follow(reaction: Rule["reaction"], at: string | undefined): void {
    this.#rules.set(reaction, { reaction, at, times: 0, problem: undefined });
    if (this.#rules.size <= this.#mostRules) return;
    // Some rules make others each time that they run, and nobody says when one of those has ended.
    this.rules();
    this.#mostRules = Math.max(64, this.#rules.size * 2);
  }

  unfollow(reaction: Rule["reaction"]): void {
    this.#rules.delete(reaction);
  }

  ruleOf(reaction: Rule["reaction"]): Rule | undefined {
    return this.#rules.get(reaction);
  }

  /** Those that haven't ended. */
  rules(): Rule[] {
    for (const reaction of this.#rules.keys()) if ("state" in reaction && reaction.state === "ended") this.#rules.delete(reaction);
    return [...this.#rules.values()];
  }

  /** Whether a condition with this text was true when the file ended. Only for those that are there from the start on. */
  truthOf(text: string): Truth | undefined {
    if (loading !== this) return undefined;
    const name = this.#key(`?${hash(text)}`);
    this.#used.add(name);
    return { wasTrue: this.#saved[name] === true, note: (isTrue) => host().save(this.name, name, isTrue || undefined) };
  }

  /** Up to when everything has happened at times like this. Only for those that are there from the start on. */
  pastOf(text: string): Past | undefined {
    if (loading !== this) return undefined;
    const name = this.#key(`?${hash(text)}`);
    this.#used.add(name);
    const until = this.#saved[name];
    return { until: typeof until === "number" ? until : undefined, note: (until) => host().save(this.name, name, until) };
  }

  /** An observable that was made while the file started. Later ones are only there for a moment. */
  keep(kept: Kept): void {
    this.#kept?.push(kept);
  }

  /** Tells of each change of something that it exports, until it ends. */
  lend(name: string, value: Value, tell: (value: unknown) => void): void {
    if (this.#lent.has(name)) return;
    this.#lent.add(name);
    this.#savers.push(new Saver(value, tell));
  }

  add(resident: Resident): void {
    this.#residents.add(resident);
    // Somebody has made it later, for example when a button was pressed.
    if (!this.#kept) queueMicrotask(() => this.#residents.has(resident) && resident.moveIn(this.#key(resident.ownKey ?? "device")));
  }

  remove(resident: Resident): void {
    this.#residents.delete(resident);
  }

  /** The same key again gets a number. */
  #key(name: string): string {
    const count = (this.#counts.get(name) ?? 0) + 1;
    this.#counts.set(name, count);
    return count === 1 ? name : `${name} ${count}`;
  }

  #name(): void {
    const kept = this.#kept ?? [];
    this.#kept = undefined;
    const names = new Map<Value, string>();
    const keys = new Map<Resident, string>();
    for (const [name, value] of Object.entries(this.exports)) {
      const resident = residentOf(value);
      // Others can be passed on from another file, where they live.
      if (resident?.file !== this || keys.has(resident)) continue;
      this.#residents.add(resident);
      keys.set(resident, this.#key(name));
    }
    for (const resident of this.#residents) {
      const key = keys.get(resident) ?? this.#key(resident.ownKey ?? "device");
      keys.set(resident, key);
      for (const [part, value] of resident.parts()) {
        const node = kept.find((one) => isAccessorOf(value, one.node))?.node;
        if (node && !names.has(node)) names.set(node, part ? `${key}.${part}` : key);
      }
    }
    for (const [index, one] of kept.entries()) {
      const name = names.get(one.node) ?? `#${index} ${this.#version}`;
      this.#used.add(name);
      if (Object.hasOwn(this.#saved, name)) this.#restore(one, name);
      const plan = `${name} later`;
      this.#used.add(plan);
      this.#ends.push(one.plan(this.#saved[plan], (saved) => host().save(this.name, plan, saved)));
      this.#savers.push(new Saver(one.node, (value) => host().save(this.name, name, pack(value))));
    }
    for (const [resident, key] of keys) resident.moveIn(key);
    // What has a name can come back. Everything else belonged to code that is gone.
    for (const name of Object.keys(this.#saved)) if (/^[#?]/.test(name) && !this.#used.has(name)) host().save(this.name, name, undefined);
  }

  #restore(kept: Kept, name: string): void {
    try {
      const value = unpack(this.#saved[name]);
      if (value !== undefined && isOfSameKind(value, kept.node.content) && kept.fits(value)) kept.set(value);
    } catch (error) {
      // What was saved doesn't fit any more, so it begins with what the file says.
      report(error);
    }
  }
}

/** Somebody may have made a temperature out of what was a number. */
function isOfSameKind(value: unknown, first: unknown): boolean {
  if (typeof first === "symbol" || first === null || value === null) return true;
  if (typeof value !== typeof first) return false;
  return typeof value !== "object" || Object.getPrototypeOf(value) === Object.getPrototypeOf(first);
}

/** FNV-1a, which is short and enough to tell the conditions of one file apart. */
function hash(text: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index++) hash = Math.imul(hash ^ text.charCodeAt(index), 0x01000193);
  return (hash >>> 0).toString(36);
}

const residents = new WeakMap<object, Resident>();

/** Says what the value that people have in their code belongs to. */
export const register = (value: object, resident: Resident) => void residents.set(value, resident);
const residentOf = (value: unknown) => (value && (typeof value === "object" || typeof value === "function") ? residents.get(value) : undefined);

const isAccessorOf = (value: unknown, node: Value) => typeof value === "function" && node.accessor === value;

export const files = (): Iterable<File> => loaded.values();
