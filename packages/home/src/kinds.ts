// What a device is. A class says it, and `instanceof` is true for real devices and for virtual ones. How a device is
// connected is nowhere in here.

import { computed, scope, untracked, type Event, type Readable, type Reaction, type Scope } from "../../observable/src/index.ts";
import { currentRun, report, within } from "../../observable/src/inside.ts";
import { currentFile, register, type File, type Resident } from "./file.ts";
import { keep, type Keep } from "./keep.ts";
import { publish } from "./publish.ts";
import { belongsIn, roomOf, type Room } from "./rooms.ts";
import type { State } from "./state.ts";
import { once, whenever } from "./when.ts";
import type { Color, Illuminance, LightTemperature, Percent, Power, Temperature } from "./units.ts";

/** A class that says what a device is. */
export type Kind<T extends Device = Device> = abstract new (...given: never[]) => T;

/** What the real devices are. A device can be several things, and a class has only one parent. */
const real = new WeakMap<object, readonly Kind[]>();
/** What a class is, too, besides what it extends: `class HeatPump extends Thermostat implements PowerMeter`. */
const also = new WeakMap<object, () => readonly unknown[]>();

export const setKinds = (device: object, kinds: readonly Kind[]): void => void real.set(device, kinds);
/** The hub adds this to a class that `implements` something. What is only an interface isn't there when this runs. */
export const implement = (made: Kind, kinds: () => readonly unknown[]): void => void also.set(made, kinds);

/** All classes that a device is of, the most exact ones first. */
export function kindsOf(device: object): Kind[] {
  const kinds: Kind[] = [];
  const add = (kind: Kind | null) => {
    for (let one = kind; typeof one === "function" && one !== Function.prototype as unknown; one = Object.getPrototypeOf(one)) {
      if (kinds.includes(one)) continue;
      kinds.push(one);
      also.get(one)?.().forEach((other) => typeof other === "function" && add(other as Kind));
    }
  };
  const known = real.get(device);
  if (known) known.forEach(add);
  else add(device.constructor as Kind);
  return kinds;
}

let partsOf: (device: Device) => Virtual | undefined;

/**
 * Somebody has a virtual device do something. It belongs to the file that has made it, and so do its mistakes. Gives back
 * what went wrong, as far as that is known right away.
 */
export function startedByHand(device: Device, work: () => unknown): string | undefined {
  const run = () => {
    try {
      const done = work();
      if (done instanceof Promise) done.catch(report);
    } catch (error) {
      report(error);
      return error instanceof Error ? error.message : String(error);
    }
  };
  const parts = partsOf(device);
  return parts ? parts.scope.run(run) : run();
}

/** A device at home. All kinds of devices have what is in here. */
export abstract class Device {
  static [Symbol.hasInstance](it: unknown): boolean {
    return typeof it === "object" && it !== null && kindsOf(it).includes(this as unknown as Kind);
  }

  readonly name: string;
  /** Whether it answers. While it doesn't, its values are unknown. */
  readonly isReachable: Readable<boolean> = computed(() => true);
  readonly #parts: Virtual;

  static {
    // One that is real has no parts.
    partsOf = (device) => (#parts in device ? device.#parts : undefined);
  }

  /** Makes a virtual device, which shows up in the app like any other, and there in this room. */
  constructor(name: string, room?: Room) {
    this.name = name;
    if (room) belongsIn(this, room);
    this.#parts = new Virtual(this);
  }

  /** The room that it's in, if somebody has said so. */
  get room(): Room | undefined {
    return roomOf(this);
  }

  /** Like `whenever`, but ends with this device. */
  protected readonly whenever: typeof whenever = (what, action, ...options) => this.#parts.scope.run(() => whenever(what, action, ...options));
  /** Like `once`, but ends with this device. */
  protected readonly once: typeof once = (what, action, ...options) => this.#parts.scope.run(() => once(what, action, ...options));
  /** Like `keep`, but ends with this device. */
  protected readonly keep: typeof keep = (state, wanted, options): Keep => this.#parts.scope.run(() => keep(state, wanted, options));

  /** Removes a virtual device and ends everything that it does. The hub does this too when nothing has it any more. */
  dispose(): void {
    this.#parts.dispose();
  }

  [Symbol.dispose](): void {
    this.dispose();
  }
}

/** What belongs to a virtual device. */
class Virtual implements Resident {
  readonly file: File | undefined = currentFile();
  readonly scope: Scope;
  readonly #device: Device;
  #stop: (() => void) | undefined = undefined;
  #leaveRun: () => void;
  #isOver = false;

  constructor(device: Device) {
    this.#device = device;
    this.scope = scope(() => {});
    register(device, this);
    this.file?.add(this);
    // A device that was made in the middle of a rule ends with what has made it.
    const run = currentRun();
    const part = { cancel: () => within(run!, () => this.end()) };
    run?.add(part);
    this.#leaveRun = () => run?.remove(part);
  }

  get ownKey(): string {
    return this.#device.name;
  }

  moveIn(key: string): void {
    if (this.file) this.#stop = publish(this.file.name, key, this.#device);
  }

  parts(): Iterable<readonly [string, unknown]> {
    return Object.entries(this.#device);
  }

  leave(): void {
    this.#stop?.();
    this.#stop = undefined;
  }

  /** What has made it ends. The class can have more to do then, in a `dispose` of its own. */
  end(): void {
    if (this.#isOver) return;
    try {
      this.#device.dispose();
    } catch (error) {
      report(error);
    }
    this.dispose();
  }

  dispose(): void {
    this.#isOver = true;
    this.#leaveRun();
    this.scope.cancel();
    this.leave();
    this.file?.remove(this);
  }
}

/** Something that can be turned on and off: a light, a plug, a fan or a pump. */
export abstract class Switch extends Device {
  abstract readonly isOn: State<boolean>;

  turnOn(): void {
    this.isOn.set(true);
  }

  turnOff(): void {
    this.isOn.set(false);
  }

  toggle(): void {
    this.isOn.toggle();
  }

  /** Goes on when it is on, and throws if it doesn't answer. */
  turnOnAsync(): Promise<void> {
    return this.isOn.setAsync(true);
  }

  /** Goes on when it is off, and throws if it doesn't answer. */
  turnOffAsync(): Promise<void> {
    return this.isOn.setAsync(false);
  }
}

/** Makes one button work for several: turns all of them off if one is on, and otherwise all of them on. */
export function toggleAll(switches: Iterable<Switch>): void {
  const all = [...switches];
  // One that is offline doesn't keep the others from it.
  const isOn = untracked(() => all.some((one) => one.isOn.isKnown() && one.isOn.expected()));
  for (const one of all) one.isOn.set(!isOn);
}

export abstract class Light extends Switch {}

export abstract class DimmableLight extends Light {
  /** How bright it is while it's on. Setting it doesn't turn the light on, `dimTo` does. */
  abstract readonly level: State<Percent>;

  /** Turns it on with this brightness. */
  dimTo(level: Percent): void {
    this.level.set(level);
    this.turnOn();
  }
}

/** A light whose white can be warmer or cooler. */
export abstract class WhiteLight extends DimmableLight {
  /** Setting it doesn't turn the light on. */
  abstract readonly whiteness: State<LightTemperature>;
}

export abstract class ColorLight extends DimmableLight {
  /** Setting it doesn't turn the light on. */
  abstract readonly color: State<Color>;
}

/** A plug that something else is plugged into. */
export abstract class Plug extends Switch {}

/** A heater that can only be turned on and off. */
export abstract class Heater extends Switch {}

export abstract class Fan extends Switch {
  abstract readonly speed: State<Percent>;
}

/** Something that measures how much electricity goes through it, such as many plugs. */
export abstract class PowerMeter extends Device {
  abstract readonly power: Readable<Power>;
}

export abstract class BatteryPowered extends Device {
  /** How full the battery is. */
  abstract readonly battery: Readable<Percent>;
}

/** Something that opens and closes with a motor. */
export abstract class Cover extends Device {
  abstract readonly isOpen: Readable<boolean>;
  abstract close(): void;
  abstract stop(): void;
}

/** A blind, curtain, shutter or awning. */
export abstract class Blind extends Cover {
  abstract open(): void;
}

/** A blind that can stop anywhere. */
export abstract class AdjustableBlind extends Blind {
  /** How far open it is: `percent(100)` is all the way. */
  abstract readonly position: State<Percent>;
}

/** A garage door or a gate. Only people can open one, because somebody could stand there. */
export abstract class Gate extends Cover {}

/** A door lock. Rules can lock it, and only people can unlock it. */
export abstract class Lock extends Device {
  abstract readonly isLocked: Readable<boolean>;
  abstract lock(): void;
}

/** Something that keeps a temperature. */
export abstract class Thermostat extends Device {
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
export abstract class MultiMode extends Device {
  abstract readonly mode: State<string>;
}

export abstract class Valve extends Device {
  abstract readonly isOpen: Readable<boolean>;
  abstract open(): void;
  abstract close(): void;
}

export abstract class MediaPlayer extends Device {
  abstract readonly isPlaying: Readable<boolean>;
  abstract play(): void;
  abstract pause(): void;
}

/** A loudspeaker, a TV or anything else that plays with a volume. */
export abstract class Speaker extends MediaPlayer {
  abstract readonly volume: State<Percent>;
}

/** A button of a remote control. */
export type RemoteButton =
  | "up" | "down" | "left" | "right" | "ok" | "back" | "home" | "exit" | "settings" | "info" | "guide" | "source"
  | "volume_up" | "volume_down" | "mute" | "channel_up" | "channel_down" | "channels"
  | "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "red" | "green" | "yellow" | "blue"
  | "play" | "pause" | "stop" | "rewind" | "forward" | "record" | "subtitles";

/** A TV that can be turned on and off. Which of its inputs it shows is its `mode`, such as "HDMI". */
export abstract class Television extends Speaker {
  abstract readonly isOn: State<boolean>;
  abstract readonly isMuted: State<boolean>;
  /** The app on the screen, such as "Netflix". Setting it opens the app, and turns the TV on for that. */
  abstract readonly app: State<string>;
  /** Presses a button of its remote control. */
  abstract press(button: RemoteButton): void;

  turnOn(): void {
    this.isOn.set(true);
  }

  turnOff(): void {
    this.isOn.set(false);
  }
}

export abstract class Vacuum extends Device {
  abstract readonly isRunning: Readable<boolean>;
  abstract start(): void;
  /** Sends it back to its station. */
  abstract dock(): void;
}

/** A washing machine, dishwasher, oven or anything else that has something to do for a while. */
export abstract class Appliance extends Device {
  abstract readonly isRunning: Readable<boolean>;
}

/** Sets several devices at once, such as "Good night". */
export abstract class Scene extends Device {
  abstract start(): void;
}

export abstract class Button extends Device {
  /** Happens at once, each time that somebody presses it. */
  abstract readonly pressed: Event;
  /** Happens when somebody has pressed it twice in a row. `pressed` has happened twice by then. */
  abstract readonly pressedTwice: Event;
  /** Happens while somebody holds it down. */
  abstract readonly heldDown: Event;
  abstract readonly released: Event;
}

export abstract class TemperatureSensor extends Device {
  abstract readonly temperature: Readable<Temperature>;
}

export abstract class HumiditySensor extends Device {
  abstract readonly humidity: Readable<Percent>;
}

export abstract class MotionSensor extends Device {
  abstract readonly hasMotion: Readable<boolean>;
}

/** A sensor at a door or a window. */
export abstract class ContactSensor extends Device {
  abstract readonly isOpen: Readable<boolean>;

  /** Happens each time that it opens. */
  get opened(): Event {
    return this.isOpen.becameTrue;
  }

  /** Happens each time that it closes. */
  get closed(): Event {
    return this.isOpen.becameFalse;
  }
}

export abstract class WaterSensor extends Device {
  abstract readonly isWet: Readable<boolean>;
}

export abstract class SmokeAlarm extends Device {
  abstract readonly hasSmoke: Readable<boolean>;
}

export abstract class RainSensor extends Device {
  abstract readonly isRaining: Readable<boolean>;
}

export abstract class LightSensor extends Device {
  abstract readonly illuminance: Readable<Illuminance>;
}

/** Anything else that measures something. */
export abstract class Sensor extends Device {
  abstract readonly value: Readable<number>;
  abstract readonly unit: string | undefined;
}

/** Anything else that says yes or no. */
export abstract class YesNoSensor extends Device {
  abstract readonly isTrue: Readable<boolean>;
}

export type { Reaction };
