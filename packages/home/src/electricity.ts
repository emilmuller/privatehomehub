// What electricity costs at home: now, and as far ahead as the prices are known.

import { computed, observable, unknown, untracked, type Readable, type Time } from "../../observable/src/index.ts";
import { Alarm, milliseconds, now } from "../../observable/src/inside.ts";
import { last, next, sinceMidnight, type TimeOfDay } from "./clock.ts";
import { perKilowattHour, setCurrency, type Price } from "./units.ts";

/** What a kilowatt-hour costs from one moment until another, in the money of the home. */
export interface PriceSpan {
  readonly from: number;
  readonly until: number;
  readonly price: number;
}

/** What the hub knows, in the order of the time. */
const prices = observable<readonly PriceSpan[]>([]);

export function setElectricity(to: { readonly currency?: string; readonly prices: readonly PriceSpan[] }): void {
  setCurrency(to.currency);
  prices.set(to.prices);
}

/** What it cost until then, for a test that changes the rest. */
export const pricesUntil = (at: number): PriceSpan[] =>
  untracked(prices).filter(({ from }) => from < at).map((span) => ({ ...span, until: Math.min(span.until, at) }));

const MINUTE = 60_000;
/** Prices can change every 15 minutes. That's too often for what is switched on and off by them. */
const HOUR = 60 * MINUTE;
/** A machine that runs in one go may begin at each of these. */
const STEP = 15 * MINUTE;

interface Span {
  readonly from: number;
  readonly until: number;
}

/** What it costs on average in this time. Undefined if nobody knows it for all of it. */
function average(all: readonly PriceSpan[], { from, until }: Span): number | undefined {
  let [sum, known] = [0, 0];
  for (const one of all) {
    const time = Math.min(one.until, until) - Math.max(one.from, from);
    if (time <= 0) continue;
    sum += one.price * time;
    known += time;
  }
  return known > 0 && known >= until - from ? sum / known : undefined;
}

/** The hours in this time. The first and the last one can be shorter, because the clock also shows when a price begins. */
function hoursOf({ from, until }: Span): Span[] {
  const all: Span[] = [];
  for (let begin = from; begin < until; ) {
    const end = Math.min((Math.floor(begin / HOUR) + 1) * HOUR, until);
    all.push({ from: begin, until: end });
    begin = end;
  }
  return all;
}

const lengthOf = (spans: readonly Span[]): number => spans.reduce((sum, { from, until }) => sum + until - from, 0);

/** The cheapest hours that are this long together, and the earliest ones of those that cost the same. */
function cheapestHours(all: readonly PriceSpan[], within: Span, time: number): Span[] {
  const hours = hoursOf(within).map((hour) => ({ ...hour, price: average(all, hour) ?? Infinity }));
  hours.sort((one, other) => one.price - other.price || one.from - other.from);
  const chosen: Span[] = [];
  let left = time;
  for (const { from, until } of hours) {
    if (left <= 0) break;
    const end = Math.min(until, from + left);
    chosen.push({ from, until: end });
    left -= end - from;
  }
  return chosen;
}

/** The cheapest time that is this long in one go. */
function cheapestInOneGo(all: readonly PriceSpan[], { from, until }: Span, time: number): Span[] {
  let best: (Span & { price: number }) | undefined;
  for (let begin = from; begin + time <= until; begin = (Math.floor(begin / STEP) + 1) * STEP) {
    const span = { from: begin, until: begin + time };
    const price = average(all, span) ?? Infinity;
    if (!best || price < best.price) best = { ...span, price };
  }
  return [best ?? { from, until }];
}

/** One alarm for both, because they change at the same time. */
const priceAlarm = new Alarm();
const price = computed((() => {
  const at = now();
  const span = prices().find(({ until }) => at < until);
  if (!span) return unknown;
  const isNow = span.from <= at;
  priceAlarm.hasCome(isNow ? span.until : span.from);
  return isNow ? perKilowattHour(span.price) : unknown;
}) as () => never, { label: "Price of electricity" }) as unknown as Readable<Price>;

/** So many hours of a day can be cheap, and as many can be expensive. More of them only if they cost the same. */
const MOST_HOURS = 6;
/** And each of them has to differ by this much from the day's average. */
const MUCH = 0.1;

/** How the hour that has this moment compares with the rest of its day: -1 is cheap, and 1 is expensive. */
function levelAt(all: readonly PriceSpan[], at: number): number | undefined {
  const hours = hoursOf({ from: last(0, at), until: next(0, at) });
  const price = average(all, hours.find(({ until }) => at < until)!);
  if (price === undefined) return undefined;
  const known = hours.map((hour) => average(all, hour)).filter((one) => one !== undefined);
  const usual = known.reduce((sum, one) => sum + one, 0) / known.length;
  if (Math.abs(price - usual) < Math.abs(usual) * MUCH || price === usual) return 0;
  const side = price < usual ? -1 : 1;
  return known.filter((one) => (one - price) * side > 0).length < MOST_HOURS ? side : 0;
}

/** A day doesn't begin with a full hour everywhere. */
const nextHour = (at: number): number => Math.min((Math.floor(at / HOUR) + 1) * HOUR, next(0, at));

const levelAlarm = new Alarm();
const level = computed((() => {
  const at = now();
  levelAlarm.hasCome(nextHour(at));
  return levelAt(prices(), at) ?? unknown;
}) as () => never, { label: "Level of the price" }) as unknown as Readable<number>;

/** So many hours before it gets expensive. Most of the warmth is still there when it does. */
const SOON = 2;
const soonAlarm = new Alarm();
const isExpensiveSoon = computed(() => {
  const at = now();
  const comes = nextHour(at);
  soonAlarm.hasCome(comes);
  if (level.ifUnknown(0) > 0) return false;
  return Array.from({ length: SOON }, (_, hour) => levelAt(prices(), comes + hour * HOUR)).some((level) => (level ?? 0) > 0);
}, { label: "Electricity gets expensive soon" }) as Readable<boolean>;

export interface CheapestOptions {
  /** From this time of day on. Without it, it's the whole day from midnight to midnight. */
  readonly from?: TimeOfDay;
  readonly until?: TimeOfDay;
  /** For what can't pause in between, such as a washing machine. */
  readonly inOneGo?: boolean;
}

/** One value for each of the times that people ask for. */
const asked = new Map<string, () => boolean>();

function amongCheapest(time: number, from: number, until: number, inOneGo: boolean, label: string): () => boolean {
  const alarm = new Alarm();
  /** What was chosen for the time that begins then. New prices only change what is still to come. */
  const plans = new Map<number, { readonly end: number; readonly of: readonly PriceSpan[]; readonly chosen: readonly Span[] }>();
  const choose = (all: readonly PriceSpan[], span: Span, at: number): readonly Span[] => {
    const before = plans.get(span.from);
    if (before?.of === all) return before.chosen;
    const over = (before?.chosen ?? []).filter((one) => one.from < at);
    const find = inOneGo ? cheapestInOneGo : cheapestHours;
    let chosen: readonly Span[];
    if (!before) chosen = find(all, span, time);
    else if (inOneGo && over.length) chosen = over;
    else {
      const done = over.map((one) => ({ ...one, until: Math.min(one.until, at) }));
      const left = time - lengthOf(done);
      chosen = left > 0 ? [...done, ...find(all, { from: at, until: span.until }, left)] : done;
    }
    for (const [begin, { end }] of plans) if (end <= Date.now()) plans.delete(begin);
    plans.set(span.from, { end: span.until, of: all, chosen });
    return chosen;
  };
  return computed(() => {
    const at = now();
    const begin = last(from, at);
    const end = next(until, begin);
    const again = next(from, at);
    const chosen = at < end ? choose(prices(), { from: begin, until: end }, at) : [];
    const changes = chosen.flatMap((one) => [one.from, one.until]).filter((change) => change > at);
    alarm.hasCome(Math.min(again, ...changes));
    return chosen.some((one) => one.from <= at && at < one.until);
  }, { label });
}

/**
 * What electricity costs at home, with the grid fee and all taxes. Somebody has to say in Smart home > Electricity what the
 * home pays. The prices of a day are known from the afternoon before:
 *
 *     keep(hotWater.isOn, () => electricity.isAmongCheapest("4 h", { from: "22:00", until: "06:00" }));
 */
export const electricity = {
  /** What a kilowatt-hour costs now. Unknown while the hub doesn't know it. */
  price,
  /** Whether this hour is at least 10% cheaper than the day's average, and fewer than six hours of the day are cheaper. */
  isCheap: computed(() => level() < 0, { label: "Electricity is cheap" }) as Readable<boolean>,
  /** Whether this hour is at least 10% above the day's average, and fewer than six hours of the day are more expensive. */
  isExpensive: computed(() => level() > 0, { label: "Electricity is expensive" }) as Readable<boolean>,
  /** Whether it isn't expensive yet, but will be within the next two hours. */
  isExpensiveSoon,
  /**
   * Whether it's now one of the cheapest hours, which are this long together. Each day has as many of them, also while nobody
   * knows the prices. Then they are the first ones, so that the water still gets warm.
   */
  isAmongCheapest(time: Time, { from = "00:00", until = from, inOneGo = false }: CheapestOptions = {}): boolean {
    const key = `${time} ${from} ${until} ${inOneGo}`;
    let found = asked.get(key);
    if (!found) {
      const label = `The cheapest ${time} from ${from} until ${until}`;
      const length = milliseconds(time);
      if (length <= 0) throw new RangeError("This needs a time that is longer than nothing.");
      found = amongCheapest(length, sinceMidnight(from), sinceMidnight(until), inOneGo, label);
      asked.set(key, found);
    }
    return found();
  },
};
