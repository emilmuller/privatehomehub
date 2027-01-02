// A state of a device that is always equal to something else.

import type { Subscription, Time, Unknown } from "../../observable/src/index.ts";
import {
  change, changesOf, currentRun, Derived, enqueue, Failure, refuseInComputed, report, settle, Source, ValueWatcher, valueOf, type Cancellable, type Stoppable, type Value,
} from "../../observable/src/inside.ts";
import { milliseconds } from "../../observable/src/time.ts";
import { sinceMidnight, type TimeOfDay } from "./clock.ts";
import { currentFile, fileAt } from "./file.ts";
import { host } from "./host.ts";
import { laterOf } from "./later.ts";
import { claimOf, isVirtual } from "./state.ts";

const MOST_IN_A_ROW = 1000;
/** Of what it will want, so much is enough to know which of several rules decides next. */
const CHANGES_AHEAD = 6;
const DAY = milliseconds("24 h");

export interface Keep extends Subscription {
  readonly label: string | undefined;
}

export interface KeepOptions {
  /** What people see for this in the app. */
  label?: string;
  /**
   * How long it holds when somebody sets the device by hand to something else, or another automation does that once, such as
   * with `lamp.turnOff()`: for a time such as `"3 h"`, until a time of the day such as `"04:00"`, or until the result here
   * changes. The app shows it. Usually 3 hours for heating, until 04:00 for a lamp that was turned on, and until the next
   * change for one that was turned off and for blinds.
   */
  byHand?: Time | TimeOfDay | "next change";
  /**
   * Who decides when several automations want something else for the same device. With `"high"`, this comes before all
   * others, and before what they do once, such as `lamp.turnOff()`. With `"low"`, all others come first. Among equals, the
   * older automation decides. What somebody sets by hand always comes first.
   */
  priority?: "high" | "low";
  /**
   * For a heater, and whatever else must not stay on when nobody controls it. Only for `isOn`. The device goes off when
   * the rule can't tell for 15 minutes what it should do, for example because a sensor doesn't answer. And it turns itself
   * off within half an hour after the hub has stopped, lost the connection to it, or the automation doesn't work any more.
   * As soon as everything works again, the rule decides again. Most plugs and lamps can turn themselves off. If one can't,
   * the hub says so.
   */
  failSafe?: "off";
}

function howLong(byHand: NonNullable<KeepOptions["byHand"]>): number | string {
  if (byHand === "next change") return byHand;
  if (byHand.includes(" ")) return milliseconds(byHand as Time);
  sinceMidnight(byHand as TimeOfDay);
  return byHand;
}

/** Something whose state can be kept: a state of a device, or a value of the home's own. */
interface Keepable<T> {
  (): T;
  set(value: T): void;
}

let claims = 0;

export class OwnKeep implements Keep, Cancellable {
  readonly label: string | undefined;
  /** What it sets. */
  readonly state: unknown;
  readonly wanted: Value;
  /** What the host knows it by, if it decides about a real device. */
  readonly claim: number | undefined;
  readonly #watcher: Watcher;
  readonly #letGo: () => void;
  /** Others who look ahead count with this. */
  readonly #ahead: Stoppable | undefined;
  /** Tells the host what this will want. */
  readonly #comes: Watcher | undefined;
  readonly priority: KeepOptions["priority"];
  readonly #outer = currentRun();
  readonly #file = currentFile();

  constructor(state: Keepable<never>, wanted: () => unknown, { label, byHand, priority, failSafe }: KeepOptions) {
    refuseInComputed("keep");
    this.label = label;
    this.state = state;
    this.priority = priority;
    this.wanted = valueOf(wanted) ?? new Derived(wanted, label);
    const claim = claimOf(state, this.#file?.name);
    const at = fileAt(new Error().stack);
    let tell: (value: unknown, isKnown: boolean) => void;
    if (priority && !claim) throw new Error("priority is not for what this file makes itself");
    if (failSafe && (claim?.state !== "isOn" || isVirtual(state))) throw new Error("failSafe is only for the isOn of a device that is not virtual");
    if (claim) {
      const id = (this.claim = ++claims);
      const of = { file: this.#file?.name ?? "", ...(at && { at }), row: claim.row, state: claim.state, ...(byHand && { byHand: howLong(byHand) }), ...(priority && { priority }), ...(failSafe && { failSafe }) };
      tell = (value, isKnown) => host().claim(id, of, !isKnown ? undefined : value === undefined ? null : claim.order(value));
      this.#letGo = () => host().letGo(id);
      if (host().comes) {
        const changes = changesOf(this.wanted, DAY, CHANGES_AHEAD);
        const coming = () => changes().map(({ at, value }) => ({ at, wanted: value === undefined ? null : claim.order(value) }));
        let isNone = true;
        this.#comes = new Watcher(new Derived(coming, undefined), (known) => {
          const all = (known ?? []) as ReturnType<typeof coming>;
          // Most rules only wait for something to happen.
          if (!isNone || all.length) host().comes!(id, all);
          isNone = !all.length;
        });
      }
    } else {
      tell = (value) => value !== undefined && (state.set as (value: unknown) => void)(value);
      this.#letGo = () => {};
    }
    this.#watcher = new Watcher(this.wanted, tell);
    const node = valueOf(state);
    if ("setAt" in state && node instanceof Source) this.#ahead = laterOf(node).keptBy(this);
    this.#outer?.add(this);
    this.#file?.follow(this, at);
    // Not before everything around it is there.
    enqueue(() => {
      this.#watcher.start();
      this.#comes?.start();
    });
    settle();
  }

  cancel(): void {
    this.#watcher.stop();
    this.#comes?.stop();
    this.#ahead?.stop();
    this.#letGo();
    this.#outer?.remove(this);
    this.#file?.unfollow(this);
  }

  [Symbol.dispose](): void {
    this.cancel();
  }
}

class Watcher extends ValueWatcher {
  readonly #tell: (value: unknown, isKnown: boolean) => void;
  #isOver = false;
  #change = 0;
  #inARow = 0;

  constructor(value: Value, tell: (value: unknown, isKnown: boolean) => void) {
    super(value);
    this.#tell = tell;
  }

  start(): void {
    if (!this.#isOver) this.look();
  }

  see(now: unknown): void {
    if (this.#change !== change) [this.#change, this.#inARow] = [change, 0];
    if (++this.#inARow > MOST_IN_A_ROW) return report(new Error("What is kept changes what it depends on, so it was stopped until the next change."));
    if (now instanceof Failure) report(now.error);
    this.#tell(this.value.isGood ? now : undefined, this.value.isGood);
  }

  override stop(): void {
    this.#isOver = true;
    super.stop();
  }
}

/**
 * Keeps a state of a device equal to something else:
 *
 *     keep(lamp.isOn, () => hall.hasMotion() && sun.isDown());
 *
 * The device is told each time that the result changes. What somebody sets by hand comes first: it stays until the result is
 * the same or `undefined`, or until a time, see `byHand`. While the result is unknown or `undefined`, the device stays as it
 * is. If it wasn't reachable, it's told when it's back.
 */
export function keep<T>(state: Keepable<T>, wanted: () => NoInfer<T> | Unknown | undefined, options: KeepOptions = {}): Keep {
  return new OwnKeep(state as Keepable<never>, wanted, options);
}
