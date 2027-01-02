// The program around the rules, which has the devices, the clock of the home and the store. Everything that a rule does
// reaches the world through here and in no other way.

/** A part of a device, in the words that the whole hub uses for it. */
export interface Row {
  key: string;
  name: string;
  kind: string;
  what?: string;
  /** The room that the code of a virtual device says. */
  room_id?: string;
  state?: string;
  is_on?: boolean;
  level?: number;
  value?: number;
  unit?: string;
  target?: number;
  mode?: string;
  details: Details;
  can: string[];
  careful: string[];
  reachable: boolean;
}

export interface Details {
  /** The device that this is a part of. */
  inside?: string;
  /** The rows of the plugs and bulbs that control this, if it isn't smart itself. */
  made_of?: string[];
  /** How far one press of plus or minus goes. */
  step?: number;
  least?: number;
  most?: number;
  modes?: string[];
  color?: string;
  warmth?: number;
  battery?: number;
  power?: number;
  app?: string;
  is_muted?: boolean;
  /** The names of the devices that do the work of a virtual one right now. */
  through?: string[];
  /** The value that says most about it over time. */
  graph?: string;
  /** What it will be, as far as that is known, in the order of the time. */
  later?: Coming[];
  /** How much warmer or colder than the target it may be right now because of the price of electricity, in °C. */
  by_price?: number;
  /** How fast a room gets warmer, or colder if it's cooled. */
  pace?: { work: "heat" | "cool"; per_hour: number; most?: number; is_learned?: true };
  [name: string]: unknown;
}

/** A device as the host tells about it, with all of its parts. */
export interface Told {
  /** Stays the same for good. */
  id: string;
  name: string;
  /** What it is called in code. */
  as: string;
  rows: Row[];
  /** When each part last changed in something that is true or false, by its key. */
  since?: Readonly<Record<string, number>>;
}

export interface Command {
  do: string;
  /** What the ones that take something take. */
  to?: unknown;
}

/** A command that comes at a later time: because of the time of day in an automation, or because somebody has planned it. */
export interface Coming extends Command {
  /** As in `Date.toISOString()`. */
  at: string;
  /** Somebody can cancel it. */
  is_planned?: true;
  /** With this, a command cancels what is planned for this time. */
  cancel?: true;
  /** When the heating begins for it. */
  starts?: string;
}

/** A value of a virtual device, for its page and its history. */
export interface Shown {
  key: string;
  name: string;
  value: unknown;
  unit?: string;
}

/**
 * What a test does with the home that it runs in, see `tests.ts`. All that follows from it has happened when the host
 * answers, and what is empty only waits for that.
 */
export type Step =
  /** The time goes on until this moment. */
  | { until: number }
  /** How a part of a device is from now on. With the command that does the same, if there is one. */
  | { row: Row; command?: Command }
  /** Somebody sets something that isn't a real device. */
  | { of: string; command: Command }
  | { of: string; event: string }
  | { rows: readonly string[]; connected: boolean }
  | { [nothing: string]: never };

export interface Host {
  /** Has a device do something, and says which rule wants it. `answered` in `inside.ts` hears how it went. */
  order(id: number, row: string, command: Command, origin: { file: string; at?: string } | undefined): void;
  /**
   * What a `keep` wants for one state of a device right now: a command, `null` for nothing, or `undefined` while nobody
   * knows. The host decides between several of them, and sends it again when a device is back that wasn't there.
   */
  claim(claim: number, of: { file: string; at?: string; row: string; state: string; byHand?: number | string; priority?: "high" | "low"; failSafe?: "off" }, wanted: Command | null | undefined): void;
  letGo(claim: number): void;
  /**
   * What the same `keep` will want in the coming day, if nothing happens but that the time goes on: the first changes of it.
   * Left out where nobody wants to know, such as in a home for tests.
   */
  comes?(claim: number, changes: readonly { at: number; wanted: Command | null }[]): void;
  /** A virtual device is there, or has changed. */
  publish(file: string, rows: Row[], values: Shown[]): void;
  withdraw(file: string, keys: string[]): void;
  /** A value that `lend` in `others.ts` gave to files elsewhere has changed. */
  lend(file: string, name: string, lent: { value?: unknown }): void;
  /** What somebody has planned for a virtual device is due, which is as if they set it by hand now. Ends in `act`. */
  due(row: string, command: Command): void;
  /** Keeps a value over a restart. */
  save(file: string, name: string, value: unknown): void;
  tell(file: string, whom: string, words: string): void;
  /** Only in a home for tests. `stepped` in `tests.ts` hears when everything that follows has happened. */
  step(id: number, what: Step, words: string): void;
  /** A test is over, and this is what was wrong. */
  tested(problem: { words: string; at?: string } | undefined): void;
  /** Something for whoever looks for a mistake. */
  log(file: string | undefined, level: "info" | "error", words: string): void;
  /** Calls `wake` in `inside.ts` with this number after so many milliseconds. For an engine without `setTimeout`. */
  wait(id: number, time: number): void;
  unwait(id: number): void;
  /** How many minutes the clocks at home are ahead of UTC at this moment. */
  offset(at: number): number;
  /**
   * Code looks at all devices, so it wants to hear of every one from now on. Until then, the host only tells about those
   * that the files use by name. Returns the others, the way they are now.
   */
  all(): Told[];
  /** Looks up how a part of a device was in this time. `recalled` in `ago.ts` hears it a moment later. */
  recall(id: number, row: string, from: number, until: number): void;
}

let around: Host | undefined;

export function connect(host: Host): void {
  around = host;
}

export function host(): Host {
  if (!around) throw new Error("This only works in a rule of the hub.");
  return around;
}
