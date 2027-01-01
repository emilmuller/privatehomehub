// The weather at home: how it is, and what the forecast says.

import { computed, observable, unknown, type Readable } from "../../observable/src/index.ts";
import { Alarm, now } from "../../observable/src/inside.ts";
import { celsius, metersPerSecond, millimeters, percent, type Percent, type Precipitation, type Speed, type Temperature } from "./units.ts";

/** The weather from one moment until another. All numbers are in the units of the hub. */
export interface WeatherHour {
  readonly from: number;
  readonly until: number;
  readonly temperature: number;
  /** In an hour. */
  readonly precipitation: number;
  readonly wind: number;
  readonly gusts?: number;
  /** In percent. */
  readonly clouds: number;
}

/** What the hub knows about the weather, in the order of the time. */
const hours = observable<readonly WeatherHour[]>([]);
export const setWeather = (to: readonly WeatherHour[]): void => hours.set(to);

/** One alarm for all values, because all of them change at the same time. */
const alarm = new Alarm();

/** Unknown while the hub doesn't know the weather, such as without the address of the home. */
const value = <T>(label: string, of: (hour: WeatherHour) => T): Readable<T> => {
  const find = () => {
    const at = now();
    const hour = hours().find(({ until }) => at < until);
    if (!hour) return unknown;
    const isNow = hour.from <= at;
    alarm.hasCome(isNow ? hour.until : hour.from);
    return isNow ? of(hour) : unknown;
  };
  return computed(find as () => never, { label }) as unknown as Readable<T>;
};

/**
 * The weather at home. It comes from the forecast that the hub also shows on Home, hour by hour. What it will be is known for
 * some days, too:
 *
 *     const staysDry = computed(() => !weather.isWet() && weather.isWet.ahead("3 h")().length === 0);
 */
export const weather = {
  temperature: value<Temperature>("Temperature outside", ({ temperature }) => celsius(temperature)),
  /** Whether it rains or snows. */
  isWet: value<boolean>("Rain or snow", ({ precipitation }) => precipitation > 0),
  /** How much rain or snow falls in an hour. */
  precipitation: value<Precipitation>("Rain or snow in an hour", ({ precipitation }) => millimeters(precipitation)),
  wind: value<Speed>("Wind", ({ wind }) => metersPerSecond(wind)),
  /** The strongest wind in between. */
  gusts: value<Speed>("Gusts", ({ wind, gusts }) => metersPerSecond(gusts ?? wind)),
  /** How much of the sky is covered. */
  clouds: value<Percent>("Clouds", ({ clouds }) => percent(clouds)),
};
