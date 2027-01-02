// Amounts with a unit. A plain number could be Celsius or Fahrenheit, watts or kilowatts, so nothing here takes one without
// saying which.

/** What all amounts can do. Compare them with <, >, <= and >=. */
export abstract class Amount {
  /** In the unit that everything here is kept in. */
  readonly #number: number;

  constructor(number: number) {
    if (!Number.isFinite(number)) throw new RangeError(`${number} isn't an amount.`);
    this.#number = number;
  }

  /** Whether this is the same amount. `===` compares two objects and is always false. */
  equals(other: this): boolean {
    return other instanceof Amount && other.constructor === this.constructor && Math.abs(other.#number - this.#number) < 1e-9;
  }

  /** So that < and > work. */
  valueOf(): number {
    return this.#number;
  }

  abstract toString(): string;
}

const round = (number: number, digits: number) => String(Number(number.toFixed(digits)));

/** An amount of something that can be added up. */
abstract class Quantity extends Amount {
  plus(other: this): this {
    return this.#of(this.valueOf() + other.valueOf());
  }

  minus(other: this): this {
    return this.#of(this.valueOf() - other.valueOf());
  }

  times(factor: number): this {
    return this.#of(this.valueOf() * factor);
  }

  #of(number: number): this {
    return new (this.constructor as new (number: number) => this)(number);
  }
}

/** How warm something is: `celsius(20)` or `fahrenheit(68)`. */
export class Temperature extends Amount {
  declare private readonly isTemperature: true;

  get celsius(): number {
    return this.valueOf();
  }

  get fahrenheit(): number {
    return this.valueOf() * 1.8 + 32;
  }

  plus(difference: TemperatureDifference): Temperature {
    return new Temperature(this.valueOf() + difference.valueOf());
  }

  minus(difference: TemperatureDifference): Temperature {
    return new Temperature(this.valueOf() - difference.valueOf());
  }

  /** How much warmer this is: `inside.differenceTo(outside)`. */
  differenceTo(other: Temperature): TemperatureDifference {
    return new TemperatureDifference(this.valueOf() - other.valueOf());
  }

  override toString(): string {
    return `${round(this.valueOf(), 1)} °C`;
  }
}

/** How much warmer or colder something is: `degrees(0.5)`. */
export class TemperatureDifference extends Quantity {
  declare private readonly isTemperatureDifference: true;

  override toString(): string {
    return `${round(this.valueOf(), 1)} °C`;
  }
}

/** How bright, how far open, how loud or how humid: `percent(60)`. */
export class Percent extends Quantity {
  declare private readonly isPercent: true;

  get value(): number {
    return this.valueOf();
  }

  override toString(): string {
    return `${round(this.valueOf(), 1)}%`;
  }
}

/** How much electricity something takes right now: `watts(60)`. */
export class Power extends Quantity {
  declare private readonly isPower: true;

  get watts(): number {
    return this.valueOf();
  }

  override toString(): string {
    return `${round(this.valueOf(), 1)} W`;
  }
}

/** How much electricity something has used: `kilowattHours(1.5)`. */
export class Energy extends Quantity {
  declare private readonly isEnergy: true;

  get kilowattHours(): number {
    return this.valueOf();
  }

  override toString(): string {
    return `${round(this.valueOf(), 2)} kWh`;
  }
}

/** What the home pays in, such as `NOK`. */
let currency = "";
export const setCurrency = (to: string | undefined): void => void (currency = to ?? "");

/** What electricity costs, in the money of the home: `perKilowattHour(1.5)`. */
export class Price extends Quantity {
  declare private readonly isPrice: true;

  get perKilowattHour(): number {
    return this.valueOf();
  }

  override toString(): string {
    return currency ? `${round(this.valueOf(), 2)} ${currency}/kWh` : `${round(this.valueOf(), 2)} per kWh`;
  }
}

/** How much light falls on a sensor: `lux(100)`. */
export class Illuminance extends Quantity {
  declare private readonly isIlluminance: true;

  get lux(): number {
    return this.valueOf();
  }

  override toString(): string {
    return `${round(this.valueOf(), 0)} lx`;
  }
}

/** How fast something is, such as the wind: `metersPerSecond(10)` or `kilometersPerHour(36)`. */
export class Speed extends Quantity {
  declare private readonly isSpeed: true;

  get metersPerSecond(): number {
    return this.valueOf();
  }

  get kilometersPerHour(): number {
    return this.valueOf() * 3.6;
  }

  override toString(): string {
    return `${round(this.valueOf(), 1)} m/s`;
  }
}

/** How much rain or snow falls, as the height of the water: `millimeters(2)`. */
export class Precipitation extends Quantity {
  declare private readonly isPrecipitation: true;

  get millimeters(): number {
    return this.valueOf();
  }

  override toString(): string {
    return `${round(this.valueOf(), 1)} mm`;
  }
}

/** How warm or cool white light is: `kelvin(2700)` is warm, `kelvin(5000)` is cool. */
export class LightTemperature extends Amount {
  declare private readonly isLightTemperature: true;

  get kelvin(): number {
    return this.valueOf();
  }

  override toString(): string {
    return `${round(this.valueOf(), 0)} K`;
  }
}

/** A color of light: `color("#ff8800")`. */
export class Color {
  readonly hex: string;

  constructor(hex: string) {
    if (!/^#[0-9a-f]{6}$/i.test(hex)) throw new TypeError(`${JSON.stringify(hex)} isn't a color. Write it like "#ff8800".`);
    this.hex = hex.toLowerCase();
  }

  equals(other: Color): boolean {
    return other instanceof Color && other.hex === this.hex;
  }

  toString(): string {
    return this.hex;
  }
}

export const celsius = (degrees: number): Temperature => new Temperature(degrees);
export const fahrenheit = (degrees: number): Temperature => new Temperature((degrees - 32) / 1.8);
/** A difference in degrees Celsius. */
export const degrees = (celsius: number): TemperatureDifference => new TemperatureDifference(celsius);
/** A difference in degrees Fahrenheit. */
export const degreesFahrenheit = (fahrenheit: number): TemperatureDifference => new TemperatureDifference(fahrenheit / 1.8);
export const percent = (number: number): Percent => new Percent(number);
export const watts = (number: number): Power => new Power(number);
export const kilowatts = (number: number): Power => new Power(number * 1000);
export const kilowattHours = (number: number): Energy => new Energy(number);
export const perKilowattHour = (number: number): Price => new Price(number);
export const lux = (number: number): Illuminance => new Illuminance(number);
export const metersPerSecond = (number: number): Speed => new Speed(number);
export const kilometersPerHour = (number: number): Speed => new Speed(number / 3.6);
export const millimeters = (number: number): Precipitation => new Precipitation(number);
export const kelvin = (number: number): LightTemperature => new LightTemperature(number);
export const color = (hex: string): Color => new Color(hex);

/** How each of them is written down, and what people see behind the number. */
const WRITTEN: readonly (readonly [name: string, kind: new (number: never) => object, unit: string | undefined])[] = [
  ["temperature", Temperature, "°C"],
  ["difference", TemperatureDifference, "°C"],
  ["percent", Percent, "%"],
  ["power", Power, "W"],
  ["energy", Energy, "kWh"],
  ["price", Price, "/kWh"],
  ["illuminance", Illuminance, "lx"],
  ["speed", Speed, "m/s"],
  ["precipitation", Precipitation, "mm"],
  ["lightTemperature", LightTemperature, "K"],
  ["color", Color, undefined],
];

/** The value in a form that JSON can hold. Undefined if there is none. */
export function pack(value: unknown): unknown {
  const known = WRITTEN.find(([, kind]) => value instanceof kind);
  if (known) return { $: known[0], of: value instanceof Color ? value.hex : Number(value) };
  if (typeof value === "function" || typeof value === "symbol") return undefined;
  return inEach(value, pack);
}

export function unpack(packed: unknown): unknown {
  const name = (packed as { $?: unknown } | null)?.$;
  const known = WRITTEN.find(([known]) => known === name);
  return known ? new known[1]((packed as { of: never }).of) : inEach(packed, unpack);
}

/** Lists and plain objects can have such values in them. */
function inEach(value: unknown, change: (value: unknown) => unknown): unknown {
  if (Array.isArray(value)) return value.map(change);
  if (typeof value !== "object" || value === null || Object.getPrototypeOf(value) !== Object.prototype) return value;
  return Object.fromEntries(Object.entries(value).map(([name, one]) => [name, change(one)]));
}

/** The unit of an amount, for whoever shows it. */
export const unitOf = (value: unknown): string | undefined =>
  value instanceof Price ? `${currency}/kWh` : WRITTEN.find(([, kind]) => value instanceof kind)?.[2];
