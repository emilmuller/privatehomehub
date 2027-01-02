// How the rows of the hub and the kinds of devices here belong together, in both directions: a real device comes as rows,
// and a virtual one is shown as rows.

import { OwnEvent } from "../../observable/src/inside.ts";
import type { Command, Row } from "./host.ts";
import * as kinds from "./kinds.ts";
import type { Kind } from "./kinds.ts";
import {
  celsius, Color, color, fahrenheit, kelvin, lux, percent, Temperature, watts, type Illuminance, type LightTemperature, type Percent,
  type Power,
} from "./units.ts";

/** A value of a kind. */
export interface Property<T = never> {
  from(row: Row): T | undefined;
  into(row: Row, value: T): void;
  /** For what can be set. */
  order?(value: T, row: Row): Command;
  /** The commands with which people set it. */
  can?: readonly string[];
  take?(command: Command): T | undefined;
  /** What of it shows that someone is there: that it's true, or that it changes. */
  shows?: "motion" | "change";
}

/**
 * What decides of which kinds a row is. Nothing here is a value, so most news about a device leaves it the same, and it
 * stays the same object.
 */
export interface Traits {
  readonly kind: string;
  readonly what: string | undefined;
  readonly unit: string | undefined;
  readonly can: readonly string[];
  readonly careful: readonly string[];
  readonly isOnOrOff: boolean;
  readonly hasPower: boolean;
  readonly hasBattery: boolean;
}

export const traitsOf = ({ kind, what, unit, can, careful, is_on, details }: Row): Traits => ({
  kind, what, unit, can, careful, isOnOrOff: is_on !== undefined, hasPower: details.power !== undefined, hasBattery: details.battery !== undefined,
});

/** A command that takes what the method takes. */
export interface Act {
  readonly do: string;
  readonly takes: true;
}

export const nameOf = (act: string | Act): string => (typeof act === "string" ? act : act.do);

export interface Spec {
  readonly kind: Kind;
  /** Whether a row with these traits is a device of this kind. */
  fits(row: Traits): boolean;
  /** What a virtual one is for the hub. Without this, it only adds something to the row of another kind. */
  readonly as?: { kind: string; what?: string };
  readonly properties: Readonly<Record<string, Property<any>>>;
  /** What it does, by the name of the method and with the name of the command. */
  readonly acts?: Readonly<Record<string, string | Act>>;
  readonly events?: readonly string[];
}

const property = <T>(property: Property<T>): Property<T> => property;

/** Yes or no, with a word for each. */
const yesOrNo = (yes: string, no: string, isTurned = false): Property<boolean> => ({
  from: (row) => (row.is_on === undefined ? undefined : row.is_on !== isTurned),
  into(row, value) {
    row.is_on = value !== isTurned;
    row.state = value ? yes : no;
  },
});

const isOn = property<boolean>({
  ...yesOrNo("on", "off"),
  order: (value) => ({ do: value ? "on" : "off" }),
  can: ["on", "off"],
  take: ({ do: name }) => (name === "on" ? true : name === "off" ? false : undefined),
});

const level = property<Percent>({
  from: ({ level }) => (level === undefined ? undefined : percent(level)),
  into(row, value) {
    row.level = value.value;
  },
  order: (value) => ({ do: "level", to: value.value }),
  can: ["level"],
  take: ({ do: name, to: value }) => (name === "level" ? percent(Number(value)) : undefined),
});

const degreesOf = (number: number | undefined, { unit }: Row): Temperature | undefined =>
  number === undefined ? undefined : unit === "°F" ? fahrenheit(number) : celsius(number);

/** A virtual device says it in °C, and a real one in what it has always said it in. */
const inUnitOf = (row: Row, value: Temperature): number => ((row.unit ??= "°C") === "°F" ? value.fahrenheit : value.celsius);

const temperature = property<Temperature>({
  from: (row) => degreesOf(row.value, row),
  into(row, value) {
    row.value = inUnitOf(row, value);
  },
});

const targetTemperature = property<Temperature>({
  from: (row) => degreesOf(row.target, row),
  into(row, value) {
    row.target = inUnitOf(row, value);
  },
  order: (value, row) => ({ do: "target", to: row.unit === "°F" ? value.fahrenheit : value.celsius }),
  can: ["target"],
  take: ({ do: name, to: value }) => (name === "target" ? celsius(Number(value)) : undefined),
});

/** Which devices do the work right now, by what people call them. */
const through = property<readonly string[]>({
  from: () => undefined,
  into(row, value) {
    row.details.through = [...(row.details.through ?? []), ...value];
  },
});

const does = (states: readonly string[], idle: string): Property<boolean> => ({
  from: ({ state }) => (state === undefined ? undefined : states.includes(state)),
  into(row, value) {
    row.state = value ? states[0]! : idle;
    row.is_on = true;
  },
});

/** One that does neither is only idle. */
const isCooling: Property<boolean> = {
  ...does(["cooling"], "idle"),
  into(row, value) {
    if (value) row.state = "cooling";
  },
};

const power = property<Power>({
  from: ({ details }) => (details.power === undefined ? undefined : watts(details.power)),
  into(row, value) {
    row.details.power = value.watts;
  },
});

const battery = property<Percent>({
  from: ({ details }) => (details.battery === undefined ? undefined : percent(details.battery)),
  into(row, value) {
    row.details.battery = value.value;
  },
});

const whiteness = property<LightTemperature>({
  from: ({ details }) => (details.warmth === undefined ? undefined : kelvin(details.warmth)),
  into(row, value) {
    row.details.warmth = value.kelvin;
  },
  order: (value) => ({ do: "warmth", to: value.kelvin }),
  can: ["warmth"],
  take: ({ do: name, to: value }) => (name === "warmth" ? kelvin(Number(value)) : undefined),
});

const colorOf = property<Color>({
  from: ({ details }) => (details.color === undefined ? undefined : color(details.color)),
  into(row, value) {
    row.details.color = value.hex;
  },
  order: (value) => ({ do: "color", to: value.hex }),
  can: ["color"],
  take: ({ do: name, to: value }) => (name === "color" ? color(String(value)) : undefined),
});

const mode = property<string>({
  from: ({ mode }) => mode,
  into(row, value) {
    row.mode = value;
  },
  order: (value) => ({ do: "mode", to: value }),
  can: ["mode"],
  take: ({ do: name, to: value }) => (name === "mode" ? String(value) : undefined),
});

/** A TV that is on says more than that about itself, such as that it plays. */
const isTurnedOn: Property<boolean> = {
  ...isOn,
  into(row, value) {
    row.is_on = value;
    if (!value) row.state = "off";
  },
};

const isMuted = property<boolean>({
  from: ({ details }) => details.is_muted,
  into(row, value) {
    row.details.is_muted = value;
  },
  order: (value) => ({ do: "mute", to: value }),
  can: ["mute"],
  take: ({ do: name, to: value }) => (name === "mute" ? value === true : undefined),
});

const app = property<string>({
  from: ({ details }) => details.app,
  into(row, value) {
    row.details.app = value;
  },
  order: (value) => ({ do: "app", to: value }),
  can: ["app"],
  take: ({ do: name, to: value }) => (name === "app" ? String(value) : undefined),
});

const amount = <T extends Percent | Illuminance>(of: (number: number) => T, unit: string): Property<T> => ({
  from: ({ value }) => (value === undefined ? undefined : of(value)),
  into(row, value) {
    row.value = Number(value);
    row.unit = unit;
  },
});

const number = property<number>({
  from: ({ value }) => value,
  into(row, value) {
    row.value = value;
  },
});

const sensor = (kind: Kind, whats: readonly string[], properties: Spec["properties"]): Spec => ({
  kind,
  fits: (row) => row.kind === "sensor" && whats.includes(row.what ?? ""),
  as: { kind: "sensor", what: whats[0]! },
  properties,
});

const is = (kind: string, ...can: string[]) => (row: Traits) => row.kind === kind && can.every((name) => row.can.includes(name));

function make(): readonly Spec[] {
  const sensors = [
    sensor(kinds.TemperatureSensor, ["temperature"], { temperature }),
    sensor(kinds.HumiditySensor, ["humidity"], { humidity: amount(percent, "%") }),
    sensor(kinds.MotionSensor, ["motion", "occupancy", "presence"], { hasMotion: { ...yesOrNo("detected", "clear"), shows: "motion" } }),
    sensor(kinds.ContactSensor, ["door", "window", "opening", "garage_door"], { isOpen: { ...yesOrNo("open", "closed"), shows: "change" } }),
    sensor(kinds.WaterSensor, ["moisture"], { isWet: yesOrNo("wet", "dry") }),
    sensor(kinds.SmokeAlarm, ["smoke"], { hasSmoke: yesOrNo("detected", "clear") }),
    sensor(kinds.RainSensor, ["precipitation"], { isRaining: yesOrNo("raining", "dry") }),
    sensor(kinds.LightSensor, ["illuminance"], { illuminance: amount(lux, "lx") }),
  ];
  const isKnown = (row: Traits) => sensors.some((spec) => spec.fits(row));
  const switches = ["light", "switch", "fan"];
  return [
    { kind: kinds.ColorLight, fits: is("light", "level", "color"), as: { kind: "light" }, properties: { isOn, level, color: colorOf } },
    { kind: kinds.WhiteLight, fits: is("light", "level", "warmth"), as: { kind: "light" }, properties: { isOn, level, whiteness } },
    { kind: kinds.DimmableLight, fits: is("light", "level"), as: { kind: "light" }, properties: { isOn, level } },
    { kind: kinds.Light, fits: is("light", "on"), as: { kind: "light" }, properties: { isOn } },
    { kind: kinds.Fan, fits: is("fan", "on", "level"), as: { kind: "fan" }, properties: { isOn, speed: level } },
    { kind: kinds.Plug, fits: (row) => is("switch", "on")(row) && ["outlet", "plug"].includes(row.what ?? ""), as: { kind: "switch", what: "outlet" }, properties: { isOn } },
    { kind: kinds.Heater, fits: (row) => is("switch", "on")(row) && row.what === "heater", as: { kind: "switch", what: "heater" }, properties: { isOn } },
    { kind: kinds.Switch, fits: (row) => switches.includes(row.kind) && row.can.includes("on"), as: { kind: "switch" }, properties: { isOn } },
    { kind: kinds.PowerMeter, fits: (row) => row.hasPower, properties: { power } },
    {
      kind: kinds.Thermostat,
      fits: is("climate", "target"),
      as: { kind: "climate" },
      properties: { temperature, targetTemperature, isHeating: does(["heating"], "idle"), isCooling, heatingWith: through, coolingWith: through },
    },
    { kind: kinds.MultiMode, fits: (row) => row.can.includes("mode"), as: { kind: "setting" }, properties: { mode } },
    {
      kind: kinds.AdjustableBlind,
      fits: (row) => is("cover", "open", "level")(row) && !row.careful.includes("open"),
      as: { kind: "cover", what: "blind" },
      properties: { isOpen: yesOrNo("open", "closed"), position: level },
      acts: { open: "open", close: "close", stop: "stop" },
    },
    {
      kind: kinds.Blind,
      fits: (row) => is("cover", "open")(row) && !row.careful.includes("open"),
      as: { kind: "cover", what: "blind" },
      properties: { isOpen: yesOrNo("open", "closed") },
      acts: { open: "open", close: "close", stop: "stop" },
    },
    {
      kind: kinds.Gate,
      fits: (row) => row.kind === "cover" && row.careful.includes("open"),
      as: { kind: "cover", what: "gate" },
      properties: { isOpen: yesOrNo("open", "closed") },
      acts: { close: "close", stop: "stop" },
    },
    { kind: kinds.Lock, fits: is("lock", "lock"), as: { kind: "lock" }, properties: { isLocked: yesOrNo("locked", "unlocked", true) }, acts: { lock: "lock" } },
    { kind: kinds.Valve, fits: is("valve", "open"), as: { kind: "valve" }, properties: { isOpen: yesOrNo("open", "closed") }, acts: { open: "open", close: "close" } },
    {
      kind: kinds.Television,
      fits: is("media", "on", "off", "play", "pause", "level", "press"),
      as: { kind: "media", what: "tv" },
      properties: { isPlaying: does(["playing"], "on"), isOn: isTurnedOn, volume: level, isMuted, app },
      acts: { play: "play", pause: "pause", press: { do: "press", takes: true } },
    },
    {
      kind: kinds.Speaker,
      fits: is("media", "play", "pause", "level"),
      as: { kind: "media" },
      properties: { isPlaying: does(["playing"], "paused"), volume: level },
      acts: { play: "play", pause: "pause" },
    },
    {
      kind: kinds.MediaPlayer,
      fits: is("media", "play", "pause"),
      as: { kind: "media" },
      properties: { isPlaying: does(["playing"], "paused") },
      acts: { play: "play", pause: "pause" },
    },
    { kind: kinds.Vacuum, fits: is("vacuum", "start", "dock"), as: { kind: "vacuum" }, properties: { isRunning: yesOrNo("running", "docked") }, acts: { start: "start", dock: "dock" } },
    { kind: kinds.Scene, fits: is("scene"), as: { kind: "scene" }, properties: {}, acts: { start: "run" } },
    { kind: kinds.Appliance, fits: (row) => row.kind === "other" && row.isOnOrOff, as: { kind: "other" }, properties: { isRunning: yesOrNo("running", "stopped") } },
    { kind: kinds.Button, fits: (row) => row.what === "button", as: { kind: "other", what: "button" }, properties: {}, events: ["pressed", "pressedTwice", "heldDown", "released"] },
    ...sensors,
    { kind: kinds.Sensor, fits: (row) => row.kind === "sensor" && !isKnown(row) && row.unit !== undefined, as: { kind: "sensor" }, properties: { value: number } },
    { kind: kinds.YesNoSensor, fits: (row) => row.kind === "sensor" && !isKnown(row) && row.isOnOrOff, as: { kind: "sensor" }, properties: { isTrue: yesOrNo("yes", "no") } },
    { kind: kinds.BatteryPowered, fits: (row) => row.hasBattery, properties: { battery } },
  ];
}

let made: readonly Spec[] | undefined;
/** The most exact kinds come first. */
export const table = (): readonly Spec[] => (made ??= make());

/** Those that say the same as another one, only less exactly. */
export function withoutParents(specs: readonly Spec[]): Spec[] {
  const isParent = (one: Spec) => specs.some((other) => other !== one && (one.kind as Function).prototype.isPrototypeOf((other.kind as Function).prototype));
  return specs.filter((spec) => !isParent(spec));
}

export { OwnEvent };
