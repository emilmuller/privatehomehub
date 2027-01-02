// For the program around the rules, and for the code that it adds to them.

import { wake } from "./prelude.ts";
import { recalled } from "./ago.ts";
import { place } from "./clock.ts";
import { learned } from "./early.ts";
import { setElectricity } from "./electricity.ts";
import { connect, overview, startFile, stopFile, stopFiles } from "./engine.ts";
import type { Command, Host } from "./host.ts";
import { borrow, borrowed, lend, lentNow } from "./others.ts";
import { act } from "./publish.ts";
import { calledInCode, describeDevices, deviceAs, gone, happened, hear, namesFor, type Told } from "./real.ts";
import { arrange, floorAs, roomAs } from "./rooms.ts";
import { answered } from "./state.ts";
import { stepped, testsOf, tryTest } from "./tests.ts";
import { setWeather } from "./weather.ts";

export { Wait } from "../../observable/src/inside.ts";
export { implement } from "./kinds.ts";
export {
  act, answered, arrange, borrow, borrowed, calledInCode, connect, describeDevices, deviceAs, floorAs, gone, happened, hear, learned, lend, lentNow, namesFor, overview, place, recalled, roomAs, setElectricity, setWeather, startFile, stepped, stopFile, testsOf, tryTest, wake, type Host, type Told,
};
export type { Reason, RuleNow } from "./engine.ts";
export { RULES } from "./file.ts";

const TELLS = ["order", "claim", "letGo", "comes", "publish", "withdraw", "lend", "due", "save", "tell", "step", "tested", "log", "wait", "unwait", "offset", "all", "recall"] as const satisfies (keyof Host)[];
/** `undefined` and `null` are not the same to a claim, and JSON has only one of them. */
const UNKNOWN = { unknown: true };

/**
 * For a program in another language: all that goes out goes through one function, as JSON. Rules only work out what they will
 * want if `looksAhead`.
 */
export function connectTo(call: (what: string, given: string) => string | undefined, looksAhead: boolean): void {
  const tells = TELLS.filter((what) => what !== "comes" || looksAhead);
  const host = Object.fromEntries(tells.map((what) => [what, (...given: unknown[]) => {
    const answer = call(what, JSON.stringify(what === "claim" && given[2] === undefined ? [...given.slice(0, 2), UNKNOWN] : given));
    return answer === undefined ? undefined : JSON.parse(answer);
  }]));
  connect(host as unknown as Host);
}

/** What that program can ask for. */
const does = {
  act: (row: string, command: Command) => act(row, command),
  answered: (order: number, problem: string | null) => answered(order, problem ?? undefined),
  arrange, borrow, calledInCode, describeDevices, gone, happened, hear, learned, lend, lentNow, namesFor, overview, recalled, stepped, stopFiles, testsOf, tryTest, wake,
  electricity: setElectricity,
  weather: setWeather,
  place: (to: { latitude: number; longitude: number } | null) => place.set(to ?? undefined),
};

/** All that comes in comes through here, as JSON. */
export function take(what: keyof typeof does, given: string): string {
  return JSON.stringify((does[what] as (...given: unknown[]) => unknown)(...JSON.parse(given))) ?? "null";
}
