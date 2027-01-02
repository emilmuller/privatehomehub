/** The value of an observable that has none yet, such as a sensor that hasn't reported. */
export declare const unknown: unique symbol;
type Unknown = typeof unknown;
/** Reads values without depending on them. */
export declare function untracked<T>(work: () => T): T;
/** Changes several values as one step: everything that depends on them sees only the end. */
export declare function batch<T>(work: () => T): T;
/** What a value will be from a moment on. */
interface Ahead<T> {
  /** As in `Date.now()`. */
  readonly at: number;
  readonly value: T;
}
/** A length of time, such as `"30 s"`, `"5 min"` or `"2 h"`. */
type Time = `${number} ${"ms" | "s" | "min" | "h" | "day" | "days"}`;
/** Something that happens, such as a button being pressed. */
interface Event<T = void> {
  /** Only the times that pass the test: `key.pressed.where((key) => key === "Enter")`. */
  where(test: (value: T) => boolean): Event<T>;
}
/** An event that your code can fire. */
interface FireableEvent<T = void> extends Event<T> {
  fire(...value: [T] extends [void] ? [] : [value: T]): void;
}
/** The value before a change, if there was one. */
interface Before<T> {
  readonly before: T | undefined;
}
/** Happens each time that a value has changed. It comes with the value, and knows the one before. */
interface Changed<T> extends Event<T> {
  where(test: (now: T, context: Before<T>) => boolean): Changed<T>;
}
/** What code can wait for: an event, or a condition. */
type Trigger = Event<any> | (() => boolean);
/** Makes an event that your code fires: `const pressed = event()`, or `event<string>()` if it comes with a value. */
export declare function event<T = void>(options?: {
  label?: string;
}): FireableEvent<T>;
/** Happens each time that a condition turns from false to true: `whenever(becameTrue(() => temperature() > 25), …)`. */
export declare function becameTrue(condition: () => boolean): Event;
/** Happens each time that any of these events happens. */
export declare function anyOf<const E extends readonly Event<any>[]>(...events: E): Event<E[number] extends Event<infer T> ? T : void>;
/** Happens again and again, the first time after this time: `whenever(every("10 min"), …)`. */
export declare function every(time: Time): Event;
interface ValueOptions$1 {
  /** What people see for this, for example in an app. It also makes errors easier to understand. */
  label?: string;
}
type Became<T> = IsAny<T> extends true ? any : [T] extends [boolean] ? Event : "Only what is true or false can become true or false";
type IsAny<T> = 0 extends 1 & T ? true : false;
/** Something with a value. Call it to get the value: `temperature()`. */
interface Readable<T> {
  /** Reads the value. A computed that does this is worked out again when the value changes. */
  (): T;
  /** The value, or this one while the value is unknown: `temperature.ifUnknown(20)`. */
  ifUnknown<F>(fallback: F): T | F;
  /** Whether there is a value. */
  readonly isKnown: Computed<boolean>;
  /** Happens each time that the value has changed. */
  readonly changed: Changed<T>;
  /** Happens each time that the value turns from false to true. */
  readonly becameTrue: Became<T>;
  /** Happens each time that the value turns from true to false. */
  readonly becameFalse: Became<T>;
  /** Whether this has been true for this time without a break: `whenever(door.isOpen.hasBeenTrueFor("5 min"), …)`. */
  hasBeenTrueFor(this: Readable<boolean>, time: Time): Computed<boolean>;
  /** Whether this has been false for this time without a break: `whenever(hall.hasMotion.hasBeenFalseFor("5 min"), …)`. */
  hasBeenFalseFor(this: Readable<boolean>, time: Time): Computed<boolean>;
  /** Follows this value as soon as it hasn't changed for this time, such as after someone stopped typing. */
  debounced(time: Time): Computed<T>;
  /** Follows this value, but changes at most once in this time. */
  atMostEvery(time: Time): Computed<T>;
  /**
   * Each change of this in the coming time, if nothing happens but that the time goes on: `heating.ahead("24 h")`. What
   * isn't known until then is left out.
   */
  ahead(time: Time): Computed<readonly Ahead<T>[]>;
  readonly label: string | undefined;
}
/** A value that is worked out from others. */
interface Computed<T> extends Readable<T> {}
/** A value that your code sets. */
interface Observable$1<T> extends Readable<T> {
  set(value: T | Unknown): void;
  /** Sets a value that depends on the one before: `count.update((before) => before + 1)`. */
  update(change: (before: T) => T): void;
  /** Turns true into false, and false into true. */
  toggle(this: Readable<boolean> & {
    set(value: boolean): void;
  }): void;
}
/** Says in an error of TypeScript what is wrong with the result of a computed. */
type Usable<T> = T extends Readable<any> ? "Write () after it to get its value" : T extends PromiseLike<any> ? "A computed can't wait. Use loaded(…) for this" : T;
/**
 * Makes a value that is worked out from others, and again whenever one of them has changed:
 *
 *     const isDark = computed(() => sun.isDown() && !lamp.isOn());
 *
 * The function only works something out. It can't set or start anything.
 */
export declare function computed<T>(work: () => Usable<T>, options?: ValueOptions$1): Computed<Exclude<T, Unknown>>;
/** The time, as a value that changes with each full step: `const now = clock("1 min")`. */
export declare function clock(step?: Time): Computed<Date>;
interface CollectionOptions {
  /** What people see for this, for example in an app. */
  label?: string;
}
/**
 * A `Map` that computeds can depend on. Reading a key depends on this key alone, so a change to another one costs nothing:
 *
 *     const prices = observableMap([["milk", 20]]);
 *     const milk = computed(() => prices.get("milk"));
 */
declare class ObservableMap<K, V> extends Map<K, V> {
  #private;
  constructor(entries?: Iterable<readonly [K, V]>, options?: CollectionOptions);
  /** Happens for each key that was added, deleted or has a new value. It comes with the key. */
  get changed(): Event<K>;
  get size(): number;
  get(key: K): V | undefined;
  has(key: K): boolean;
  set(key: K, value: V): this;
  delete(key: K): boolean;
  clear(): void;
  keys(): MapIterator<K>;
  values(): MapIterator<V>;
  entries(): MapIterator<[K, V]>;
  [Symbol.iterator](): MapIterator<[K, V]>;
  forEach(work: (value: V, key: K, map: Map<K, V>) => void, self?: unknown): void;
}
/** A `Set` that computeds can depend on. `has` depends on this one value alone. */
declare class ObservableSet<T> extends Set<T> {
  #private;
  constructor(values?: Iterable<T>, options?: CollectionOptions);
  /** Happens for each value that was added or deleted, and comes with it. */
  get changed(): Event<T>;
  get size(): number;
  has(value: T): boolean;
  add(value: T): this;
  delete(value: T): boolean;
  clear(): void;
  keys(): SetIterator<T>;
  values(): SetIterator<T>;
  entries(): SetIterator<[T, T]>;
  [Symbol.iterator](): SetIterator<T>;
  forEach(work: (value: T, same: T, set: Set<T>) => void, self?: unknown): void;
}
export declare function observableMap<K, V>(entries?: Iterable<readonly [K, V]>, options?: CollectionOptions): ObservableMap<K, V>;
export declare function observableSet<T>(values?: Iterable<T>, options?: CollectionOptions): ObservableSet<T>;
/** Whether an error only says that something was cancelled. */
export declare function isCancelled(error: unknown): boolean;
/** What a function that reacts gets after the value of the event. */
interface RunContext {
  /**
   * Cancels with this run, or when the next one takes its place. For everything that takes a signal, such as
   * `fetch(address, { signal })` or `addEventListener("click", …, { signal })`.
   */
  readonly signal: AbortSignal;
}
/** Something that goes on until somebody cancels it. */
interface Subscription {
  cancel(): void;
  /** For `using`, which cancels this at the end of the block. */
  [Symbol.dispose](): void;
}
/** Everything that was started in a `scope`. */
interface Scope extends Subscription {
  /** Ends everything that was started in it. */
  cancel(): void;
  /** Runs one more function, and what that starts belongs to the scope, too. In a cancelled scope, nothing starts any more. */
  run<T>(work: () => T): T;
}
/**
 * Runs a function and keeps everything together that it starts, also later. `cancel()` ends all of it:
 *
 *     const page = scope(() => {
 *       whenever(search.changed, () => list.reload());
 *       once(user.isKnown, () => greet());
 *     });
 *     page.cancel();
 */
export declare function scope(work: () => unknown): Scope;
interface LoadedOptions extends ValueOptions$1 {
  signal?: AbortSignal;
}
/** A value that takes time to get. It is unknown until it is there for the first time. */
interface Loaded<T> extends Computed<T> {
  readonly isLoading: Computed<boolean>;
  /** Loads it again, for example after an error. */
  reload(): void;
  /** Stops loading it. The value stays as it is. */
  cancel(): void;
  [Symbol.dispose](): void;
}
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
export declare function loaded<T>(work: (context: RunContext) => PromiseLike<T>, options?: LoadedOptions): Loaded<T>;
interface Options {
  /** What people see for this, for example in an app. */
  label?: string;
  /** Cancels this and what it is doing, as `cancel()` does. One `AbortController` can cancel any number of things. */
  signal?: AbortSignal;
  /** Stops waiting when this happens or becomes true. What is running finishes. */
  stopWhen?: Trigger;
}
interface WheneverOptions extends Options {
  /**
   * What to do if it happens again while the function is still waiting for something:
   * - `"skip"` ignores it. This is the default.
   * - `"restart"` cancels the run and starts a new one when the old one has ended.
   * - `"queue"` starts the next run afterwards.
   * - `"parallel"` starts another run right away.
   */
  ifRunning?: "skip" | "restart" | "queue" | "parallel";
  /** Ignores what happens within this time after the last run has started. */
  atMostEvery?: Time;
}
interface OnceOptions extends Options {
  /** Stops waiting after this time. */
  maxWait?: Time;
}
/** Gets the value that the event came with, if there is one, and then the context. */
type Action<W> = (...given: W extends Changed<infer T> ? [now: T, context: RunContext & Before<T>] : W extends Event<infer T> ? ([T] extends [void] ? [context: RunContext] : [value: T, context: RunContext]) : [context: RunContext]) => unknown;
/** Code that runs when something happens: what `whenever` and `once` give back. */
interface Reaction {
  readonly label: string | undefined;
  /** Whether this waits for something to happen, or is doing something because it has. */
  readonly state: "waiting" | "running" | "ended";
  /** Ends this, what it is doing and what it has started. A `finally` in the function still runs. */
  cancel(): void;
  [Symbol.dispose](): void;
}
interface DelayOptions {
  /** Cancels the wait. It then throws, so that the code after it doesn't run. */
  signal?: AbortSignal;
}
interface UntilOptions extends DelayOptions {
  /** Stops waiting after this time. The result is then `false`. */
  maxWait?: Time;
  /** Stops waiting when this happens or becomes true. The result is then `false`. */
  stopWhen?: Trigger;
}
/** What an event came with, or `true` if there is nothing. */
type Got<W> = W extends Event<infer T> ? ([T] extends [void] ? true : T) : true;
/**
 * Waits until an event happens or a condition is true:
 *
 *     await untilAsync(washer.isDone);
 *     const isWet = await untilAsync(soil.isWet, { maxWait: "30 min" });
 *
 * A condition that is true already doesn't wait. In `whenever` and `once` the wait is cancelled together with the run.
 */
export declare function untilAsync<W extends Trigger>(what: W): Promise<Got<W>>;
export declare function untilAsync<W extends Trigger>(what: W, options: {
  signal?: AbortSignal;
  maxWait?: never;
  stopWhen?: never;
}): Promise<Got<W>>;
export declare function untilAsync<W extends Trigger>(what: W, options: UntilOptions): Promise<Got<W> | false>;
/** Waits this long: `await delayAsync("5 min")`. */
export declare function delayAsync(time: Time, { signal }?: DelayOptions): Promise<void>;
/**
 * What a value of a device was this long ago, such as at the same time a week ago:
 *
 *     // While everyone is away, the lamp goes on and off as usual.
 *     keep(sofaLamp.isOn, () => (houseMode() === "Vacation" ? ago(sofaLamp.isOn, "7 days")() : undefined));
 *
 * It's unknown while the hub looks it up, if the device was offline then, and if there is no history from that time, such
 * as in a test. It changes when the value changed then, and `ago(…).ahead("6 h")` knows that before.
 */
export declare function ago<T>(value: Readable<T>, time: Time): Readable<T>;
/** A time of day, such as `"07:00"` or `"22:30"`. */
type TimeOfDay = `${number}:${number}`;
type Weekday = "Monday" | "Tuesday" | "Wednesday" | "Thursday" | "Friday" | "Saturday" | "Sunday";
interface AtOptions {
  /** Only on these days: `at("07:00", { on: ["Saturday", "Sunday"] })`. */
  on?: readonly Weekday[];
}
/** Happens every day at this time: `whenever(at("07:00"), …)`. */
export declare function at(time: TimeOfDay, { on }?: AtOptions): Event;
export declare const time: {
  /**
   * Whether it's between these two times of day at home, also over midnight:
   *
   *     const isNight = computed(() => time.isBetween("23:00", "06:00"));
   */
  isBetween(from: TimeOfDay, to: TimeOfDay): boolean;
  /** The day of the week at home. */
  weekday(): Weekday;
  isWeekend(): boolean;
};
/** The sun at home. */
export declare const sun: {
  isUp: () => boolean;
  isDown: () => boolean;
  /** Whether it's lower than this many degrees. At -6 it's too dark outside to read, and at 0 it has just set. */
  isBelow: (degrees: number) => boolean;
  /** Happens each morning when it comes up. */
  rises: Event;
  /** Happens each evening when it goes down. */
  sets: Event;
};
/** What all amounts can do. Compare them with <, >, <= and >=. */
declare abstract class Amount {
  #private;
  constructor(number: number);
  /** Whether this is the same amount. `===` compares two objects and is always false. */
  equals(other: this): boolean;
  /** So that < and > work. */
  valueOf(): number;
  abstract toString(): string;
}
/** An amount of something that can be added up. */
declare abstract class Quantity extends Amount {
  #private;
  plus(other: this): this;
  minus(other: this): this;
  times(factor: number): this;
}
/** How warm something is: `celsius(20)` or `fahrenheit(68)`. */
export declare class Temperature extends Amount {
  private readonly isTemperature;
  get celsius(): number;
  get fahrenheit(): number;
  plus(difference: TemperatureDifference): Temperature;
  minus(difference: TemperatureDifference): Temperature;
  /** How much warmer this is: `inside.differenceTo(outside)`. */
  differenceTo(other: Temperature): TemperatureDifference;
  toString(): string;
}
/** How much warmer or colder something is: `degrees(0.5)`. */
export declare class TemperatureDifference extends Quantity {
  private readonly isTemperatureDifference;
  toString(): string;
}
/** How bright, how far open, how loud or how humid: `percent(60)`. */
export declare class Percent extends Quantity {
  private readonly isPercent;
  get value(): number;
  toString(): string;
}
/** How much electricity something takes right now: `watts(60)`. */
export declare class Power extends Quantity {
  private readonly isPower;
  get watts(): number;
  toString(): string;
}
/** How much electricity something has used: `kilowattHours(1.5)`. */
export declare class Energy extends Quantity {
  private readonly isEnergy;
  get kilowattHours(): number;
  toString(): string;
}
/** What electricity costs, in the money of the home: `perKilowattHour(1.5)`. */
export declare class Price extends Quantity {
  private readonly isPrice;
  get perKilowattHour(): number;
  toString(): string;
}
/** How much light falls on a sensor: `lux(100)`. */
export declare class Illuminance extends Quantity {
  private readonly isIlluminance;
  get lux(): number;
  toString(): string;
}
/** How fast something is, such as the wind: `metersPerSecond(10)` or `kilometersPerHour(36)`. */
export declare class Speed extends Quantity {
  private readonly isSpeed;
  get metersPerSecond(): number;
  get kilometersPerHour(): number;
  toString(): string;
}
/** How much rain or snow falls, as the height of the water: `millimeters(2)`. */
export declare class Precipitation extends Quantity {
  private readonly isPrecipitation;
  get millimeters(): number;
  toString(): string;
}
/** How warm or cool white light is: `kelvin(2700)` is warm, `kelvin(5000)` is cool. */
export declare class LightTemperature extends Amount {
  private readonly isLightTemperature;
  get kelvin(): number;
  toString(): string;
}
/** A color of light: `color("#ff8800")`. */
export declare class Color {
  readonly hex: string;
  constructor(hex: string);
  equals(other: Color): boolean;
  toString(): string;
}
export declare const celsius: (degrees: number) => Temperature;
export declare const fahrenheit: (degrees: number) => Temperature;
/** A difference in degrees Celsius. */
export declare const degrees: (celsius: number) => TemperatureDifference;
/** A difference in degrees Fahrenheit. */
export declare const degreesFahrenheit: (fahrenheit: number) => TemperatureDifference;
export declare const percent: (number: number) => Percent;
export declare const watts: (number: number) => Power;
export declare const kilowatts: (number: number) => Power;
export declare const kilowattHours: (number: number) => Energy;
export declare const perKilowattHour: (number: number) => Price;
export declare const lux: (number: number) => Illuminance;
export declare const metersPerSecond: (number: number) => Speed;
export declare const kilometersPerHour: (number: number) => Speed;
export declare const millimeters: (number: number) => Precipitation;
export declare const kelvin: (number: number) => LightTemperature;
export declare const color: (hex: string) => Color;
interface CheapestOptions {
  /** From this time of day on. Without it, it's the whole day from midnight to midnight. */
  readonly from?: TimeOfDay;
  readonly until?: TimeOfDay;
  /** For what can't pause in between, such as a washing machine. */
  readonly inOneGo?: boolean;
}
/**
 * What electricity costs at home, with the grid fee and all taxes. Somebody has to say in Smart home > Electricity what the
 * home pays. The prices of a day are known from the afternoon before:
 *
 *     keep(hotWater.isOn, () => electricity.isAmongCheapest("4 h", { from: "22:00", until: "06:00" }));
 */
export declare const electricity: {
  /** What a kilowatt-hour costs now. Unknown while the hub doesn't know it. */
  price: Readable<Price>;
  /** Whether this hour is at least 10% cheaper than the day's average, and fewer than six hours of the day are cheaper. */
  isCheap: Readable<boolean>;
  /** Whether this hour is at least 10% above the day's average, and fewer than six hours of the day are more expensive. */
  isExpensive: Readable<boolean>;
  /** Whether it isn't expensive yet, but will be within the next two hours. */
  isExpensiveSoon: Readable<boolean>;
  /**
   * Whether it's now one of the cheapest hours, which are this long together. Each day has as many of them, also while nobody
   * knows the prices. Then they are the first ones, so that the water still gets warm.
   */
  isAmongCheapest(time: Time, { from, until, inOneGo }?: CheapestOptions): boolean;
};
interface Keep extends Subscription {
  readonly label: string | undefined;
}
interface KeepOptions {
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
/** Something whose state can be kept: a state of a device, or a value of the home's own. */
interface Keepable<T> {
  (): T;
  set(value: T): void;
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
export declare function keep<T>(state: Keepable<T>, wanted: () => NoInfer<T> | Unknown | undefined, options?: KeepOptions): Keep;
/** Some devices, the real ones and the virtual ones. Plugs and bulbs that control a lamp aren't in here, because the lamp is. */
interface Devices extends Iterable<Device> {
  /** All that are of this kind: `devices.of(Light)`. */
  of<T extends Device>(kind: Kind<T>): T[];
}
export declare const devices: Devices;
/** A room of the home. Rules get it by its name: `import { bedroom } from "rooms"`. */
declare class Room {
  #private;
  /** All devices in it: `bedroom.devices.of(Light)`. */
  readonly devices: Devices;
  constructor(as: string);
  /** What people call it. */
  get name(): string;
  /** The floor that it's on, if somebody has said so. */
  get floor(): Floor | undefined;
}
/** A floor of the home. Rules get it by its name: `import { upstairs } from "floors"`. */
declare class Floor {
  #private;
  /** All devices in its rooms: `upstairs.devices.of(Light)`. */
  readonly devices: Devices;
  constructor(as: string);
  /** What people call it. */
  get name(): string;
  get rooms(): readonly Room[];
}
/** Something of a device that can be set, such as whether a lamp is on. */
interface State<T> extends Readable<T> {
  /** Asks the device for this. The value changes when the device has said that it is so. */
  set(value: T): void;
  /** Like `set`, but goes on when the device has done it, and throws if it doesn't answer. */
  setAsync(value: T): Promise<void>;
  /** What it will be when everything that was asked for has arrived. Right for a button, and hardly ever for a rule. */
  expected(): T;
  /** Turns true into false, and false into true. */
  toggle(this: State<boolean>): void;
}
/** An event says what it is, such as “Front door opened”. A condition doesn't, so it needs a `label` for people to read. */
type Named<W, O> = W extends Event<any> ? [options?: O] : [options: O & {
  label: string;
}];
/**
 * Runs the function each time that an event happens or a condition becomes true. A condition needs a label, which people
 * read in the app:
 *
 *     whenever(door.opened, () => light.turnOn());
 *     whenever(() => outside.temperature() < celsius(-10), () => tell("everyone", "It's very cold"), { label: "Very cold" });
 *
 * If the condition is true already, the function runs right away. `isCold.becameTrue` is an event and only happens later.
 */
export declare function whenever<W extends Trigger>(what: W, action: Action<W>, ...[options]: Named<W, WheneverOptions>): Reaction;
/** Like `whenever`, but only a single time. */
export declare function once<W extends Trigger>(what: W, action: Action<W>, ...[options]: Named<W, OnceOptions>): Reaction;
/** A class that says what a device is. */
type Kind<T extends Device = Device> = abstract new (...given: never[]) => T;
/** A device at home. All kinds of devices have what is in here. */
export declare abstract class Device {
  #private;
  static [Symbol.hasInstance](it: unknown): boolean;
  readonly name: string;
  /** Whether it answers. While it doesn't, its values are unknown. */
  readonly isReachable: Readable<boolean>;
  /** Makes a virtual device, which shows up in the app like any other, and there in this room. */
  constructor(name: string, room?: Room);
  /** The room that it's in, if somebody has said so. */
  get room(): Room | undefined;
  /** Like `whenever`, but ends with this device. */
  protected readonly whenever: typeof whenever;
  /** Like `once`, but ends with this device. */
  protected readonly once: typeof once;
  /** Like `keep`, but ends with this device. */
  protected readonly keep: typeof keep;
  /** Removes a virtual device and ends everything that it does. The hub does this too when nothing has it any more. */
  dispose(): void;
  [Symbol.dispose](): void;
}
/** Something that can be turned on and off: a light, a plug, a fan or a pump. */
export declare abstract class Switch extends Device {
  abstract readonly isOn: State<boolean>;
  turnOn(): void;
  turnOff(): void;
  toggle(): void;
  /** Goes on when it is on, and throws if it doesn't answer. */
  turnOnAsync(): Promise<void>;
  /** Goes on when it is off, and throws if it doesn't answer. */
  turnOffAsync(): Promise<void>;
}
/** Makes one button work for several: turns all of them off if one is on, and otherwise all of them on. */
export declare function toggleAll(switches: Iterable<Switch>): void;
export declare abstract class Light extends Switch {}
export declare abstract class DimmableLight extends Light {
  /** How bright it is while it's on. Setting it doesn't turn the light on, `dimTo` does. */
  abstract readonly level: State<Percent>;
  /** Turns it on with this brightness. */
  dimTo(level: Percent): void;
}
/** A light whose white can be warmer or cooler. */
export declare abstract class WhiteLight extends DimmableLight {
  /** Setting it doesn't turn the light on. */
  abstract readonly whiteness: State<LightTemperature>;
}
export declare abstract class ColorLight extends DimmableLight {
  /** Setting it doesn't turn the light on. */
  abstract readonly color: State<Color>;
}
/** A plug that something else is plugged into. */
export declare abstract class Plug extends Switch {}
/** A heater that can only be turned on and off. */
export declare abstract class Heater extends Switch {}
export declare abstract class Fan extends Switch {
  abstract readonly speed: State<Percent>;
}
/** Something that measures how much electricity goes through it, such as many plugs. */
export declare abstract class PowerMeter extends Device {
  abstract readonly power: Readable<Power>;
}
export declare abstract class BatteryPowered extends Device {
  /** How full the battery is. */
  abstract readonly battery: Readable<Percent>;
}
/** Something that opens and closes with a motor. */
export declare abstract class Cover extends Device {
  abstract readonly isOpen: Readable<boolean>;
  abstract close(): void;
  abstract stop(): void;
}
/** A blind, curtain, shutter or awning. */
export declare abstract class Blind extends Cover {
  abstract open(): void;
}
/** A blind that can stop anywhere. */
export declare abstract class AdjustableBlind extends Blind {
  /** How far open it is: `percent(100)` is all the way. */
  abstract readonly position: State<Percent>;
}
/** A garage door or a gate. Only people can open one, because somebody could stand there. */
export declare abstract class Gate extends Cover {}
/** A door lock. Rules can lock it, and only people can unlock it. */
export declare abstract class Lock extends Device {
  abstract readonly isLocked: Readable<boolean>;
  abstract lock(): void;
}
/** Something that keeps a temperature. */
export declare abstract class Thermostat extends Device {
  abstract readonly temperature: Readable<Temperature>;
  abstract readonly targetTemperature: State<Temperature>;
  /** Whether it heats right now. */
  abstract readonly isHeating: Readable<boolean>;
  /** Whether it cools right now, for one that can. */
  readonly isCooling?: Readable<boolean>;
  /** The lowest and the highest target that people can set in the app. */
  readonly limits?: readonly [Temperature, Temperature];
}
/** Something with a few modes to choose from, such as "heat", "cool" and "off". */
export declare abstract class MultiMode extends Device {
  abstract readonly mode: State<string>;
}
export declare abstract class Valve extends Device {
  abstract readonly isOpen: Readable<boolean>;
  abstract open(): void;
  abstract close(): void;
}
export declare abstract class MediaPlayer extends Device {
  abstract readonly isPlaying: Readable<boolean>;
  abstract play(): void;
  abstract pause(): void;
}
/** A loudspeaker, a TV or anything else that plays with a volume. */
export declare abstract class Speaker extends MediaPlayer {
  abstract readonly volume: State<Percent>;
}
/** A button of a remote control. */
type RemoteButton = "up" | "down" | "left" | "right" | "ok" | "back" | "home" | "exit" | "settings" | "info" | "guide" | "source" | "volume_up" | "volume_down" | "mute" | "channel_up" | "channel_down" | "channels" | "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "red" | "green" | "yellow" | "blue" | "play" | "pause" | "stop" | "rewind" | "forward" | "record" | "subtitles";
/** A TV that can be turned on and off. Which of its inputs it shows is its `mode`, such as "HDMI". */
export declare abstract class Television extends Speaker {
  abstract readonly isOn: State<boolean>;
  abstract readonly isMuted: State<boolean>;
  /** The app on the screen, such as "Netflix". Setting it opens the app, and turns the TV on for that. */
  abstract readonly app: State<string>;
  /** Presses a button of its remote control. */
  abstract press(button: RemoteButton): void;
  turnOn(): void;
  turnOff(): void;
}
export declare abstract class Vacuum extends Device {
  abstract readonly isRunning: Readable<boolean>;
  abstract start(): void;
  /** Sends it back to its station. */
  abstract dock(): void;
}
/** A washing machine, dishwasher, oven or anything else that has something to do for a while. */
export declare abstract class Appliance extends Device {
  abstract readonly isRunning: Readable<boolean>;
}
/** Sets several devices at once, such as "Good night". */
export declare abstract class Scene extends Device {
  abstract start(): void;
}
export declare abstract class Button extends Device {
  /** Happens at once, each time that somebody presses it. */
  abstract readonly pressed: Event;
  /** Happens when somebody has pressed it twice in a row. `pressed` has happened twice by then. */
  abstract readonly pressedTwice: Event;
  /** Happens while somebody holds it down. */
  abstract readonly heldDown: Event;
  abstract readonly released: Event;
}
export declare abstract class TemperatureSensor extends Device {
  abstract readonly temperature: Readable<Temperature>;
}
export declare abstract class HumiditySensor extends Device {
  abstract readonly humidity: Readable<Percent>;
}
export declare abstract class MotionSensor extends Device {
  abstract readonly hasMotion: Readable<boolean>;
}
/** A sensor at a door or a window. */
export declare abstract class ContactSensor extends Device {
  abstract readonly isOpen: Readable<boolean>;
  /** Happens each time that it opens. */
  get opened(): Event;
  /** Happens each time that it closes. */
  get closed(): Event;
}
export declare abstract class WaterSensor extends Device {
  abstract readonly isWet: Readable<boolean>;
}
export declare abstract class SmokeAlarm extends Device {
  abstract readonly hasSmoke: Readable<boolean>;
}
export declare abstract class RainSensor extends Device {
  abstract readonly isRaining: Readable<boolean>;
}
export declare abstract class LightSensor extends Device {
  abstract readonly illuminance: Readable<Illuminance>;
}
/** Anything else that measures something. */
export declare abstract class Sensor extends Device {
  abstract readonly value: Readable<number>;
  abstract readonly unit: string | undefined;
}
/** Anything else that says yes or no. */
export declare abstract class YesNoSensor extends Device {
  abstract readonly isTrue: Readable<boolean>;
}
/** A value that is set at a later time. */
interface Planned<T> {
  readonly at: Date;
  readonly value: T;
}
/** A value of the home's own. With `export`, people see it in the app and can set it. It keeps its value over a restart. */
interface Observable<T> extends Observable$1<T> {
  setAsync(value: T): Promise<void>;
  /** The same as the value, because nothing has to answer first. */
  expected(): T;
  /**
   * Plans to set this at a later time, such as `houseMode.setAt("18:00", "Home")`. A time of day is the next one. There can
   * be several plans. They hold over a restart, and people see them in the app and can cancel them. Heating for a
   * `RoomThermostat` starts early enough before it.
   */
  setAt(when: Date | TimeOfDay, value: T): void;
  /** What is planned, the next one first. */
  planned(): readonly Planned<T>[];
  /** Cancels all that is planned for it. */
  cancelPlans(): void;
}
interface ValueOptions {
  /** What people see for this in the app. Without it, they see its name in words. */
  label?: string;
}
/**
 * Makes a value of the home's own:
 *
 *     export const guests = observable(false, { label: "We have guests" });
 *
 * With `export`, people see it in the app and can set it, and other files can use it. It keeps its value over a restart.
 */
export declare function observable<T>(value: T | Unknown, options?: ValueOptions): Observable<T>;
export declare function observable<T>(): Observable<T>;
/** One of a few modes, such as how the house is used. */
export interface Mode<T extends string> extends Observable<T> {
  set(value: T): void;
  setAt(when: Date | TimeOfDay, value: T): void;
  /** All that there are. */
  readonly modes: readonly T[];
}
/**
 * Makes a mode that people choose in the app. It begins with the first one:
 *
 *     export const houseMode = new Mode("House", ["Normal", "Vacation", "Guests"]);
 */
export declare const Mode: new <const T extends string>(name: string, modes: readonly [T, ...T[]]) => Mode<T>;
type All = [AdjustableBlind, Appliance, BatteryPowered, Blind, Button, ColorLight, ContactSensor, Cover, DimmableLight, Fan, Gate, Heater, HumiditySensor, Light, LightSensor, Lock, MediaPlayer, MotionSensor, MultiMode, Plug, PowerMeter, RainSensor, Scene, Sensor, SmokeAlarm, Speaker, Switch, Television, TemperatureSensor, Thermostat, Vacuum, Valve, WaterSensor, WhiteLight, YesNoSensor];
type KindsOf<T, Of = All> = Of extends [infer Kind, ...infer Others] ? (T extends Kind ? Kind : unknown) & KindsOf<T, Others> : unknown;
/** A function or a class of a file for everyone. Its name is there to be read in a mistake. */
interface OnlyItsDevicesAndValuesCanBeUsedHere {
  readonly why: "An automation for some people and one for everyone run apart from each other";
}
/** What something in a file for everyone is for a file that only some people can see. */
type Borrowed<T> = T extends Device ? Device & KindsOf<T> : T extends Mode<infer Name> ? State<Name> & {
  readonly modes: readonly Name[];
} : T extends Observable<infer Of> ? State<Of> : T extends Readable<infer Of> ? Readable<Of> : OnlyItsDevicesAndValuesCanBeUsedHere;
/** Everybody at home, by name. The hub fills this in, so that a name that nobody has is an error. */
interface People {}
type Person = keyof People extends never ? string : keyof People;
/** Sends a message to somebody at home, or to everyone: `tell("everyone", "The washing is done")`. */
export declare function tell(whom: Person | "everyone", words: string): void;
/** Something that shows that someone is there. */
interface Sign {
  /** The motion sensor, the sensor at the door or the button. */
  readonly device: Device;
  /** When it was, or when it began if it goes on. */
  readonly at: Date;
}
/**
 * Signs of someone in the house: motion, a door or window that was opened or closed, or a button that was pressed. Motion
 * while a robot vacuum runs doesn't count.
 */
export declare const presence: {
  /**
   * Whether someone was noticed in this time. If not, they may still be there, such as asleep:
   *
   *     const isAway = () => houseMode() === "Vacation" && presence.someoneNoticedWithin("1 h")();
   *     whenever(isAway, () => tell("everyone", "Someone is in the house"), { label: "Someone is there during the vacation" });
   */
  someoneNoticedWithin(time: Time): Computed<boolean>;
  /** The last sign, or one that goes on. Unknown until there is one, also after a restart of the hub. */
  lastSign: Readable<Sign>;
};
type Work = "heat" | "cool";
interface RoomClimate {
  /** What measures the temperature of the room. With several, it's the average. A thermostat also knows it itself. */
  sensors?: readonly TemperatureSensor[];
  /**
   * What heats the room, the best first. A switch, such as a heater on a plug, goes on and off. A thermostat or a heat pump
   * gets the target. All but the first only help when the room stays more than 1° too cold for half an hour, or when those
   * before can't heat.
   */
  heatWith?: readonly (Switch | Thermostat)[];
  /**
   * What cools the room in the same way, such as a heat pump or a fan. People then choose in the app whether the room is
   * heated or cooled. It never does both, and doesn't change between the two by itself.
   */
  coolWith?: readonly (Switch | Thermostat)[];
  /** The temperature to begin with, until somebody sets another one. Without this, it's 20°. */
  target?: Temperature;
  /**
   * Usually the room begins to get warmer before a higher target counts, so that it's as warm as it should be in time. The
   * hub learns how long that takes. It knows the target of later from a `keep` with the time of day, and from `setAt`. With
   * `false`, the room begins when the target changes.
   */
  earlyStart?: boolean;
  /**
   * While electricity is expensive, the room may be this much colder than the target, or warmer if it's cooled. In the two
   * hours before that, it's as much the other way, so that it stays comfortable for longer. Whoever sets a target by hand
   * meanwhile gets exactly that. At most 3°, and nothing happens as long as the hub doesn't know the prices:
   * `saveWhenExpensive: degrees(1)`.
   */
  saveWhenExpensive?: TemperatureDifference;
}
/**
 * Keeps one temperature in a room. People set it in the app, like at a thermostat:
 *
 *     import { bedroom } from "rooms";
 *     export const temperature = new RoomThermostat(bedroom, { sensors: [bedroomSensor], heatWith: [heatPump, bedroomHeater] });
 *
 * It's in that room in the app, and has its name. Without rooms, give it a name instead.
 * For a schedule, keep the target equal to something with the time of day. The room begins early enough to be warm then:
 *
 *     keep(temperature.targetTemperature, () => time.isBetween("06:30", "22:30") ? celsius(21) : celsius(18));
 *
 * A heat pump that several rooms share belongs to only one of them. If no sensor answers for 15 minutes, switches go off.
 */
export declare class RoomThermostat extends Thermostat implements MultiMode {
  #private;
  readonly targetTemperature: Observable<Temperature>;
  /**
   * What the room works towards right now: the target, or already the next one while it gets ready for that, and a bit more
   * or less because of the price of electricity.
   */
  readonly activeTarget: Readable<Temperature>;
  /** How far that is from the target because of the price of electricity. */
  readonly becauseOfPrice: Readable<TemperatureDifference>;
  /** "heat" or "cool", if there is something for it, and "off". */
  readonly mode: Mode<Work | "off">;
  readonly temperature: Readable<Temperature>;
  readonly isHeating: Readable<boolean>;
  readonly isCooling: Readable<boolean>;
  /** The names of those that heat right now. */
  readonly heatingWith: Readable<readonly string[]>;
  /** The names of those that cool right now. */
  readonly coolingWith: Readable<readonly string[]>;
  readonly limits: readonly [Temperature, Temperature];
  constructor(room: Room | string, { sensors, heatWith, coolWith, target, earlyStart, saveWhenExpensive }: RoomClimate);
}
/**
 * Sets several devices at once, each time that somebody starts it:
 *
 *     export const movieNight = new VirtualScene("Movie night", () => {
 *       ceiling.turnOff();
 *       shelf.dimTo(percent(20));
 *     });
 *
 * People start it in the app, and so can a button or a rule with `movieNight.start()`.
 */
export declare class VirtualScene extends Scene {
  #private;
  constructor(name: string, action: () => void, room?: Room);
  start(): void;
}
/** A message that an automation has sent during a test. */
interface Message {
  /** A name, or `"everyone"`. */
  readonly to: string;
  readonly words: string;
}
/** The home that a test runs in. Each step has happened, with everything that follows from it, once its `await` is over. */
interface TestHome {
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
interface TestPrice {
  /** How long it stays like that. The last one stays until the end. */
  readonly for?: Time;
  readonly price: Price;
}
/** Some weather in a test. What is left out is as it was at the start: 10 °C outside, dry, a light wind and some clouds. */
interface TestWeather {
  /** How long it stays like that. The last one stays until the end. */
  readonly for?: Time;
  readonly temperature?: Temperature;
  /** In an hour. */
  readonly precipitation?: Precipitation;
  readonly wind?: Speed;
  readonly gusts?: Speed;
  readonly clouds?: Percent;
}
interface TestOptions {
  /** The day on which it begins, at midnight, such as `"2026-12-24"`. Otherwise it's a Wednesday in March. */
  on?: `${number}-${number}-${number}`;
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
export declare function test(words: string, run: (home: TestHome) => Promise<void>, { on }?: TestOptions): void;
/** Says what has to be true at this moment of a test: `expect(!hallLamp.isOn())`. */
export declare function expect(condition: boolean): void;
/**
 * The weather at home. It comes from the forecast that the hub also shows on Home, hour by hour. What it will be is known for
 * some days, too:
 *
 *     const staysDry = computed(() => !weather.isWet() && weather.isWet.ahead("3 h")().length === 0);
 */
export declare const weather: {
  temperature: Readable<Temperature>;
  /** Whether it rains or snows. */
  isWet: Readable<boolean>;
  /** How much rain or snow falls in an hour. */
  precipitation: Readable<Precipitation>;
  wind: Readable<Speed>;
  /** The strongest wind in between. */
  gusts: Readable<Speed>;
  /** How much of the sky is covered. */
  clouds: Readable<Percent>;
};
export type { AtOptions, Borrowed, Changed, CheapestOptions, Computed, Devices, Event, FireableEvent, Floor, Keep, KeepOptions, Kind, Loaded, Message, Observable, ObservableMap, ObservableSet, OnceOptions, OnlyItsDevicesAndValuesCanBeUsedHere, People, Reaction, Readable, RemoteButton, Room, RoomClimate, RunContext, Scope, Sign, State, Subscription, TestHome, TestOptions, TestPrice, TestWeather, Time, TimeOfDay, Trigger, Unknown, UntilOptions, ValueOptions, Weekday, WheneverOptions };