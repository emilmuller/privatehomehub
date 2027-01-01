// Shows what a file has made to the rest of the hub, which sees no difference to other devices.

import { unknown, untracked } from "../../observable/src/index.ts";
import { Derived, Failure, NODE, ValueWatcher, type Accessor } from "../../observable/src/inside.ts";
import { host, type Command, type Details, type Row, type Shown } from "./host.ts";
import { kindsOf, MultiMode, Thermostat, type Device } from "./kinds.ts";
import { addVirtual } from "./real.ts";
import { hasKeys, saidRoom } from "./rooms.ts";
import { offer } from "./state.ts";
import { table, withoutParents, type Spec } from "./table.ts";
import { Amount, Color, percent, Percent, Temperature, celsius, unitOf } from "./units.ts";
import { wordsOf } from "./words.ts";

export const isValue = (value: unknown): value is Accessor => typeof value === "function" && NODE in value;

/** The value of an observable, or undefined while it's unknown or its function fails. */
export function now(value: Accessor): unknown {
  try {
    return (value as unknown as { ifUnknown(fallback: undefined): unknown }).ifUnknown(undefined);
  } catch {
    return undefined;
  }
}

/** In a form that JSON can hold, for the page of the device and the history. */
export function plain(value: unknown): unknown {
  if (value instanceof Amount) return Number(value);
  if (value instanceof Color) return value.hex;
  if (Array.isArray(value)) return value.length ? value.map(plain).join(", ") : "None";
  return value === undefined || value === unknown || typeof value === "function" ? null : value;
}

class Publisher extends ValueWatcher {
  see(now: unknown): void {
    if (now instanceof Failure || !Array.isArray(now)) return;
    const [file, rows, values] = now as unknown as [string, Row[], Shown[]];
    host().publish(file, rows, values);
  }
}

/** What takes commands from the app, by the key of the row. */
const takers = new Map<string, (command: Command) => boolean>();

/** Somebody wants something from a virtual device or a value. Says whether it knew what to do. */
export const act = (row: string, command: Command): boolean => takers.get(row)?.(command) ?? false;

function show(file: string, keys: readonly string[], see: () => [Row[], Shown[]]): () => void {
  const publisher = new Publisher(new Derived(() => [file, ...see()], undefined));
  publisher.look();
  return () => {
    publisher.stop();
    for (const key of keys) takers.delete(key);
    host().withdraw(file, [...keys]);
  };
}

const empty = (key: string, name: string, kind: string, what?: string): Row => ({
  key, name, kind, ...(what && { what }), details: {}, can: [], careful: [], reachable: true,
});

/** One row for each kind that a virtual device is. What only adds something, such as the power, goes with the first one. */
export function publish(file: string, key: string, device: Device): () => void {
  const kinds = kindsOf(device);
  const specs = withoutParents(table().filter((spec) => kinds.includes(spec.kind)));
  // The modes of a heater go with it. Alone, they are a device of their own.
  const isAlone = (spec: Spec) => spec.as && (spec.kind !== (MultiMode as unknown) || specs.filter((one) => one.as).length === 1);
  const main = specs.filter(isAlone);
  const aside = specs.filter((spec) => !isAlone(spec));
  const all = device as unknown as Record<string, unknown>;
  const rowKey = (index: number) => `${file}/${key}${index ? `/${index + 1}` : ""}`;
  const keys = (main.length ? main : [undefined]).map((_, index) => rowKey(index));
  hasKeys(device, keys);

  const fill = (row: Row, { properties, acts }: Spec) => {
    for (const [name, property] of Object.entries(properties)) {
      const value = all[name];
      if (!isValue(value)) continue;
      const is = now(value);
      const isMeasured = row.value !== undefined;
      if (is !== undefined) property.into(row, is as never);
      // What it measures says most over time, and otherwise the first value that it has.
      if (!row.details.graph || (!isMeasured && row.value !== undefined)) row.details.graph = name;
      if ("set" in value) row.can.push(...(property.can ?? []));
      if ("modes" in value) row.details.modes = [...(value as unknown as { modes: readonly string[] }).modes];
    }
    for (const [method, command] of Object.entries(acts ?? {})) if (typeof all[method] === "function") row.can.push(command);
  };
  // Other files can keep these states, also several at once.
  const offerAll = (row: string, { properties }: Spec) => {
    for (const [name, { order }] of Object.entries(properties)) {
      const state = all[name];
      if (order && isValue(state) && "set" in state) offer(state, { file, row, state: name, order: (value) => order(value as never, { unit: "°C" } as Row) });
    }
  };
  main.forEach((spec, index) => offerAll(rowKey(index), spec));
  if (main.length) aside.forEach((spec) => offerAll(rowKey(0), spec));
  const values = Object.entries(all).filter((entry): entry is [string, Accessor] => isValue(entry[1]));

  main.forEach((spec, index) => {
    takers.set(rowKey(index), (command) => {
      const properties = index ? [spec.properties] : [spec, ...aside].map((one) => one.properties);
      for (const [name, property] of properties.flatMap((all) => Object.entries(all))) {
        const value = property.take?.(command);
        const state = all[name];
        if (value === undefined || !isValue(state) || !("set" in state)) continue;
        (state as unknown as { set(value: unknown): void }).set(value);
        return true;
      }
      const method = Object.entries(spec.acts ?? {}).find(([, name]) => name === command.do)?.[0];
      if (method) (all[method] as () => void).call(device);
      return method !== undefined;
    });
  });

  const limits = device instanceof Thermostat ? device.limits : undefined;
  const leave = untracked(() => addVirtual(device));
  const stop = show(file, keys, () => {
    const rows = main.map((spec, index) => {
      const row = empty(rowKey(index), device.name, spec.as!.kind, spec.as!.what);
      if (index) row.name = `${device.name} ${(spec.as!.what ?? spec.as!.kind).replaceAll("_", " ")}`;
      fill(row, spec);
      if (!index) aside.forEach((spec) => fill(row, spec));
      if (limits && row.target !== undefined) Object.assign(row.details, { least: limits[0].celsius, most: limits[1].celsius, step: 0.5 });
      row.reachable = device.isReachable.ifUnknown(false);
      return row;
    });
    if (!rows.length) rows.push(empty(rowKey(0), device.name, "other"));
    const room = saidRoom(device);
    if (room) for (const row of rows) row.room_id = room;
    const shown = values.filter(([name]) => name !== "isReachable").map(([name, value]) => {
      const is = now(value);
      return { key: name, name: wordsOf(name), value: plain(is), ...(unitOf(is) && { unit: unitOf(is)! }) };
    });
    return [rows, shown];
  });
  return () => {
    stop();
    leave();
  };
}

/** How far one press of plus or minus goes, and how far they go altogether. */
function steps(value: number | Temperature | Percent): Details {
  if (value instanceof Temperature) return { step: 0.5 };
  if (value instanceof Percent) return { step: 5, least: 0, most: 100 };
  // Of 1500 it's 100, of 45 it's 1 and of 0.25 it's 0.01.
  const size = 10 ** (Math.floor(Math.log10(Math.abs(value) || 1)) - 1);
  return { step: Number.isInteger(value) ? Math.max(1, size) : size };
}

/** How people and other files set a value of the home's own. */
export const orderOf = (options: readonly string[] | undefined) => (next: unknown): Command =>
  options ? { do: "mode", to: next } : typeof next === "boolean" ? { do: next ? "on" : "off" } : { do: "target", to: Number(next) };

/** Shows a value of the home's own: a switch for yes or no, and otherwise something to choose or to set. */
export function publishValue(file: string, key: string, value: Accessor, options: readonly string[] | undefined): () => void {
  const row = `${file}/${key}`;
  const own = value as unknown as { label: string | undefined; set(value: unknown): void };
  const name = own.label ?? wordsOf(key);
  const set = (next: unknown) => {
    own.set(next);
    return true;
  };
  offer(value, {
    file, row, state: options ? "mode" : "value", order: orderOf(options),
  });
  takers.set(row, ({ do: name, to: given }) => {
    const before = untracked(() => now(value));
    if (options) return name === "mode" && options.includes(String(given)) && set(String(given));
    if (name === "on" || name === "off") return set(name === "on");
    if (name !== "target") return false;
    const number = Number(given);
    return set(before instanceof Temperature ? celsius(number) : before instanceof Percent ? percent(number) : number);
  });
  return show(file, [row], () => {
    const is = now(value);
    const shown = { key, name, value: plain(is), ...(unitOf(is) && { unit: unitOf(is)! }) };
    if (options) {
      const made = { ...empty(row, name, "setting", "mode"), details: { modes: [...options], graph: key }, can: ["mode"] };
      return [[{ ...made, ...(is !== undefined && { mode: String(is) }) }], [shown]];
    }
    if (typeof is === "boolean") return [[{ ...empty(row, name, "switch", "value"), details: { graph: key }, is_on: is, state: is ? "on" : "off", can: ["on", "off"] }], [shown]];
    // What people can't set in the app, such as a list, is only for other files.
    if (!(typeof is === "number" || is instanceof Temperature || is instanceof Percent)) return [[], []];
    const unit = unitOf(is);
    return [[{ ...empty(row, name, "setting", "value"), details: { graph: key, ...steps(is) }, target: Number(is), ...(unit && { unit }), can: ["target"] }], [shown]];
  });
}
