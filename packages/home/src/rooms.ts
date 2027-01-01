// The rooms and floors of the home, as people have named them in the app. A home can be without any, and a device without a
// room works all the same.

import { accessor, readable, Source } from "../../observable/src/inside.ts";
import type { Device } from "./kinds.ts";
import { among, type Devices } from "./real.ts";
import { wordsOf } from "./words.ts";

/** One of them, as the host tells about it. */
interface Place {
  /** Stays the same for good. */
  id: string;
  name: string;
  /** What it is called in code. That stays the same, too. */
  as: string;
}

export interface Layout {
  /** From the lowest to the highest. */
  floors: Place[];
  rooms: (Place & { floor?: string | null })[];
  /** Which room each part of a device is in, by its key. */
  places: Readonly<Record<string, string>>;
}

const layout = new Source({ floors: [], rooms: [], places: {} }, undefined);
const now = accessor(layout, readable) as unknown as () => Layout;

export function arrange(next: Layout): void {
  layout.set(next);
}

/** A room of the home. Rules get it by its name: `import { bedroom } from "rooms"`. */
export class Room {
  readonly #as: string;
  /** All devices in it: `bedroom.devices.of(Light)`. */
  readonly devices: Devices;

  constructor(as: string) {
    this.#as = as;
    this.devices = among((device) => device.room === this);
  }

  get #now() {
    return now().rooms.find((room) => room.as === this.#as);
  }

  /** What people call it. */
  get name(): string {
    return this.#now?.name ?? wordsOf(this.#as);
  }

  /** The floor that it's on, if somebody has said so. */
  get floor(): Floor | undefined {
    const floor = now().floors.find(({ id }) => id === this.#now?.floor);
    return floor && floorAs(floor.as);
  }
}

/** A floor of the home. Rules get it by its name: `import { upstairs } from "floors"`. */
export class Floor {
  readonly #as: string;
  /** All devices in its rooms: `upstairs.devices.of(Light)`. */
  readonly devices: Devices;

  constructor(as: string) {
    this.#as = as;
    this.devices = among((device) => device.room?.floor === this);
  }

  /** What people call it. */
  get name(): string {
    return now().floors.find(({ as }) => as === this.#as)?.name ?? wordsOf(this.#as);
  }

  get rooms(): readonly Room[] {
    return now().rooms.map(({ as }) => roomAs(as)).filter((room) => room.floor === this);
  }
}

const rooms = new Map<string, Room>();
const floors = new Map<string, Floor>();

/** The room with this name in code. One that was removed is there all the same, without any devices. */
export function roomAs(name: string): Room {
  let room = rooms.get(name);
  if (!room) rooms.set(name, (room = new Room(name)));
  return room;
}

export function floorAs(name: string): Floor {
  let floor = floors.get(name);
  if (!floor) floors.set(name, (floor = new Floor(name)));
  return floor;
}

/** The keys of the parts that a device object stands for. */
const keys = new WeakMap<object, readonly string[]>();
/** Where the code of a virtual device says that it belongs. */
const said = new WeakMap<object, Room>();

export const hasKeys = (device: object, its: readonly string[]): void => void keys.set(device, its);
export const keysOf = (device: object): readonly string[] => keys.get(device) ?? [];
export const belongsIn = (device: object, room: Room): void => void said.set(device, room);
/** The id of that room, if it is still there. */
export const saidRoom = (device: object): string | undefined => {
  const room = said.get(device);
  return room && now().rooms.find(({ as }) => roomAs(as) === room)?.id;
};

export function roomOf(device: Device): Room | undefined {
  const { rooms, places } = now();
  for (const key of keys.get(device) ?? []) {
    const room = Object.hasOwn(places, key) && rooms.find(({ id }) => id === places[key]);
    if (room) return roomAs(room.as);
  }
  return said.get(device);
}
