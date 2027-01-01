// Whether someone is in the house, by what they do there: they move, open a door or press a button. Nothing shows that it's
// empty, because someone may be asleep, and a visitor or a child has no phone. So nobody has to say that they come or go, and
// the names here only say what was noticed.

import { computed, unknown, type Computed, type Readable, type Time } from "../../observable/src/index.ts";
import { accessor, Alarm, milliseconds, readable, Source } from "../../observable/src/inside.ts";
import type { Device } from "./kinds.ts";
import { hearOfAll } from "./real.ts";

/** Something that shows that someone is there. */
export interface Sign {
  /** The motion sensor, the sensor at the door or the button. */
  readonly device: Device;
  /** When it was, or when it began if it goes on. */
  readonly at: Date;
}

interface Noted {
  readonly device: () => Device;
  readonly at: number;
}

const last = new Source(undefined, undefined);
const readLast = accessor(last, readable) as unknown as () => Noted | undefined;
/** The sensors that see motion right now, by their keys. */
const moving = new Source(new Map(), undefined);
const readMoving = accessor(moving, readable) as unknown as () => ReadonlyMap<string, Noted>;

const note = (sign: Noted): void => {
  // A device that is back may tell about something older. After the clock was set back, nothing was in the future.
  if (sign.at >= Math.min((last.latest as Noted | undefined)?.at ?? 0, Date.now())) last.set(sign);
};

/** What the value of a device shows, as it is told one after the other. Nobody was seen while it was away. */
export function witness(key: string, device: () => Device, by: "motion" | "change", isNotSomeone: () => boolean): (value: boolean | undefined, at: number) => void {
  let before: boolean | undefined;
  return (value, at) => {
    const was = before;
    before = value ?? before;
    if (by === "change") {
      if (value !== undefined && was !== undefined && value !== was) note({ device, at });
      return;
    }
    const all = moving.latest as ReadonlyMap<string, Noted>;
    if (value ? all.has(key) || was === true || isNotSomeone() : !all.has(key)) return;
    const next = new Map(all);
    if (value) next.set(key, { device, at });
    else next.delete(key);
    // First, so that there is no moment in between without anybody.
    if (value === false) note({ device, at });
    moving.set(next);
  };
}

/** Someone has done something at a device, such as pressed a button. */
export const didSomething = (device: () => Device): void => note({ device, at: Date.now() });

const within = new Map<number, Computed<boolean>>();

/**
 * Signs of someone in the house: motion, a door or window that was opened or closed, or a button that was pressed. Motion
 * while a robot vacuum runs doesn't count.
 */
export const presence = {
  /**
   * Whether someone was noticed in this time. If not, they may still be there, such as asleep:
   *
   *     const isAway = () => houseMode() === "Vacation" && presence.someoneNoticedWithin("1 h")();
   *     whenever(isAway, () => tell("everyone", "Someone is in the house"), { label: "Someone is there during the vacation" });
   */
  someoneNoticedWithin(time: Time): Computed<boolean> {
    const ms = milliseconds(time);
    let found = within.get(ms);
    if (!found) {
      const alarm = new Alarm();
      const isNoticed = () => {
        hearOfAll();
        if (readMoving().size) return true;
        const sign = readLast();
        return sign !== undefined && !alarm.hasCome(sign.at + ms);
      };
      within.set(ms, (found = computed(isNoticed, { label: `Someone noticed within ${time}` })));
    }
    return found;
  },

  /** The last sign, or one that goes on. Unknown until there is one, also after a restart of the hub. */
  lastSign: computed((() => {
    hearOfAll();
    const sign = [...readMoving().values()].at(-1) ?? readLast();
    return sign ? { device: sign.device(), at: new Date(sign.at) } : unknown;
  }) as () => never, { label: "Last sign of someone" }) as unknown as Readable<Sign>,
};
