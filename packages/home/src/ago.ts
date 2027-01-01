// What a value of a device was some time ago. The hub has all of that in its history, and brings a day of it at a time.

import { computed, unknown, type Readable, type Time } from "../../observable/src/index.ts";
import { accessor, Alarm, milliseconds, NODE, now, readable, Source, type Accessor, type Value } from "../../observable/src/inside.ts";
import { host, type Row } from "./host.ts";
import { pastOf } from "./state.ts";

/** How a part of a device was in this time: each change with its moment, the first one at the beginning. */
interface Stretch {
  readonly from: number;
  readonly until: number;
  readonly rows: readonly (readonly [at: number, row: Row])[];
}

const DAY = 24 * 60 * 60 * 1000;
/** More than a day, so that whoever looks a day ahead always finds something, and the hub only looks it up every 6 hours. */
const AT_ONCE = 30 * 60 * 60 * 1000;

class Memory {
  readonly #row: string;
  readonly #ms: number;
  readonly #stretch = new Source(undefined, undefined);
  readonly read = accessor(this.#stretch, readable) as unknown as () => Stretch | undefined;
  #isAsked = false;

  constructor(row: string, ms: number) {
    this.#row = row;
    this.#ms = ms;
  }

  /** When there should be a new stretch. What was less than a day ago isn't all in the history yet. */
  renewAt({ until }: Stretch): number {
    return until - Math.min(DAY, this.#ms / 2) + this.#ms;
  }

  /** Has the hub bring what is needed from now on, unless it's here or on its way. */
  ask(): void {
    const at = Date.now();
    const stretch = this.#stretch.latest as Stretch | undefined;
    const from = at - this.#ms;
    if (this.#isAsked || (stretch && from >= stretch.from && at < this.renewAt(stretch))) return;
    this.#isAsked = true;
    const until = Math.min(from + AT_ONCE, at);
    const id = ++count;
    asked.set(id, (rows) => {
      this.#isAsked = false;
      this.#stretch.set({ from, until, rows } satisfies Stretch);
    });
    host().recall(id, this.#row, from, until);
  }
}

let count = 0;
const asked = new Map<number, (rows: Stretch["rows"]) => void>();

/** What the host found in its history. Empty if there is nothing. */
export function recalled(id: number, rows: Stretch["rows"]): void {
  const take = asked.get(id);
  asked.delete(id);
  take?.(rows);
}

const known = new WeakMap<Value, Map<number, Readable<never>>>();

/**
 * What a value of a device was this long ago, such as at the same time a week ago:
 *
 *     // While everyone is away, the lamp goes on and off as usual.
 *     keep(sofaLamp.isOn, () => (houseMode() === "Vacation" ? ago(sofaLamp.isOn, "7 days")() : undefined));
 *
 * It's unknown while the hub looks it up, if the device was offline then, and if there is no history from that time, such
 * as in a test. It changes when the value changed then, and `ago(…).ahead("6 h")` knows that before.
 */
export function ago<T>(value: Readable<T>, time: Time): Readable<T> {
  const node = (value as unknown as Accessor)[NODE];
  const of = node && pastOf(value as unknown as Accessor);
  if (!of) throw new TypeError("“ago” needs a value of a real device, such as sofaLamp.isOn. Only the hub's history knows what was before.");
  const ms = milliseconds(time);
  let all = known.get(node);
  if (!all) known.set(node, (all = new Map()));
  let found = all.get(ms);
  if (!found) {
    const memory = new Memory(of.row, ms);
    const alarm = new Alarm();
    const was = () => {
      const stretch = memory.read();
      const at = now() - ms;
      if (!stretch || at < stretch.from || at >= stretch.until) {
        memory.ask();
        return unknown;
      }
      const next = stretch.rows.find(([since]) => since > at);
      const renewAt = memory.renewAt(stretch);
      if (now() >= renewAt) memory.ask();
      const wakeAt = Math.min(next ? next[0] + ms : Infinity, now() < renewAt ? renewAt : stretch.until + ms);
      if (Number.isFinite(wakeAt)) alarm.hasCome(wakeAt);
      const row = stretch.rows.findLast(([since]) => since <= at)?.[1];
      return row?.reachable ? (of.from(row) ?? unknown) : unknown;
    };
    all.set(ms, (found = computed(was as () => never, { label: `${node.label ?? "Value"}, ${time} ago` }) as unknown as Readable<never>));
  }
  return found as unknown as Readable<T>;
}
