import { isCancelled, report } from "./errors.ts";
import { batch, enqueue, Failure, refuseInComputed, settle, Source, unknown, UnknownValueError, Watcher } from "./graph.ts";
import { currentRun, DISPOSE, Run, within, type Cancellable, type Holder, type RunContext } from "./runs.ts";
import { accessor, observable, readable, type Computed, type ValueOptions } from "./values.ts";

const LOADER = Symbol("loader");

export interface LoadedOptions extends ValueOptions {
  signal?: AbortSignal;
}

/** A value that takes time to get. It is unknown until it is there for the first time. */
export interface Loaded<T> extends Computed<T> {
  readonly isLoading: Computed<boolean>;
  /** Loads it again, for example after an error. */
  reload(): void;
  /** Stops loading it. The value stays as it is. */
  cancel(): void;
  [Symbol.dispose](): void;
}

class Loader implements Cancellable, Holder {
  readonly value: Source;
  readonly isLoading = observable(false);
  readonly #work: (context: RunContext) => PromiseLike<unknown>;
  readonly #watcher = new Watcher(() => this.reload());
  readonly #signal: AbortSignal | undefined;
  readonly #outer = currentRun();
  readonly #onAbort = (): void => this.cancel();
  /** The latest one, also after it has ended, because what it has started ends with the next one. */
  #run: Run | undefined = undefined;
  #isPlanned = false;
  #isOver = false;

  constructor(work: (context: RunContext) => PromiseLike<unknown>, { label, signal }: LoadedOptions) {
    this.value = new Source(unknown, label);
    this.#work = work;
    this.#signal = signal;
    if (signal?.aborted || this.#outer?.isCancelled) {
      this.#isOver = true;
      return;
    }
    signal?.addEventListener("abort", this.#onAbort);
    this.#outer?.add(this);
    this.reload();
  }

  reload(): void {
    if (this.#isOver || this.#isPlanned) return;
    this.#isPlanned = true;
    enqueue(() => {
      this.#isPlanned = false;
      if (!this.#isOver) this.#load();
    });
    settle();
  }

  hold(): void {}
  letGo(): void {}

  keeps(run: Run): boolean {
    return run === this.#run && !this.#isOver;
  }

  cancel(): void {
    if (this.#isOver) return;
    this.#isOver = true;
    this.#watcher.stop();
    this.#signal?.removeEventListener("abort", this.#onAbort);
    this.#outer?.remove(this);
    this.#run?.cancel();
    this.isLoading.set(false);
  }

  #load(): void {
    this.#run?.cancel();
    const run = (this.#run = new Run(this, this.#outer));
    this.isLoading.set(true);
    const end = (content: unknown, error?: unknown) => {
      run.end(this.value.label ? `“${this.value.label}”` : "what loads a value", undefined, true);
      if (!this.keeps(run)) return error === undefined || isCancelled(error) ? undefined : report(error);
      batch(() => {
        this.value.set(content);
        this.isLoading.set(false);
      });
    };
    const fail = (error: unknown) => end(error instanceof UnknownValueError ? unknown : new Failure(error), error);
    let result: PromiseLike<unknown>;
    try {
      result = this.#watcher.track(() => within(run, () => this.#work(run)));
    } catch (error) {
      return fail(error);
    }
    Promise.resolve(result).then((content) => end(content), fail);
  }
}

interface WithLoader {
  [LOADER]: Loader;
}

const loadable = {
  __proto__: readable,

  get isLoading() {
    return (this as unknown as WithLoader)[LOADER].isLoading;
  },

  reload(this: WithLoader) {
    this[LOADER].reload();
  },

  cancel(this: WithLoader) {
    this[LOADER].cancel();
  },

  [DISPOSE](this: WithLoader) {
    this[LOADER].cancel();
  },
};

/**
 * Makes a value that takes time to get, such as an answer from the internet:
 *
 *     const weather = loaded(async ({ signal }) => {
 *       const answer = await fetch(`/weather/${city()}`, { signal });
 *       return answer.json();
 *     });
 *
 * It loads again whenever something changes that the function reads before its first `await`, here `city`, and cancels what
 * it was loading before. Until the new value is there, it keeps the old one.
 */
export function loaded<T>(work: (context: RunContext) => PromiseLike<T>, options: LoadedOptions = {}): Loaded<T> {
  refuseInComputed("loaded");
  const loader = new Loader(work, options);
  const value = accessor(loader.value, loadable) as unknown as Loaded<T> & WithLoader;
  value[LOADER] = loader;
  return value;
}
