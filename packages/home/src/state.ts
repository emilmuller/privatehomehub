// What a device says and what can be set about it. Only the device decides what is true: a lamp is on when it has said so.
// What was asked of it in the meantime is next to that, for whoever has to show something at once.

import { unknown, untracked, type Readable } from "../../observable/src/index.ts";
import { accessor, NODE, readable, refuseInComputed, Source, type Accessor, type Value } from "../../observable/src/inside.ts";
import { origin } from "./file.ts";
import { host, type Command, type Row } from "./host.ts";

/** Something of a device that can be set, such as whether a lamp is on. */
export interface State<T> extends Readable<T> {
  /** Asks the device for this. The value changes when the device has said that it is so. */
  set(value: T): void;
  /** Like `set`, but goes on when the device has done it, and throws if it doesn't answer. */
  setAsync(value: T): Promise<void>;
  /** What it will be when everything that was asked for has arrived. Right for a button, and hardly ever for a rule. */
  expected(): T;
  /** Turns true into false, and false into true. */
  toggle(this: State<boolean>): void;
}

interface Asked {
  readonly id: number;
  readonly value: unknown;
}

/** One state of a real device. */
class Real {
  readonly said: Source;
  readonly asked = new Source(undefined, undefined);
  readonly row: string;
  readonly name: string;
  readonly order: (value: unknown) => Command;

  constructor(row: string, name: string, label: string, order: (value: unknown) => Command) {
    this.row = row;
    this.name = name;
    this.order = order;
    this.said = new Source(unknown, label);
  }

  sendAsync(value: unknown): Promise<void> {
    refuseInComputed("set");
    const id = ++orders;
    this.asked.set({ id, value } satisfies Asked);
    return new Promise((done, failed) => {
      waiting.set(id, { real: this, done, failed });
      host().order(id, this.row, this.order(value), origin());
    });
  }

  hear(id: number): void {
    if ((this.asked.content as Asked | undefined)?.id === id) this.asked.set(undefined);
  }
}

let orders = 0;
const waiting = new Map<number, { real: Real; done: () => void; failed: (error: Error) => void }>();
const reals = new WeakMap<Value, Real>();

/** A device has done what it was asked for, or not. */
export function answered(id: number, problem: string | undefined): void {
  const order = waiting.get(id);
  if (!order) return;
  waiting.delete(id);
  order.real.hear(id);
  if (problem === undefined) order.done();
  else order.failed(new Error(problem));
}

const realOf = (state: Accessor): Real => reals.get(state[NODE])!;
const pending = (real: Real): Asked | undefined => accessorOf(real.asked)() as Asked | undefined;
const accessors = new WeakMap<Source, () => unknown>();

/** Reads a source in a way that others can depend on. */
function accessorOf(source: Source): () => unknown {
  let found = accessors.get(source);
  if (!found) accessors.set(source, (found = accessor(source, readable)));
  return found;
}

const askable = {
  __proto__: readable,

  set(this: Accessor, value: unknown) {
    // The hub says at the device what went wrong. A rule that wants to know uses `setAsync`.
    realOf(this).sendAsync(value).catch(() => {});
  },

  setAsync(this: Accessor, value: unknown) {
    return realOf(this).sendAsync(value);
  },

  expected(this: Accessor) {
    const asked = pending(realOf(this));
    return asked ? asked.value : this();
  },

  toggle(this: Accessor & State<boolean>) {
    this.set(!untracked(() => this.expected()));
  },
};

/** A state of a real device, which `tell` brings up to date. */
export function realState(row: string, name: string, label: string, order: (value: unknown) => Command): { state: Accessor; tell(value: unknown, at?: number): void } {
  const real = new Real(row, name, label, order);
  reals.set(real.said, real);
  return { state: accessor(real.said, askable), tell: (value, at) => real.said.set(value, at) };
}

const rows = new WeakMap<Accessor, { row: string; state: string }>();
const pasts = new WeakMap<Accessor, { readonly row: string; from(row: Row): unknown }>();
/** Says how this value comes from a row, so that it can be found in the history. */
export const hasPast = (state: Accessor, row: string, from: (row: Row) => unknown): void => void pasts.set(state, { row, from });
export const pastOf = (state: Accessor): { readonly row: string; from(row: Row): unknown } | undefined => pasts.get(state);

/** Says which value of which row this is, so that an explanation can lead to the device. */
export function belongsTo(state: Accessor, row: string, name: string): void {
  rows.set(state, { row, state: name });
}
export const rowOf = (state: Accessor): { row: string; state: string } | undefined => rows.get(state);

interface Claimed {
  readonly row: string;
  readonly state: string;
  readonly order: (value: unknown) => Command;
}

/** What people can set of a virtual device, or a value of the home's own. */
const offered = new WeakMap<Value, Claimed & { readonly file: string }>();
export const offer = (state: Accessor, claimed: Claimed & { readonly file: string }): void => void offered.set(state[NODE], claimed);

/** Sets this value in the way that people do it, if they can. */
export function setByHand(value: Value, to: unknown): boolean {
  const own = offered.get(value);
  if (own) host().due(own.row, own.order(to));
  return own !== undefined;
}

/** Where others set this value. */
export function offeredAs(state: Accessor): { row: string; state: string } | undefined {
  const own = offered.get(state[NODE]);
  return own && { row: own.row, state: own.state };
}

export const isVirtual = (state: unknown): boolean => offered.has((state as Accessor)[NODE]);

/**
 * What the host has to know to keep this state equal to something. A file decides about what it has made itself, and that
 * needs no claim. For all others, a virtual device is like a real one: several can want something, and people come first.
 */
export function claimOf(state: unknown, file: string | undefined): Claimed | undefined {
  const node = (state as Partial<Accessor>)[NODE];
  if (!node) return undefined;
  const real = reals.get(node);
  if (real) return { row: real.row, state: real.name, order: real.order };
  const own = offered.get(node);
  return own && own.file !== file ? own : undefined;
}
