// What files give to those that only some people at home can see. Such a file runs in an engine of its own, so that nobody
// can look into it through a file that both use. Only devices and values get across, and they are live over there.

import { unknown, type Readable } from "../../observable/src/index.ts";
import { accessor, NODE, readable, Source, type Accessor } from "../../observable/src/inside.ts";
import { files } from "./file.ts";
import { host } from "./host.ts";
import * as kinds from "./kinds.ts";
import type { Mode, Observable } from "./own.ts";
import { isValue, now, orderOf } from "./publish.ts";
import { deviceWith, idOf } from "./real.ts";
import { belongsTo, offeredAs, realState, type State } from "./state.ts";
import { pack, unpack } from "./units.ts";

/** Nobody knows the value if there is none. */
interface Value {
  value?: unknown;
}

/** One thing that a file gives to others. */
export type Lent =
  | { device: string }
  /** The row and the state are there if people can set it. */
  | Value & { label?: string; row?: string; state?: string; modes?: readonly string[] };

const valueOf = (it: unknown): Value => {
  const value = pack(it);
  return value === undefined ? {} : { value };
};

/** What a file gives under these names. From now on, the host hears of each change. Undefined if the file doesn't run. */
export function lend(name: string, names: readonly string[]): Record<string, Lent> | undefined {
  const file = [...files()].find((file) => file.name === name);
  if (!file) return undefined;
  const all: Record<string, Lent> = {};
  for (const name of names) {
    const it = file.exports[name];
    if (it instanceof kinds.Device) {
      const device = idOf(it);
      if (device) all[name] = { device };
    } else if (isValue(it)) {
      file.lend(name, it[NODE], (value) => host().lend(file.name, name, valueOf(value)));
      const { label } = it[NODE];
      const { modes } = it as { modes?: readonly string[] };
      all[name] = { ...valueOf(now(it)), ...(label && { label }), ...offeredAs(it), ...(modes && { modes }) };
    }
  }
  return all;
}

const given = new Map<string, Record<string, Lent>>();
const tellers = new Map<string, (lent: Value) => void>();

/** What a file of an engine elsewhere gives to the files here. Comes again when that file has started again. */
export function borrow(file: string, all: Record<string, Lent>): void {
  given.set(file, all);
  for (const [name, lent] of Object.entries(all)) if (!("device" in lent)) lentNow(file, name, lent);
}

/** One of its values is another one now. */
export function lentNow(file: string, name: string, value: Value): void {
  tellers.get(`${file}/${name}`)?.(value);
}

/** What a file here gets when it imports this. */
export function borrowed(file: string, name: string): unknown {
  const lent = given.get(file)?.[name];
  if (!lent) return undefined;
  if ("device" in lent) return deviceWith(lent.device);
  const { label, row, state: part, modes } = lent;
  let state: Accessor;
  let tell: (value: unknown) => void;
  if (row && part) {
    ({ state, tell } = realState(row, part, label ?? name, orderOf(modes)));
    belongsTo(state, row, part);
  } else {
    const source = new Source(unknown, label);
    state = accessor(source, readable);
    tell = (value) => source.set(value);
  }
  if (modes) Object.assign(state, { modes });
  const hear = ({ value }: Value) => tell(value === undefined ? unknown : unpack(value));
  hear(lent);
  tellers.set(`${file}/${name}`, hear);
  return state;
}

type All = [
  kinds.AdjustableBlind, kinds.Appliance, kinds.BatteryPowered, kinds.Blind, kinds.Button, kinds.ColorLight, kinds.ContactSensor, kinds.Cover,
  kinds.DimmableLight, kinds.Fan, kinds.Gate, kinds.Heater, kinds.HumiditySensor, kinds.Light, kinds.LightSensor, kinds.Lock, kinds.MediaPlayer,
  kinds.MotionSensor, kinds.MultiMode, kinds.Plug, kinds.PowerMeter, kinds.RainSensor, kinds.Scene, kinds.Sensor, kinds.SmokeAlarm, kinds.Speaker, kinds.Switch,
  kinds.Television, kinds.TemperatureSensor, kinds.Thermostat, kinds.Vacuum, kinds.Valve, kinds.WaterSensor, kinds.WhiteLight, kinds.YesNoSensor,
];
type KindsOf<T, Of = All> = Of extends [infer Kind, ...infer Others] ? (T extends Kind ? Kind : unknown) & KindsOf<T, Others> : unknown;

/** A function or a class of a file for everyone. Its name is there to be read in a mistake. */
export interface OnlyItsDevicesAndValuesCanBeUsedHere {
  readonly why: "An automation for some people and one for everyone run apart from each other";
}

/** What something in a file for everyone is for a file that only some people can see. */
export type Borrowed<T> = T extends kinds.Device ? kinds.Device & KindsOf<T>
  : T extends Mode<infer Name> ? State<Name> & { readonly modes: readonly Name[] }
  : T extends Observable<infer Of> ? State<Of>
  : T extends Readable<infer Of> ? Readable<Of>
  : OnlyItsDevicesAndValuesCanBeUsedHere;
