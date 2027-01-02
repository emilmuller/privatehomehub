// The tests that a file brings along. They run in a home that only exists for them: with the same devices, but at rest, and
// with a clock that goes on when the test says so. The host is that home.

import { untracked, type Event, type Readable, type Time } from "../../observable/src/index.ts";
import { milliseconds, NODE, type Accessor } from "../../observable/src/inside.ts";
import { nextTime, type TimeOfDay } from "./clock.ts";
import { addTest, fileAt, files } from "./file.ts";
import { host, type Step } from "./host.ts";
import type { Device } from "./kinds.ts";
import { plain } from "./publish.ts";
import { isVirtualDevice, rowNow, whereItHappens } from "./real.ts";
import { keysOf } from "./rooms.ts";
import { claimOf, offeredAs, rowOf } from "./state.ts";
import { table, traitsOf, type Property } from "./table.ts";
import { unitOf, type Percent, type Precipitation, type Price, type Speed, type Temperature } from "./units.ts";
import { pricesUntil, setElectricity } from "./electricity.ts";
import { setWeather } from "./weather.ts";

/** A message that an automation has sent during a test. */
export interface Message {
  /** A name, or `"everyone"`. */
  readonly to: string;
  readonly words: string;
}

/** The home that a test runs in. Each step has happened, with everything that follows from it, once its `await` is over. */
export interface TestHome {
  /** Lets time pass: `await home.waitAsync("5 min")`. */
  waitAsync(time: Time): Promise<void>;
  /** Goes on to the next time that the clocks at home show this: `await home.waitUntilAsync("21:00")`. */
  waitUntilAsync(time: TimeOfDay): Promise<void>;
  /**
   * From now on, a device says this: `await home.setAsync(frontDoor.isOpen, true)`. For a lamp, somebody has used the switch
   * on the wall, so it's set by hand. Values that people set in the app work the same way.
   */
  setAsync<T>(what: Readable<T>, to: T): Promise<void>;
  /** Something happens: `await home.happensAsync(button.pressed)`. */
  happensAsync(event: Event<any>): Promise<void>;
  /** A device doesn't answer any more, so everything about it is unknown. */
  disconnectAsync(device: Device): Promise<void>;
  /** It is back, the way it was. */
  reconnectAsync(device: Device): Promise<void>;
  /**
   * The weather from now on, one after the other, which is also the forecast. This is dry for three hours, and then it rains:
   * `await home.setWeatherAsync({ for: "3 h" }, { precipitation: millimeters(2) })`.
   */
  setWeatherAsync(...weather: readonly TestWeather[]): Promise<void>;
  /**
   * What electricity costs from now on, one price after the other, and all of them are known already. This is expensive for two
   * hours: `await home.setPricesAsync({ for: "2 h", price: perKilowattHour(3) }, { price: perKilowattHour(1) })`.
   */
  setPricesAsync(...prices: readonly TestPrice[]): Promise<void>;
  /** All messages so far, the newest last. None of them reaches anybody. */
  readonly messages: readonly Message[];
}

/** What a kilowatt-hour costs in a test. At the start, it's always the same. */
export interface TestPrice {
  /** How long it stays like that. The last one stays until the end. */
  readonly for?: Time;
  readonly price: Price;
}

/** Some weather in a test. What is left out is as it was at the start: 10 °C outside, dry, a light wind and some clouds. */
export interface TestWeather {
  /** How long it stays like that. The last one stays until the end. */
  readonly for?: Time;
  readonly temperature?: Temperature;
  /** In an hour. */
  readonly precipitation?: Precipitation;
  readonly wind?: Speed;
  readonly gusts?: Speed;
  readonly clouds?: Percent;
}

export interface TestOptions {
  /** The day on which it begins, at midnight, such as `"2026-12-24"`. Otherwise it's a Wednesday in March. */
  on?: `${number}-${number}-${number}`;
}

/** A test of a file, until somebody runs it. */
export interface Test {
  readonly words: string;
  readonly run: (home: TestHome) => Promise<void>;
  readonly on: string | undefined;
  /** Where in the code it is. */
  readonly at: string | undefined;
}

/**
 * Says what this file should do, as a sentence that people read in the app, and tries it out. The hub runs it before each
 * change is saved, in a home where nothing is real:
 *
 *     test("When someone comes home in the dark, the hall lamp turns on", async (home) => {
 *       await home.waitUntilAsync("21:00");
 *       await home.setAsync(frontDoor.isOpen, true);
 *       expect(hallLamp.isOn());
 *     });
 */
export function test(words: string, run: (home: TestHome) => Promise<void>, { on }: TestOptions = {}): void {
  if (!words.trim()) throw new TypeError("A test needs a sentence that says what should happen.");
  if (on !== undefined && !/^\d{4}-\d\d-\d\d$/.test(on)) throw new TypeError(`${JSON.stringify(on)} isn't a day. Write it like "2026-12-24".`);
  addTest({ words, run, on, at: fileAt(new Error().stack) });
}

interface Running {
  /** How often it has looked whether something is right. */
  checks: number;
  /** The step that it waits for. */
  step: { readonly id: number; readonly done: () => void } | undefined;
  readonly messages: Message[];
}

let running: Running | undefined;
let steps = 0;

function now(): Running {
  if (!running) throw new Error("This only works while a test runs.");
  if (running.step) throw new Error("The step before this needs an `await`.");
  return running;
}

/** Says what has to be true at this moment of a test: `expect(!hallLamp.isOn())`. */
export function expect(condition: boolean): void {
  now().checks++;
  if (condition !== true) throw new Error("This isn't true");
}

/** Has the host do something with the home. It answers with {@link stepped}. */
function stepAsync(what: Step, words = ""): Promise<void> {
  const test = now();
  return new Promise((done) => {
    test.step = { id: ++steps, done };
    host().step(test.step.id, what, words);
  });
}

/** Everything that follows from a step has happened. */
export function stepped(id: number): void {
  const step = running?.step;
  if (step?.id !== id) return;
  running!.step = undefined;
  step.done();
}

function inWords(value: unknown): string {
  if (typeof value === "boolean") return value ? "yes" : "no";
  const unit = unitOf(value);
  return `${plain(value)}${unit ? (unit === "%" ? unit : ` ${unit}`) : ""}`;
}

/** How a device says a value of it. */
function propertyOf(row: string, name: string): Property<any> | undefined {
  const known = rowNow(row);
  const specs = known ? table().filter((spec) => spec.fits(traitsOf(known))) : [];
  return specs.map((spec) => spec.properties[name]).find(Boolean);
}

const home: TestHome = {
  waitAsync: (time) => stepAsync({ until: Date.now() + milliseconds(time) }),
  waitUntilAsync: (time) => stepAsync({ until: nextTime(time) }),

  setAsync(what, to) {
    const state = what as unknown as Accessor;
    const words = `${state[NODE]?.label ?? "A value"} = ${inWords(to)}`;
    const command = claimOf(state, undefined)?.order(to);
    const of = rowOf(state) ?? offeredAs(state);
    const property = of && propertyOf(of.row, of.state);
    if (property) {
      const row = JSON.parse(JSON.stringify(rowNow(of.row))) as NonNullable<ReturnType<typeof rowNow>>;
      property.into(row, to);
      return stepAsync({ row, ...(command && { command }) }, words);
    }
    if (of && command) return stepAsync({ of: of.row, command }, words);
    if (!("set" in state)) throw new TypeError("This follows from something else, so set that instead.");
    now();
    untracked(() => (state as unknown as { set(value: unknown): void }).set(to));
    return stepAsync({}, words);
  },

  happensAsync(event) {
    const words = (event as unknown as { label?: string }).label ?? "";
    const where = whereItHappens(event);
    if (where) return stepAsync({ of: where.row, event: where.event }, words);
    if (!("fire" in event)) throw new TypeError("This happens when something else does. Set that, or wait until then.");
    now();
    (event as unknown as { fire(): void }).fire();
    return stepAsync({}, words);
  },

  disconnectAsync: (device) => connectedAsync(device, false),
  reconnectAsync: (device) => connectedAsync(device, true),

  setWeatherAsync(...weather) {
    now();
    setWeather(oneAfterTheOther(weather).map(({ one, ...span }) => ({ ...MILD, ...inNumbers(one), ...span })));
    return stepAsync({}, weather.map(inShort).join(", then "));
  },

  setPricesAsync(...prices) {
    now();
    const coming = oneAfterTheOther(prices).map(({ one, ...span }) => ({ ...span, price: one.price.perKilowattHour }));
    setElectricity({ prices: [...pricesUntil(Date.now()), ...coming] });
    const words = prices.map(({ for: time, price }) => `${price}${time === undefined ? "" : ` for ${time}`}`);
    return stepAsync({}, `Electricity: ${words.join(", then ")}`);
  },

  get messages() {
    return now().messages;
  },
};

/** From when until when each of them holds. */
function oneAfterTheOther<T extends { readonly for?: Time }>(all: readonly T[]): { one: T; from: number; until: number }[] {
  let from = Date.now();
  return all.map((one, index) => {
    if (one.for === undefined && index < all.length - 1) throw new TypeError("Only the last one can stay until the end. Say how long with `for`.");
    const span = { one, from, until: from + (one.for === undefined ? FOREVER : milliseconds(one.for)) };
    from = span.until;
    return span;
  });
}

/** Longer than any test. */
const FOREVER = milliseconds("30 days");
/** How the weather is in every test until it says something else. The host begins with the same. */
const MILD = { temperature: 10, precipitation: 0, wind: 2, clouds: 50 };

const inNumbers = ({ temperature, precipitation, wind, gusts, clouds }: TestWeather) => ({
  ...(temperature && { temperature: temperature.celsius }),
  ...(precipitation && { precipitation: precipitation.millimeters }),
  ...(wind && { wind: wind.metersPerSecond }),
  ...(gusts && { gusts: gusts.metersPerSecond }),
  ...(clouds && { clouds: clouds.value }),
});

const inShort = ({ for: time, ...weather }: TestWeather): string => {
  const words = Object.entries(weather).map(([name, value]) => `${name} ${inWords(value)}`).join(", ") || "mild and dry";
  return `Weather: ${words}${time === undefined ? "" : ` for ${time}`}`;
};

function connectedAsync(device: Device, isConnected: boolean): Promise<void> {
  if (isVirtualDevice(device)) throw new TypeError("This device is virtual, so it can't lose its connection.");
  return stepAsync({ rows: keysOf(device), connected: isConnected }, `${device.name}: ${isConnected ? "connected" : "offline"}`);
}

/** Keeps a message that would be sent now. */
export const noteMessage = (to: string, words: string): void => void running?.messages.push({ to, words });

/** The tests of a file, in the order in which they are in it. None if it doesn't run. */
export function testsOf(name: string): Omit<Test, "run">[] | undefined {
  return [...files()].find((file) => file.name === name)?.tests.map(({ words, on, at }) => ({ words, on, at }));
}

/** Runs one of them. How it went goes to the host. */
export function tryTest(name: string, index: number): void {
  const test = [...files()].find((file) => file.name === name)?.tests[index];
  if (!test) return host().tested({ words: "This test isn't there any more" });
  const now: Running = (running = { checks: 0, step: undefined, messages: [] });
  const end = (problem?: string, at = test.at) => {
    running = undefined;
    host().tested(problem === undefined ? undefined : { words: problem, ...(at && { at }) });
  };
  const wentWell = () => end(now.step ? "The last step needs an `await`." : now.checks ? undefined : "This test has no `expect`, so it checks nothing.");
  const failed = (error: unknown) => end(String((error as Error)?.message ?? error), fileAt((error as Partial<Error> | undefined)?.stack) ?? test.at);
  // Not at once, because a mistake in the first line is one of the test as well.
  Promise.resolve().then(() => test.run(home)).then(wentWell, failed);
}
