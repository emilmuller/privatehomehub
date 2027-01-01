// The temperature of a room: one target, and whatever heats the room reaches it.

import { computed, type Readable } from "../../observable/src/index.ts";
import { implement, MultiMode, Switch, Thermostat, type Device, type TemperatureSensor } from "./kinds.ts";
import { Mode, observable, type Observable } from "./own.ts";
import type { Room } from "./rooms.ts";
import { celsius, degrees, type Temperature } from "./units.ts";

/** So far it may be from the target before a heater goes on or off. Otherwise it would do so every minute. */
const BAND = degrees(0.3);
/** With so much less than the target, one heater isn't enough, if that lasts. */
const TOO_COLD = degrees(1);
const MINUTES_TO_HELP = 30;
/** Nobody wants a room to be colder or warmer, and a mistake must not heat it to 60°. */
const LIMITS = [celsius(5), celsius(30)] as const;
/** Modes in which a heat pump doesn't heat. */
const NO_HEAT = ["off", "cool", "dry", "fan", "fan_only"];

export interface RoomHeating {
  /** What measures the temperature of the room. With several, it's the average. A thermostat also knows it itself. */
  sensors?: readonly TemperatureSensor[];
  /**
   * What heats the room, the best first. A switch, such as a heater on a plug, goes on and off. A thermostat or a heat pump
   * gets the target. All but the first only help when the room stays more than 1° too cold for half an hour, or when those
   * before can't heat.
   */
  heatWith: readonly (Switch | Thermostat)[];
  /** The temperature to begin with, until somebody sets another one. Without this, it's 20°. */
  target?: Temperature;
}

/**
 * Keeps one temperature in a room. People set it in the app, like at a thermostat:
 *
 *     import { bedroom } from "rooms";
 *     export const temperature = new RoomThermostat(bedroom, { sensors: [bedroomSensor], heatWith: [heatPump, bedroomHeater] });
 *
 * It's in that room in the app, and has its name. Without rooms, give it a name instead.
 * A heat pump that several rooms share belongs to only one of them. If no sensor answers for 15 minutes, switches go off.
 */
export class RoomThermostat extends Thermostat implements MultiMode {
  readonly targetTemperature: Observable<Temperature>;
  readonly mode = new Mode("Mode", ["heat", "off"]);
  readonly temperature: Readable<Temperature>;
  readonly isHeating: Readable<boolean>;
  /** The names of those that heat right now. */
  readonly heatingWith: Readable<readonly string[]>;
  override readonly limits = LIMITS;

  constructor(room: Room | string, { sensors = [], heatWith, target = celsius(20) }: RoomHeating) {
    const name = typeof room === "string" ? room : room.name;
    super(name, typeof room === "string" ? undefined : room);
    // It is called like its room, also when that gets another name.
    if (typeof room !== "string") Object.defineProperty(this, "name", { get: () => room.name, enumerable: true });
    this.targetTemperature = observable(target);
    const measured = [...sensors, ...(sensors.length ? [] : heatWith.filter((heater) => heater instanceof Thermostat))];
    if (!heatWith.length) throw new TypeError(`“${name}” needs something in heatWith.`);
    if (!measured.length) throw new TypeError(`“${name}” needs a sensor for the temperature.`);
    this.temperature = computed(() => average(measured));
    this.heatingWith = computed(() => heatWith.filter((heater) => heats(heater).ifUnknown(false)).map((heater) => heater.name));
    this.isHeating = computed(() => this.mode() === "heat" && this.heatingWith().length > 0);

    const isOn = computed(() => this.mode() === "heat");
    const wantedTemperature = computed(() => {
      const wanted = this.targetTemperature();
      return wanted < LIMITS[0] ? LIMITS[0] : wanted > LIMITS[1] ? LIMITS[1] : wanted;
    });
    let wanted = false;
    const wantsHeat = computed(() => {
      const [now, target] = [this.temperature(), wantedTemperature()];
      wanted = now < target.minus(BAND) || (wanted && now < target.plus(BAND));
      return wanted;
    });
    const isTooCold = computed(() => this.temperature() < wantedTemperature().minus(TOO_COLD));

    heatWith.forEach((heater, index) => {
      const before = heatWith.slice(0, index);
      const hasWaited = isTooCold.hasBeenTrueFor(`${Math.max(1, index) * MINUTES_TO_HELP} min`);
      let helped = false;
      // These two remember something, so each of them is worked out every time.
      const isNeeded = computed(() => {
        const [has, wants] = [hasWaited(), wantsHeat()];
        helped = has || (helped && wants);
        return helped || !before.some(canHeat);
      });
      if (heater instanceof Thermostat) {
        this.keep(heater.targetTemperature, () => {
          if (!isOn()) return undefined;
          return isNeeded.ifUnknown(false) ? wantedTemperature() : wantedTemperature().minus(TOO_COLD);
        });
        if (heater instanceof MultiMode) this.#follow(heater);
      } else {
        this.keep(heater.isOn, () => {
          const [wants, needed] = [wantsHeat(), isNeeded()];
          return isOn() && wants && needed;
        }, { failSafe: "off" });
      }
    });
  }

  /** Turns it off and on together with the room. Which mode it has in between is up to people. */
  #follow(heater: MultiMode): void {
    this.whenever(this.mode.changed, () => {
      if (this.mode() === "off") heater.mode.set("off");
      else if (heater.mode.ifUnknown("") === "off") heater.mode.set("heat");
    });
  }
}
implement(RoomThermostat, () => [MultiMode]);

function average(all: readonly { readonly temperature: Readable<Temperature> }[]): Temperature {
  const known = all.map((one) => one.temperature.ifUnknown(undefined)).filter((one) => one !== undefined);
  // It is unknown then.
  if (!known.length) return all[0]!.temperature();
  return celsius(known.reduce((sum, one) => sum + one.celsius, 0) / known.length);
}

const heats = (heater: Switch | Thermostat): Readable<boolean> => (heater instanceof Thermostat ? heater.isHeating : heater.isOn);

function canHeat(heater: Device): boolean {
  if (!heater.isReachable()) return false;
  return !(heater instanceof MultiMode) || !NO_HEAT.includes(heater.mode.ifUnknown(""));
}
