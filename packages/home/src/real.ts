// The real devices at home. The host says how they are, and everything here follows.

import { computed, unknown, untracked } from "../../observable/src/index.ts";
import { accessor, OwnEvent, readable, Source, type Accessor } from "../../observable/src/inside.ts";
import { origin } from "./file.ts";
import { host, type Row, type Told } from "./host.ts";
import { Device, setKinds, Vacuum, type Kind } from "./kinds.ts";
import { didSomething, witness } from "./presence.ts";
import { hasKeys, keysOf } from "./rooms.ts";
import { belongsTo, hasPast, realState } from "./state.ts";
import { table, traitsOf, withoutParents, type Property, type Spec } from "./table.ts";
import { camelCase, wordsOf } from "./words.ts";

export type { Told };

/** One device object: the device itself, or one of several equal parts of it. */
interface Plan {
  /** What it is called in the device that it's a part of. */
  readonly part?: string;
  readonly specs: Spec[];
  /** Which row each of its kinds comes from. */
  readonly from: Map<Spec, string>;
  readonly rows: string[];
}

/** Decides what a device is. One with two sockets has two parts, and one that measures two things is both kinds at once. */
export function planOf(rows: readonly Row[]): Plan[] {
  const found = rows.map((row) => {
    const traits = traitsOf(row);
    return { row, specs: withoutParents(table().filter((spec) => spec.fits(traits))) };
  });
  // What goes along with others, such as the battery, isn't what makes a part.
  const main = (specs: readonly Spec[]) => specs.filter((spec) => spec.as);
  const count = (spec: Spec) => found.filter((one) => one.specs.includes(spec)).length;
  const whole: Plan = { specs: [], from: new Map(), rows: [] };
  const parts: Plan[] = [];
  const numbers = new Map<string, number>();
  for (const { row, specs } of found) {
    const isPart = main(specs).some((spec) => count(spec) > 1);
    let plan = whole;
    if (isPart) {
      const name = main(specs)[0]!.kind.name;
      const number = (numbers.get(name) ?? 0) + 1;
      numbers.set(name, number);
      plan = { part: `${name.charAt(0).toLowerCase()}${name.slice(1)}${number}`, specs: [], from: new Map(), rows: [] };
      parts.push(plan);
    }
    plan.rows.push(row.key);
    for (const spec of specs) {
      // All parts have the same battery, which is that of the device.
      const at = spec.kind.name === "BatteryPowered" ? whole : plan;
      if (at.specs.includes(spec)) continue;
      at.specs.push(spec);
      at.from.set(spec, row.key);
    }
  }
  return [whole, ...parts];
}

/** Is the same for as long as {@link planOf} says the same about these rows, and much faster. */
const traitsOfAll = (rows: readonly Row[]): string => rows.map((row) => `${row.key}|${Object.values(traitsOf(row)).join("|")}`).join("\n");

/** The rows of the plugs and bulbs that control this, if it's a lamp or something else that isn't smart itself. */
const madeOf = (rows: readonly Row[]): string[] => rows.flatMap((row) => row.details.made_of ?? []);

type Teller = (row: Row, since?: number) => void;

class Real {
  id: string;
  as: string;
  readonly name = new Source(undefined, undefined);
  #traits: string | undefined;
  /** Says what it is. When that is different, it's another object from then on. */
  #shape = "";
  device: Device;
  /** The device and its parts, each with the rows that its kinds come from. */
  objects: { device: Device; from: Plan["from"] }[] = [];
  readonly rows = new Map<string, Row>();
  /** What {@link madeOf} says about its rows. */
  madeOf = "";
  #tell = new Map<string, Teller[]>();
  #events = new Map<string, Record<string, OwnEvent>>();
  readonly #isReachable = new Source(false, undefined);

  constructor(told: Told) {
    this.id = told.id;
    this.as = told.as;
    this.device = undefined as never;
    this.hear(told);
  }

  hear(told: Told): void {
    const traits = traitsOfAll(told.rows);
    this.as = told.as;
    this.madeOf = madeOf(told.rows).join();
    this.rows.clear();
    for (const row of told.rows) this.rows.set(row.key, row);
    if (traits !== this.#traits) {
      this.#traits = traits;
      const plans = planOf(told.rows);
      const shape = JSON.stringify(plans.map(({ part, specs, rows }) => [part, specs.map((spec) => spec.kind.name), rows]));
      if (shape !== this.#shape) {
        this.#shape = shape;
        this.#build(told, plans);
      }
    }
    (this.device as { name: string }).name = told.name;
    this.#isReachable.set(told.rows.some((row) => row.reachable));
    for (const row of told.rows) for (const tell of this.#tell.get(row.key) ?? []) tell(row, told.since?.[row.key]);
  }

  happened(row: string, event: string): void {
    didSomething(() => this.device);
    this.#events.get(row)?.[event]?.fire();
  }

  #build(told: Told, [whole, ...parts]: Plan[]): void {
    this.#tell = new Map();
    this.#events = new Map();
    this.device = this.#object(told.name, whole!);
    this.objects = [{ device: this.device, from: whole!.from }];
    for (const plan of parts) {
      const row = this.rows.get(plan.rows[0]!)!;
      const device = this.#object(row.name, plan);
      Object.defineProperty(this.device, plan.part!, { value: device, enumerable: true });
      this.objects.push({ device, from: plan.from });
    }
  }

  #object(name: string, { specs, from, rows }: Plan): Device {
    const kinds = specs.length ? specs.map((spec) => spec.kind) : [Device as unknown as Kind];
    const device = Object.create(prototypeOf(kinds)) as Record<string, unknown>;
    setKinds(device, kinds);
    // One that only consists of parts is where its first part is.
    hasKeys(device, rows.length ? rows : [...this.rows.keys()]);
    device["name"] = name;
    device["isReachable"] = computed(accessor(this.#isReachable, readable) as () => boolean);
    for (const spec of specs) {
      const key = from.get(spec)!;
      for (const [property, how] of Object.entries(spec.properties)) {
        device[property] ??= this.#state(key, `${name}: ${wordsOf(property)}`, property, how);
      }
      for (const [method, command] of Object.entries(spec.acts ?? {})) {
        device[method] = (to: unknown) => host().order(0, key, typeof command === "string" ? { do: command } : { do: command.do, to }, origin());
      }
      if (spec.events) {
        const events = Object.fromEntries(spec.events.map((event) => [event, new OwnEvent(`${name}: ${wordsOf(event)}`)]));
        for (const [event, own] of Object.entries(events)) happenings.set(own, { row: key, event });
        Object.assign(device, events);
        this.#events.set(key, events);
      }
      if (spec.kind.name === "Sensor") device["unit"] = this.rows.get(key)!.unit;
    }
    return device as unknown as Device;
  }

  #state(key: string, label: string, name: string, property: Property<any>): Accessor {
    let state: Accessor;
    let tell: (value: unknown, at?: number) => void;
    if (property.order) {
      ({ state, tell } = realState(key, name, label, (value) => property.order!(value, this.rows.get(key)!)));
    } else {
      const source = new Source(unknown, label);
      state = accessor(source, readable);
      tell = (value, at) => source.set(value, at);
    }
    belongsTo(state, key, name);
    hasPast(state, key, property.from);
    const shows = property.shows && witness(`${key} ${name}`, () => this.device, property.shows, isVacuuming);
    const tellers = this.#tell.get(key) ?? [];
    tellers.push((row, since) => {
      const value = row.reachable ? (property.from(row) ?? unknown) : unknown;
      tell(value, typeof value === "boolean" ? since : undefined);
      shows?.(typeof value === "boolean" ? value : undefined, since ?? Date.now());
    });
    this.#tell.set(key, tellers);
    return state;
  }

  /** It was removed, so nobody knows anything about it any more. */
  leave(): void {
    this.#isReachable.set(false);
    for (const row of this.rows.values()) for (const tell of this.#tell.get(row.key) ?? []) tell({ ...row, reachable: false });
  }
}

/** One with the methods of several classes. A class can only have a single parent. */
function prototypeOf(kinds: readonly Kind[]): object {
  if (kinds.length === 1) return (kinds[0] as Function).prototype;
  const key = kinds.map((kind) => kind.name).join();
  let made = prototypes.get(key);
  if (!made) {
    prototypes.set(key, (made = Object.create(Device.prototype) as object));
    for (const kind of kinds) {
      for (let one = (kind as Function).prototype; one !== Device.prototype; one = Object.getPrototypeOf(one)) {
        const { constructor: _, ...own } = Object.getOwnPropertyDescriptors(one) as PropertyDescriptorMap;
        for (const [name, how] of Object.entries(own)) if (!Object.hasOwn(made, name)) Object.defineProperty(made, name, how);
      }
    }
  }
  return made;
}
const prototypes = new Map<string, object>();

/** Where each event of a real device comes from. */
const happenings = new WeakMap<object, { row: string; event: string }>();
export const whereItHappens = (event: object): { row: string; event: string } | undefined => happenings.get(event);

const known = new Map<string, Real>();
/** Changes when there is another device, or when one is something else. */
const news = new Source(0, undefined);
const readNews = accessor(news, readable);

/**
 * Takes in what the host says about some devices. Returns the names in code that stand for another object from now on, and
 * the id for those without a name.
 */
export function hear(told: readonly Told[]): string[] {
  const isNew: string[] = [];
  let hasOtherParts = false;
  for (const one of told) {
    let real = known.get(one.id);
    const [before, name, parts] = [real?.device, real?.as, real?.madeOf ?? ""];
    if (real) real.hear(one);
    else known.set(one.id, (real = new Real(one)));
    if (real.device !== before || name !== one.as) isNew.push(one.as || one.id);
    hasOtherParts ||= real.madeOf !== parts;
  }
  if (isNew.length || hasOtherParts) news.set((news.latest as number) + 1);
  return isNew;
}

export function gone(ids: readonly string[]): void {
  for (const id of ids) {
    known.get(id)?.leave();
    known.delete(id);
  }
  news.set((news.latest as number) + 1);
}

/** How a part of a real device is, by its key. */
export function rowNow(key: string): Row | undefined {
  for (const { rows } of known.values()) if (rows.has(key)) return rows.get(key);
  return undefined;
}

/** Such as that a button was pressed. */
export function happened(id: string, row: string, event: string): void {
  known.get(id)?.happened(row, event);
}

/** Some devices, the real ones and the virtual ones. Plugs and bulbs that control a lamp aren't in here, because the lamp is. */
export interface Devices extends Iterable<Device> {
  /** All that are of this kind: `devices.of(Light)`. */
  of<T extends Device>(kind: Kind<T>): T[];
}

const virtual = new Set<Device>();
export const isVirtualDevice = (device: Device): boolean => virtual.has(device);
export function addVirtual(device: Device): () => void {
  virtual.add(device);
  news.set((news.latest as number) + 1);
  return () => {
    virtual.delete(device);
    news.set((news.latest as number) + 1);
  };
}

let hearsOfAll = false;
/** From the first time that code looks at all devices, the host tells about each of them. */
export function hearOfAll(): void {
  if (hearsOfAll) return;
  hearsOfAll = true;
  untracked(() => hear(host().all()));
}

/** With a kind, only those that are one. A plug that controls a lamp is no device on its own, but it may still measure. */
function* everything(kind: Kind = Device as unknown as Kind): Iterable<Device> {
  hearOfAll();
  readNews();
  const all = [...known.values()];
  const parts = new Set(all.flatMap(({ rows }) => madeOf([...rows.values()])));
  for (const { objects } of all) {
    // A power strip isn't a plug, but its parts are.
    for (const { device, from } of objects) {
      if (!(device instanceof (kind as unknown as Function))) continue;
      const own = [...from].filter(([, row]) => !parts.has(row)).map(([spec]) => spec.kind);
      if (!from.size || own.some((one) => one === kind || (kind as Function).prototype.isPrototypeOf((one as Function).prototype))) yield device;
    }
  }
  for (const device of virtual) if (device instanceof (kind as unknown as Function)) yield device;
}

/** A robot moves as well, and isn't someone. */
const isVacuuming = (): boolean => untracked(() => [...everything(Vacuum as unknown as Kind)].some((one) => (one as Vacuum).isRunning.ifUnknown(false)));

/** Those devices for which something is true right now. */
export const among = (fits: (device: Device) => boolean): Devices => {
  const all = (kind?: Kind) => [...everything(kind)].filter(fits);
  return {
    [Symbol.iterator]: () => all()[Symbol.iterator](),
    of: <T extends Device>(kind: Kind<T>) => all(kind as unknown as Kind) as T[],
  };
};

export const devices: Devices = among(() => true);

/** The device with this name in code. One that was removed is there all the same, so that the rest of a file still works. */
export function deviceAs(name: string): Device {
  for (const real of known.values()) if (real.as === name) return real.device;
  return new Real({ id: name, name: wordsOf(name), as: name, rows: [] }).device;
}

/** The device with this id, also if it isn't there yet. */
export function deviceWith(id: string): Device {
  let real = known.get(id);
  if (!real) known.set(id, (real = new Real({ id, name: "", as: "", rows: [] })));
  return real.device;
}

/** What others know a device by, a real or a virtual one. */
export function idOf(device: Device): string | undefined {
  for (const real of known.values()) if (real.device === device) return real.id;
  return keysOf(device)[0];
}

/** A name in code for each new device that no other one has. */
export function namesFor(names: readonly string[], taken: readonly string[]): string[] {
  const all = new Set([...taken, ...RESERVED]);
  return names.map((words) => {
    const plain = camelCase(words) || "device";
    const base = /^\p{L}/u.test(plain) ? plain : `device${plain}`;
    let name = base;
    for (let number = 2; all.has(name); number++) name = `${base}${number}`;
    all.add(name);
    return name;
  });
}

const RESERVED = [
  "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export", "extends", "false",
  "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw", "true", "try",
  "typeof", "var", "void", "while", "with", "let", "static", "yield", "await", "implements", "interface", "package", "private", "protected",
  "public", "arguments", "eval", "undefined",
];

/** How code gets at each part of these devices, such as `powerStrip.plug1`, by the key of the part. */
export function calledInCode(all: readonly Told[]): Record<string, string> {
  const parts = all.flatMap(({ as, rows }) => planOf(rows).flatMap(({ part, rows }) => rows.map((key) => [key, part ? `${as}.${part}` : as])));
  return Object.fromEntries(parts) as Record<string, string>;
}

/** What TypeScript has to know about the devices: the module `devices`. */
export function describeDevices(all: readonly Told[]): string {
  const kinds = new Set<string>();
  const typeOf = ({ specs }: Plan) => {
    const names = specs.length ? specs.map((spec) => spec.kind.name) : ["Device"];
    names.forEach((name) => kinds.add(name));
    return names.join(" & ");
  };
  const lines = all.map(({ name, as, rows }) => {
    const [whole, ...parts] = planOf(rows);
    const own = parts.map((part) => `readonly ${part.part}: ${typeOf(part)}`);
    const type = [typeOf(whole!), ...(own.length ? [`{ ${own.join("; ")} }`] : [])].join(" & ");
    return `/** ${name.replaceAll("*/", "* /")} */\nexport declare const ${as}: ${type};`;
  });
  return `import type { ${[...kinds].sort().join(", ")} } from "home";\n\n${lines.join("\n")}\n`;
}
