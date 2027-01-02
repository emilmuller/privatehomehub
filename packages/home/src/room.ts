// The temperature of a room: one target, and whatever heats or cools the room reaches it.

import { computed, type Readable } from "../../observable/src/index.ts";
import { accessor, Derived, readable } from "../../observable/src/inside.ts";
import { EarlyStart, setByHand, startsEarly, type Work } from "./early.ts";
import { electricity } from "./electricity.ts";
import { implement, MultiMode, Switch, Thermostat, type Device, type TemperatureSensor } from "./kinds.ts";
import { Mode, observable, type Observable } from "./own.ts";
import type { Room } from "./rooms.ts";
import { celsius, degrees, type Temperature, type TemperatureDifference } from "./units.ts";

/** So far it may be from the target before something goes on or off, in °C. Otherwise it would do so every minute. */
const BAND = 0.3;
/** With so much missing, one heater isn't enough, if that lasts. */
const TOO_FAR = 1;
const MINUTES_TO_HELP = 30;
/** Nobody wants a room to be colder or warmer, and a mistake must not heat it to 60°. */
const LIMITS = [celsius(5), celsius(30)] as const;
/** It should only save money, and not become uncomfortable. */
const MOST_BY_PRICE = 3;

/** Modes in which a heat pump doesn't do it. */
const CANNOT: Readonly<Record<Work, readonly string[]>> = {
  heat: ["off", "cool", "dry", "fan", "fan_only"],
  cool: ["off", "heat", "dry", "fan", "fan_only"],
};

export interface RoomClimate {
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

/** A computed with a function that keeps something from one time to the next. */
const remembering = <T>(work: () => T): Readable<T> => accessor(new Derived(work, undefined, true), readable) as unknown as Readable<T>;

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
export class RoomThermostat extends Thermostat implements MultiMode {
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
  override readonly isCooling: Readable<boolean>;
  /** The names of those that heat right now. */
  readonly heatingWith: Readable<readonly string[]>;
  /** The names of those that cool right now. */
  readonly coolingWith: Readable<readonly string[]>;
  override readonly limits = LIMITS;

  constructor(room: Room | string, { sensors = [], heatWith = [], coolWith = [], target = celsius(20), earlyStart = true, saveWhenExpensive }: RoomClimate) {
    const name = typeof room === "string" ? room : room.name;
    super(name, typeof room === "string" ? undefined : room);
    // It is called like its room, also when that gets another name.
    if (typeof room !== "string") Object.defineProperty(this, "name", { get: () => room.name, enumerable: true });
    this.targetTemperature = observable(target);
    const devices = [...new Set([...heatWith, ...coolWith])];
    const measured = [...sensors, ...(sensors.length ? [] : devices.filter((device) => device instanceof Thermostat))];
    if (!devices.length) throw new TypeError(`“${name}” needs something in heatWith or coolWith.`);
    if (!measured.length) throw new TypeError(`“${name}” needs a sensor for the temperature.`);
    const works = ([["heat", heatWith], ["cool", coolWith]] as const).filter(([, devices]) => devices.length).map(([work]) => work);
    this.mode = new Mode<Work | "off">("Mode", [works[0]!, ...works.slice(1), "off"]);
    this.temperature = computed(() => average(measured));
    const at = (work: Work, devices: readonly (Switch | Thermostat)[]) =>
      computed(() => (this.mode() === work ? devices.filter((device) => does(device, work).ifUnknown(false)).map((device) => device.name) : []));
    [this.heatingWith, this.coolingWith] = [at("heat", heatWith), at("cool", coolWith)];
    [this.isHeating, this.isCooling] = [computed(() => this.heatingWith().length > 0), computed(() => this.coolingWith().length > 0)];

    const work = () => {
      const mode = this.mode();
      return mode === "off" ? undefined : mode;
    };
    const early = earlyStart ? new EarlyStart({ work, temperature: this.temperature, target: this.targetTemperature }) : undefined;
    if (early) startsEarly(this, early);
    const most = Math.min(MOST_BY_PRICE, Math.max(0, saveWhenExpensive?.valueOf() ?? 0));
    const byPrice = (this.becauseOfPrice = most ? savedBy(most, work, this.targetTemperature) : computed(() => degrees(0)));
    const wanted = (this.activeTarget = computed(() => {
      const next = early?.next();
      const wanted = (next?.hasBegun ? next.target : this.targetTemperature()).plus(byPrice());
      return wanted < LIMITS[0] ? LIMITS[0] : wanted > LIMITS[1] ? LIMITS[1] : wanted;
    }));
    const efforts = { heat: new Effort("heat", heatWith, this.temperature, wanted), cool: new Effort("cool", coolWith, this.temperature, wanted) };
    /** What the room wants right now from those that can do it. */
    const effortOf = (device: Switch | Thermostat): Effort | undefined => {
      const mode = this.mode();
      return mode !== "off" && efforts[mode].devices.includes(device) ? efforts[mode] : undefined;
    };
    for (const device of devices) {
      if (device instanceof Thermostat) {
        this.keep(device.targetTemperature, () => {
          const effort = effortOf(device);
          // One without modes can't be turned off.
          if (!effort) return device instanceof MultiMode ? undefined : LIMITS[0];
          return effort.targetOf(device);
        });
        if (device instanceof MultiMode) this.#follow(device, effortOf);
      } else {
        this.keep(device.isOn, () => effortOf(device)?.needs(device) ?? false, { failSafe: "off" });
      }
    }
  }

  /** Changes its mode together with the one of the room. Which mode it has in between is up to people. */
  #follow(device: Thermostat & MultiMode, effortOf: (device: Thermostat) => Effort | undefined): void {
    this.whenever(this.mode.changed, () => {
      const work = effortOf(device)?.work;
      if (!work) device.mode.set("off");
      else if (CANNOT[work].includes(device.mode.ifUnknown(""))) device.mode.set(work);
    });
  }
}
implement(RoomThermostat, () => [MultiMode]);

/** How much warmer or colder a room is because of the price: less while it's expensive, and a bit in store before that. */
function savedBy(most: number, work: () => Work | undefined, target: Readable<Temperature>): Readable<TemperatureDifference> {
  const isSet = setByHand(target);
  let before = 0;
  let isRefused = false;
  return remembering(() => {
    const [does, isByHand] = [work(), isSet()];
    const now = electricity.isExpensive.ifUnknown(false) ? -1 : electricity.isExpensiveSoon.ifUnknown(false) ? 1 : 0;
    // Somebody wants exactly this temperature, until the price is another one.
    isRefused = now === before && (isRefused || isByHand);
    before = now;
    return degrees(isRefused || !does || !now ? 0 : does === "heat" ? now * most : -now * most);
  });
}

function average(all: readonly { readonly temperature: Readable<Temperature> }[]): Temperature {
  const known = all.map((one) => one.temperature.ifUnknown(undefined)).filter((one) => one !== undefined);
  // It is unknown then.
  if (!known.length) return all[0]!.temperature();
  return celsius(known.reduce((sum, one) => sum + one.celsius, 0) / known.length);
}

/** How a room gets warmer, or colder. */
class Effort {
  readonly work: Work;
  readonly devices: readonly (Switch | Thermostat)[];
  readonly #target: Readable<Temperature>;
  readonly #wants: Readable<boolean>;
  readonly #needed: Readable<boolean>[];

  constructor(work: Work, devices: readonly (Switch | Thermostat)[], now: Readable<Temperature>, target: Readable<Temperature>) {
    [this.work, this.devices, this.#target] = [work, devices, target];
    // How much warmer or colder it has to get, without the errors of fractions.
    const missing = computed(() => Math.round((target().celsius - now().celsius) * (work === "heat" ? 100 : -100)) / 100);
    let wanted = false;
    this.#wants = remembering(() => (wanted = missing() > BAND || (wanted && missing() > -BAND)));
    const isTooFar = computed(() => missing() > TOO_FAR);
    this.#needed = devices.map((_, index) => {
      const before = devices.slice(0, index);
      const hasWaited = isTooFar.hasBeenTrueFor(`${Math.max(1, index) * MINUTES_TO_HELP} min`);
      let helped = false;
      // Both remember something, so each of them is worked out every time.
      return remembering(() => {
        const [has, wants] = [hasWaited(), this.#wants()];
        helped = has || (helped && wants);
        return helped || !before.some((device) => can(device, work));
      });
    });
  }

  #isNeeded(device: Switch | Thermostat): Readable<boolean> {
    return this.#needed[this.devices.indexOf(device)]!;
  }

  /** Whether something that only goes on and off has to be on. */
  needs(device: Switch): boolean {
    const [wants, isNeeded] = [this.#wants(), this.#isNeeded(device)()];
    return wants && isNeeded;
  }

  /** What a thermostat is set to. One that isn't needed yet waits a bit further away. */
  targetOf(device: Thermostat): Temperature {
    if (this.#isNeeded(device).ifUnknown(false)) return this.#target();
    return this.work === "heat" ? this.#target().minus(degrees(TOO_FAR)) : this.#target().plus(degrees(TOO_FAR));
  }
}

/** Whether a device does this right now. */
function does(device: Switch | Thermostat, work: Work): Readable<boolean> {
  if (!(device instanceof Thermostat)) return device.isOn;
  return work === "heat" ? device.isHeating : (device.isCooling ?? NEVER);
}
const NEVER = computed(() => false);

function can(device: Device, work: Work): boolean {
  if (!device.isReachable()) return false;
  return !(device instanceof MultiMode) || !CANNOT[work].includes(device.mode.ifUnknown(""));
}
