import assert from "node:assert/strict";
import { mock, test } from "node:test";

import { at, sun, time, whenever, computed, type Weekday } from "../src/index.ts";
import { heightOfSun } from "../src/clock.ts";
import { overview, place, run, stopFile } from "./pretend.ts";

const HOUR = 3_600_000;

/** The clocks at home are an hour ahead of UTC. */
const end = () => {
  for (const { file } of overview()) stopFile(file);
  mock.timers.reset();
};

/** Step by step, because the clock of the tests goes to the end before it runs anything. */
const pass = (time: number) => {
  for (let step = 0; step < time; step += 10_000) mock.timers.tick(10_000);
};

const start = (now: string) => mock.timers.enable({ apis: ["Date", "setTimeout"], now: Date.parse(`${now}:00+01:00`) });

test("times of day are those that the clocks at home show", (t) => {
  t.after(end);
  start("2026-12-31T22:59");
  const happened: string[] = [];
  const { isNight } = run("night", () => {
    whenever(at("23:00"), () => void happened.push("23:00"));
    whenever(at("07:30", { on: ["Saturday"] }), () => void happened.push(time.weekday()));
    return { isNight: computed(() => time.isBetween("23:00", "06:00")) };
  });
  whenever(isNight, () => void happened.push("night"), { label: "Night" });
  assert.equal(isNight(), false);
  assert.equal(time.weekday(), "Thursday");
  pass(60_000);
  assert.deepEqual(happened.sort(), ["23:00", "night"]);
  pass(7 * HOUR);
  assert.equal(isNight(), false);
  assert.equal(time.weekday(), "Friday");
  pass(48 * HOUR);
  assert.deepEqual(happened.sort(), ["23:00", "23:00", "23:00", "Saturday", "night", "night", "night"]);
  assert.throws(() => at("7" as never), /isn't a time of day/);
  const label = (on?: Weekday[]) => (at("06:30", on && { on }) as unknown as { label: string }).label;
  assert.equal(label(), "Every day at 06:30");
  assert.equal(label(["Friday", "Monday", "Tuesday", "Wednesday", "Thursday"]), "06:30, Monday to Friday");
  assert.equal(label(["Sunday", "Saturday", "Wednesday"]), "06:30, Wednesday, Saturday, Sunday");
  assert.throws(() => at("24:00"), /isn't a time of day/);
});

test("the sun is where the almanac says", (t) => {
  t.after(end);
  // Oslo at noon on the longest day: 90° - 59.91° + 23.44°.
  assert.ok(Math.abs(heightOfSun(Date.parse("2026-06-21T11:19:00Z"), 59.91, 10.75) - 53.5) < 0.1);
  start("2026-12-31T00:00");
  place.set({ latitude: 59.91, longitude: 10.75 });
  const seen: [string, number][] = [];
  run("sun", () => {
    whenever(sun.rises, () => void seen.push(["rises", Date.now()]));
    whenever(sun.sets, () => void seen.push(["sets", Date.now()]));
    whenever(sun.isDown, () => void seen.push(["down", Date.now()]), { label: "Dark" });
    return {};
  });
  pass(24 * HOUR);
  const shown = seen.map(([what, at]) => `${what} ${new Date(at + HOUR).toISOString().slice(11, 16)}`);
  // The almanac of 31 December in Oslo: up at 9:19 and down at 15:22.
  assert.deepEqual(shown, ["down 00:00", "rises 09:19", "sets 15:21", "down 15:21"]);
});

test("without a place, a rule with the sun says what is missing", () => {
  place.set(undefined);
  assert.throws(() => sun.isUp(), /doesn't know where the home is/);
  // On Svalbard, it's dark until February.
  place.set({ latitude: 78.2, longitude: 15.6 });
  assert.equal(sun.isUp(), false);
});
