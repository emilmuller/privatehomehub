import { OwnEvent, type Event } from "./events.ts";
import { batch, depends, isWatched, look, refuseInComputed, Source } from "./graph.ts";
import { freeze, same } from "./same.ts";

const MISSING = Symbol("missing");

interface CollectionOptions {
  /** What people see for this, for example in an app. */
  label?: string;
}

/** Knows who depends on which key of a map or set. A key takes up space here only while something depends on it. */
class Dependents<K> {
  readonly changed: OwnEvent;
  /** Changes when a key is added or deleted. */
  readonly #keys: Source;
  /** Changes with everything. */
  readonly #all: Source;
  readonly #each = new Map<K, Source>();
  readonly #label: string | undefined;

  constructor(label: string | undefined) {
    this.#label = label;
    this.#keys = new Source(0, label);
    this.#all = new Source(0, label);
    this.changed = new OwnEvent(label);
  }

  onKey(key: K, content: unknown): void {
    if (!depends()) return;
    // Nobody hears about it if this key changes, so it has to be read again after any change.
    if (!isWatched()) return void look(this.#all);
    let source = this.#each.get(key);
    if (!source) {
      source = new Source(content, this.#label && `${this.#label}: ${String(key)}`);
      source.unwatched = () => void this.#each.delete(key);
      this.#each.set(key, source);
    }
    look(source);
  }

  onKeys(): void {
    look(this.#keys);
  }

  onAll(): void {
    look(this.#all);
  }

  tell(key: K, content: unknown, isOther: boolean): void {
    batch(() => {
      this.#each.get(key)?.set(content);
      if (isOther) count(this.#keys);
      count(this.#all);
      this.changed.fire(key as never);
    });
  }
}

const count = (source: Source) => source.set((source.latest as number) + 1);

/**
 * A `Map` that computeds can depend on. Reading a key depends on this key alone, so a change to another one costs nothing:
 *
 *     const prices = observableMap([["milk", 20]]);
 *     const milk = computed(() => prices.get("milk"));
 */
export class ObservableMap<K, V> extends Map<K, V> {
  readonly #dependents: Dependents<K>;

  constructor(entries: Iterable<readonly [K, V]> = [], options: CollectionOptions = {}) {
    super();
    this.#dependents = new Dependents(options.label);
    for (const [key, value] of entries) super.set(key, freeze(value));
  }

  /** Happens for each key that was added, deleted or has a new value. It comes with the key. */
  get changed(): Event<K> {
    return this.#dependents.changed as unknown as Event<K>;
  }

  override get size(): number {
    this.#dependents?.onKeys();
    return super.size;
  }

  override get(key: K): V | undefined {
    const value = super.get(key);
    this.#dependents.onKey(key, value === undefined && !super.has(key) ? MISSING : value);
    return value;
  }

  override has(key: K): boolean {
    this.get(key);
    return super.has(key);
  }

  override set(key: K, value: V): this {
    refuseInComputed("set");
    const isNew = !super.has(key);
    if (isNew || !same(super.get(key), value)) {
      super.set(key, freeze(value));
      this.#dependents.tell(key, value, isNew);
    }
    return this;
  }

  override delete(key: K): boolean {
    refuseInComputed("delete");
    const wasThere = super.delete(key);
    if (wasThere) this.#dependents.tell(key, MISSING, true);
    return wasThere;
  }

  override clear(): void {
    batch(() => {
      for (const key of [...super.keys()]) this.delete(key);
    });
  }

  override keys(): MapIterator<K> {
    this.#dependents.onKeys();
    return super.keys();
  }

  override values(): MapIterator<V> {
    this.#dependents.onAll();
    return super.values();
  }

  override entries(): MapIterator<[K, V]> {
    this.#dependents.onAll();
    return super.entries();
  }

  override [Symbol.iterator](): MapIterator<[K, V]> {
    return this.entries();
  }

  override forEach(work: (value: V, key: K, map: Map<K, V>) => void, self?: unknown): void {
    this.#dependents.onAll();
    super.forEach(work, self);
  }
}

/** A `Set` that computeds can depend on. `has` depends on this one value alone. */
export class ObservableSet<T> extends Set<T> {
  readonly #dependents: Dependents<T>;

  constructor(values: Iterable<T> = [], options: CollectionOptions = {}) {
    super();
    this.#dependents = new Dependents(options.label);
    for (const value of values) super.add(value);
  }

  /** Happens for each value that was added or deleted, and comes with it. */
  get changed(): Event<T> {
    return this.#dependents.changed as unknown as Event<T>;
  }

  override get size(): number {
    this.#dependents?.onKeys();
    return super.size;
  }

  override has(value: T): boolean {
    const isThere = super.has(value);
    this.#dependents.onKey(value, isThere);
    return isThere;
  }

  override add(value: T): this {
    refuseInComputed("add");
    if (!super.has(value)) {
      super.add(value);
      this.#dependents.tell(value, true, true);
    }
    return this;
  }

  override delete(value: T): boolean {
    refuseInComputed("delete");
    const wasThere = super.delete(value);
    if (wasThere) this.#dependents.tell(value, false, true);
    return wasThere;
  }

  override clear(): void {
    batch(() => {
      for (const value of [...super.values()]) this.delete(value);
    });
  }

  override keys(): SetIterator<T> {
    return this.values();
  }

  override values(): SetIterator<T> {
    this.#dependents.onKeys();
    return super.values();
  }

  override entries(): SetIterator<[T, T]> {
    this.#dependents.onKeys();
    return super.entries();
  }

  override [Symbol.iterator](): SetIterator<T> {
    return this.values();
  }

  override forEach(work: (value: T, same: T, set: Set<T>) => void, self?: unknown): void {
    this.#dependents.onKeys();
    super.forEach(work, self);
  }
}

// These read the set without its iterator, so they have to be told apart. Older engines don't have them.
for (const name of [
  "union", "intersection", "difference", "symmetricDifference", "isSubsetOf", "isSupersetOf", "isDisjointFrom",
]) {
  const method = (Set.prototype as unknown as Record<string, (...given: unknown[]) => unknown>)[name];
  if (!method) continue;
  Object.defineProperty(ObservableSet.prototype, name, {
    configurable: true,
    writable: true,
    value(this: ObservableSet<unknown>, ...given: unknown[]) {
      void this.size;
      return method.apply(this, given);
    },
  });
}

export function observableMap<K, V>(entries?: Iterable<readonly [K, V]>, options?: CollectionOptions): ObservableMap<K, V> {
  return new ObservableMap(entries, options);
}

export function observableSet<T>(values?: Iterable<T>, options?: CollectionOptions): ObservableSet<T> {
  return new ObservableSet(values, options);
}
