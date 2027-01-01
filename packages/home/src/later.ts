// What is planned for a value of the home's own, and what will become of it: the plan, and the rules that keep it equal to
// something else. So a thermostat can begin to heat before it's time.

import { unknown } from "../../observable/src/index.ts";
import { Derived, enqueue, Failure, look, same, settle, Source, Timer, type Foresight, type Stoppable, type Value } from "../../observable/src/inside.ts";
import { setByHand } from "./state.ts";
import { pack, unpack } from "./units.ts";

/** A value that is set at a later time. */
export interface Planned<T> {
  readonly at: Date;
  readonly value: T;
}

/** A `keep` of a value. */
export interface Keeper {
  readonly wanted: Value;
  readonly priority: "high" | "low" | undefined;
}
const RANKS = ["high", undefined, "low"];
const isSomething = (wish: unknown) => wish !== undefined && wish !== unknown && !(wish instanceof Failure);

/** The time is in milliseconds, so that two of them can be compared. */
export interface Plan {
  readonly at: number;
  readonly value: unknown;
}
/** Nobody plans more than this for one value, so this many are a mistake in the code. */
const MOST = 100;

/** What is known about the future of one value. */
export class Later implements Stoppable {
  readonly #value: Source;
  /** In the order of the time. */
  readonly #plans = new Source([], undefined);
  readonly #keepers = new Source([], undefined);
  /** What the first of them wants that wants something. */
  readonly #wish = new Derived(() => (look(this.#keepers) as Keeper[]).map(({ wanted }) => look(wanted)).find(isSomething), undefined);
  #timer: Timer | undefined;

  constructor(value: Source) {
    this.#value = value;
  }

  /** As a value that others can depend on. */
  get plans(): Value {
    return this.#plans;
  }

  get #known(): readonly Plan[] {
    return this.#plans.latest as readonly Plan[];
  }

  /** At the same time, the newer one counts. */
  add(plan: Plan): void {
    const others = this.#known.filter(({ at }) => at !== plan.at);
    if (others.length >= MOST) throw new RangeError(`There are ${MOST} plans for this already. Cancel them before you plan more.`);
    this.set([...others, plan].sort((one, other) => one.at - other.at));
  }

  /** The one at this time, or all. */
  cancel(at?: number): void {
    this.set(at === undefined ? [] : this.#known.filter((plan) => plan.at !== at));
  }

  set(plans: readonly Plan[]): void {
    this.#timer?.stop();
    this.#timer = undefined;
    this.#plans.set(plans);
    savers.get(this.#value)?.(plans.length ? plans.map(({ at, value }) => ({ at, value: pack(value) })) : undefined);
    const [first] = plans;
    if (!first) return;
    this.#timer = new Timer(Math.max(0, first.at - Date.now()), () => {
      enqueue(() => {
        // After a break, only the last of several counts.
        const due = this.#known.filter(({ at }) => at <= Math.max(Date.now(), first.at)).at(-1)!;
        this.set(this.#known.filter(({ at }) => at > due.at));
        if (!setByHand(this.#value, due.value)) this.#value.set(due.value);
      });
      settle();
    });
  }

  keptBy(keeper: Keeper): Stoppable {
    const change = (keepers: readonly Keeper[]) => this.#keepers.set([...keepers].sort((one, other) => RANKS.indexOf(one.priority) - RANKS.indexOf(other.priority)));
    change([...(this.#keepers.latest as Keeper[]), keeper]);
    return { stop: () => change((this.#keepers.latest as Keeper[]).filter((one) => one !== keeper)) };
  }

  /**
   * What is now stays until a plan is due or a rule wants something else. Until then, it may be what somebody has set by
   * hand, which also holds until the next change.
   */
  ahead(content: unknown, foresight: Foresight): unknown {
    const due = (foresight.look(this.#plans) as readonly Plan[]).filter(({ at }) => foresight.comes(at)).at(-1);
    const wish = foresight.look(this.#wish);
    const [last, lastWish] = [foresight.last(this.#value), foresight.last(this.#wish)];
    if (!last) return due ? due.value : content;
    if (due && last.at < due.at) return due.value;
    return isSomething(wish) && lastWish && !same(wish, lastWish.content) ? wish : last.content;
  }

  stop(): void {
    this.#timer?.stop();
  }
}

const laters = new WeakMap<Value, Later>();
const savers = new WeakMap<Value, (saved: unknown) => void>();

/** Everything about the future of this value, which begins to be known with this. */
export function laterOf(value: Source): Later {
  let found = laters.get(value);
  if (!found) laters.set(value, (found = new Later(value)));
  return found;
}

/** Whoever looks ahead at this value counts with what is known, and hears of plans and rules that come later. */
export function looksAhead(value: Source): void {
  value.ahead = (content, foresight) => laterOf(value).ahead(content, foresight);
}

/** Goes on with what was planned before the last restart, and keeps what is planned from now on over the next one. */
export function goOn(value: Source, was: unknown, fits: (value: unknown) => boolean, save: (saved: unknown) => void): Stoppable {
  savers.set(value, save);
  const plans = (Array.isArray(was) ? was : []).map(({ at, value }: { at: number; value: unknown }) => ({ at, value: unpack(value) }));
  const fitting = plans.filter(({ value }) => value !== undefined && fits(value));
  if (fitting.length) laterOf(value).set(fitting);
  else if (was !== undefined) save(undefined);
  return { stop: () => laters.get(value)?.stop() };
}
