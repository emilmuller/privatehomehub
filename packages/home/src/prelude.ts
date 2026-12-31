// What every browser has and a small engine doesn't.

import { host } from "./host.ts";

type OnAbort = (event: { type: "abort" }) => void;

class Signal {
  aborted = false;
  reason: unknown = undefined;
  readonly #listeners = new Set<OnAbort>();

  addEventListener(type: string, listener: OnAbort): void {
    if (type === "abort") this.#listeners.add(listener);
  }

  removeEventListener(_type: string, listener: OnAbort): void {
    this.#listeners.delete(listener);
  }

  throwIfAborted(): void {
    if (this.aborted) throw this.reason;
  }

  /** Only for the controller. */
  end(reason: unknown): void {
    this.aborted = true;
    this.reason = reason;
    for (const listener of [...this.#listeners]) listener({ type: "abort" });
    this.#listeners.clear();
  }
}

class Controller {
  readonly signal = new Signal();

  abort(reason: unknown = Object.assign(new Error("This was cancelled."), { name: "AbortError" })): void {
    if (!this.signal.aborted) this.signal.end(reason);
  }
}

/** What `setTimeout` still has to do. */
const timers = new Map<number, () => void>();
let last = 0;

/** It's time for something that `setTimeout` was asked for. */
export function wake(id: number): void {
  const work = timers.get(id);
  timers.delete(id);
  work?.();
}

const global = globalThis as unknown as Record<string, unknown>;
global["AbortSignal"] ??= Signal;
global["AbortController"] ??= Controller;
global["queueMicrotask"] ??= (work: () => void) => void Promise.resolve().then(work);
global["setTimeout"] ??= (work: (...given: unknown[]) => void, time = 0, ...given: unknown[]) => {
  timers.set(++last, () => work(...given));
  host().wait(last, Math.max(0, Number(time) || 0));
  return last;
};
global["clearTimeout"] ??= (id: number | undefined) => {
  if (id !== undefined && timers.delete(id)) host().unwait(id);
};
