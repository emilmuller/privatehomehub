import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";

import { clock, computed, observable, unknown, whenever, type Computed } from "../src/index.ts";
import { accessor, Alarm, Derived, NODE, readable, type Source } from "../src/inside.ts";

const MINUTE = 60_000;
beforeEach(() => mock.timers.enable({ apis: ["setTimeout", "Date"], now: 0 }));
test.afterEach(() => mock.timers.reset());

const inMinutes = <T>(ahead: Computed<readonly { at: number; value: T }[]>) => ahead().map(({ at, value }) => [(at - Date.now()) / MINUTE, value]);

test("a value says what it will be when only the time goes on", () => {
  const isOpen = observable(false);
  const isOpenForLong = computed(() => isOpen.hasBeenTrueFor("10 min")());
  assert.deepEqual(inMinutes(isOpenForLong.ahead("1 h")), []);
  isOpen.set(true);
  assert.deepEqual(inMinutes(isOpenForLong.ahead("1 h")), [[10, true]]);
  mock.timers.tick(4 * MINUTE);
  assert.deepEqual(inMinutes(isOpenForLong.ahead("1 h")), [[6, true]]);
  assert.deepEqual(inMinutes(isOpenForLong.ahead("5 min")), [], "not in this time");
  assert.equal(isOpenForLong(), false, "nothing has happened yet");

  // What becomes true later counts from then on.
  const isLate = isOpenForLong.hasBeenTrueFor("10 min");
  assert.deepEqual(inMinutes(isLate.ahead("1 h")), [[16, true]]);
  isOpen.set(false);
  assert.deepEqual(inMinutes(isLate.ahead("1 h")), []);
});

test("whoever watches what is ahead hears when it is something else", () => {
  const [isOn, heard] = [observable(false), [] as unknown[]];
  const quarter = computed(() => isOn() && clock("15 min")().getTime() / MINUTE);
  whenever(quarter.ahead("30 min").changed, (ahead) => void heard.push(ahead.map(({ at, value }) => [at / MINUTE, value])), { label: "ahead" });
  mock.timers.tick(MINUTE);
  isOn.set(true);
  assert.deepEqual(heard, [[[15, 15], [30, 30]]]);
  mock.timers.tick(14 * MINUTE);
  assert.deepEqual(heard[1], [[30, 30], [45, 45]]);
});

test("what nobody knows yet, and what fails, is left out", () => {
  const late = new Alarm();
  const value = computed(() => (late.hasCome(MINUTE) ? (late.hasCome(2 * MINUTE) ? 2 : unknown) : 1));
  assert.deepEqual(inMinutes(value.ahead("1 h")), [[2, 2]]);
  const fails = computed(() => {
    if (late.hasCome(MINUTE) && !late.hasCome(3 * MINUTE)) throw new Error("no");
    return late.hasCome(MINUTE);
  });
  assert.deepEqual(inMinutes(fails.ahead("1 h")), [[3, true]]);
});

test("a plan changes what is ahead, and a computed that remembers stays as it is", () => {
  const mode = observable("Away");
  const alarm = new Alarm();
  (mode as unknown as { [NODE]: Source })[NODE].ahead = (content) => (alarm.hasCome(20 * MINUTE) ? "Home" : content);
  const target = computed(() => (mode() === "Home" ? 21 : 16));
  assert.deepEqual(inMinutes(target.ahead("1 h")), [[20, 21]]);
  assert.equal(target(), 16);

  let count = 0;
  const remembers = accessor(new Derived(() => (mode(), ++count), undefined, true), readable) as unknown as () => number;
  const both = computed(() => `${mode()} ${remembers()}`);
  assert.deepEqual(inMinutes(both.ahead("1 h")), [[20, "Home 1"]]);
  assert.equal(count, 1);
});

test("it ends when something changes each second, or depends on itself", () => {
  const seconds = clock("1 s");
  assert.equal(seconds.ahead("24 h")().length, 499);
  const circle: Computed<number> = computed((): number => circle() + 1);
  assert.deepEqual(circle.ahead("1 h")(), []);
});
