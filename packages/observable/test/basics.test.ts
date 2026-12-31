import assert from "node:assert/strict";
import { afterEach, beforeEach, mock, test } from "node:test";

import {
  anyOf, batch, observableMap, observableSet, clock, computed, delayAsync, event, every, explain, loaded, observable, onActivity, onError, once, scope, unknown, untilAsync, untracked, whenever, isCancelled,
} from "../src/index.ts";

let errors: unknown[] = [];
onError((error) => errors.push(error));
const MINUTE = 60_000;
/** Whether the engine can tell which function the code after any `await` belongs to. */
const knowsRuns = Boolean(globalThis.process?.getBuiltinModule);

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: new Date("2027-01-01T08:00:00Z") });
  errors = [];
});

afterEach(() => {
  mock.timers.reset();
  assert.deepEqual(errors.map(String), []);
});

/** Lets the time pass, and everything that waits for a promise go on. */
async function pass(ms = 0) {
  await settled();
  for (let left = ms; left > 0; left -= MINUTE) {
    mock.timers.tick(Math.min(left, MINUTE));
    await settled();
  }
  await settled();
}
const settled = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
/** The errors that were reported, which are then no surprise any more. */
const reported = () => errors.splice(0).map((error) => (error as Error).message);

test("a value is set and read", () => {
  const count = observable(1);
  count.set(2);
  assert.equal(count(), 2);
  count.update((before) => before + 1);
  assert.equal(count(), 3);
  const isOn = observable(false);
  isOn.toggle();
  assert.equal(isOn(), true);
});

test("a computed follows what it reads, and is worked out once per change", () => {
  let times = 0;
  const [width, height] = [observable(2), observable(3)];
  const area = computed(() => (times++, width() * height()));
  assert.equal(times, 0);
  assert.equal(area(), 6);
  area();
  assert.equal(times, 1);
  const seen: number[] = [];
  whenever(area.changed, (now) => seen.push(now));
  times = 0;
  batch(() => {
    width.set(4);
    height.set(5);
  });
  assert.deepEqual([seen, times, area()], [[20], 1, 20]);
  width.set(5);
  height.set(4);
  assert.deepEqual(seen, [20, 25, 20]);
});

test("a computed depends only on what it has read the last time", () => {
  let times = 0;
  const [isMetric, celsius, fahrenheit] = [observable(true), observable(20), observable(68)];
  const shown = computed(() => (times++, isMetric() ? celsius() : fahrenheit()));
  whenever(shown.changed, () => {});
  fahrenheit.set(70);
  assert.equal(times, 1);
  isMetric.set(false);
  celsius.set(3);
  assert.deepEqual([times, shown()], [2, 70]);
});

test("the same content is no change, and lists can't be changed in place", () => {
  const list = observable(["milk"]);
  let changes = 0;
  whenever(list.changed, () => changes++);
  list.set(["milk"]);
  assert.equal(changes, 0);
  assert.throws(() => list().push("bread"), TypeError);
  list.set([...list(), "bread"]);
  assert.equal(changes, 1);
});

test("unknown spreads until there is a value", () => {
  const temperature = observable<number>();
  const isWarm = computed(() => temperature() > 25);
  assert.equal(isWarm.isKnown(), false);
  assert.equal(isWarm.ifUnknown(false), false);
  assert.throws(() => isWarm(), /still unknown/);
  let times = 0;
  whenever(isWarm, () => times++);
  temperature.set(30);
  assert.deepEqual([isWarm(), times], [true, 1]);
  temperature.set(unknown);
  temperature.set(31);
  assert.equal(times, 1, "it was warm before and still is");
  temperature.set(0);
  assert.equal(temperature.ifUnknown(20), 0);
});

test("whenever runs each time, once a single time, and both right away if it is true already", () => {
  const isHot = observable(true);
  const log: string[] = [];
  whenever(isHot, () => log.push("whenever"));
  once(isHot, () => log.push("once"));
  whenever(isHot.becameTrue, () => log.push("becomes"));
  assert.deepEqual(log.splice(0), ["whenever", "once"]);
  isHot.set(false);
  isHot.set(true);
  assert.deepEqual(log, ["whenever", "becomes"]);
});

test("events bring their value, pass a test and come together", () => {
  const [front, back] = [event<string>({ label: "Front door" }), event<string>()];
  const log: string[] = [];
  whenever(anyOf(front, back), (who) => log.push(who));
  whenever(front.where((who) => who === "Anna"), (who) => log.push(`Hello ${who}`));
  front.fire("Bob");
  back.fire("Anna");
  front.fire("Anna");
  assert.deepEqual(log, ["Bob", "Anna", "Anna", "Hello Anna"]);
});

test("changed tells the value before, also through where", () => {
  const temperature = observable<number>();
  const log: unknown[] = [];
  whenever(temperature.changed, (now, { before }) => log.push([now, before]));
  whenever(temperature.changed.where((now, { before }) => now > (before ?? 0) + 5), () => log.push("rises fast"));
  temperature.set(3);
  temperature.set(20);
  assert.deepEqual(log, [[3, undefined], [20, 3], "rises fast"]);
});

test("untilAsync waits for a condition, an event, a time limit or something else", async () => {
  const [isWet, answer, bedtime] = [observable(false), event<string>(), event()];
  const log: unknown[] = [];
  void (async () => {
    log.push(await untilAsync(isWet));
    log.push(await untilAsync(isWet));
    log.push(await untilAsync(answer));
    log.push(await untilAsync(answer, { maxWait: "30 min" }));
    log.push(await untilAsync(answer, { stopWhen: bedtime }));
  })();
  await pass();
  assert.deepEqual(log, []);
  isWet.set(true);
  await pass();
  assert.deepEqual(log, [true, true]);
  answer.fire("yes");
  await pass(29 * MINUTE);
  assert.deepEqual(log.splice(0), [true, true, "yes"]);
  await pass(MINUTE);
  bedtime.fire();
  await pass();
  assert.deepEqual(log, [false, false]);
});

test("hasBeenTrueFor, debounced and atMostEvery", async () => {
  const [isOpen, text] = [observable(false), observable("")];
  const log: string[] = [];
  const at = () => new Date().toISOString().slice(14, 19);
  whenever(isOpen.hasBeenTrueFor("5 min"), () => log.push(`open ${at()}`));
  isOpen.set(true);
  await pass(3 * MINUTE);
  isOpen.set(false);
  await pass(MINUTE);
  isOpen.set(true);
  await pass(10 * MINUTE);
  assert.deepEqual(log.splice(0), ["open 09:00"]);

  const search = whenever(text.debounced("1 min").changed, (now) => log.push(now));
  for (const letter of "milk") {
    text.update((before) => before + letter);
    mock.timers.tick(10_000);
  }
  assert.equal(log.length, 0);
  await pass(MINUTE);
  assert.deepEqual(log.splice(0), ["milk"]);

  search.cancel();
  whenever(text.atMostEvery("1 min").changed, (now) => log.push(now));
  for (const letter of "abcdefgh") {
    text.set(letter);
    mock.timers.tick(10_000);
  }
  await pass(5 * MINUTE);
  assert.deepEqual(log, ["a", "f", "h"]);
});

test("hasBeenFalseFor and becameFalse", async () => {
  const hasMotion = observable<boolean>();
  const log: string[] = [];
  whenever(hasMotion.hasBeenFalseFor("2 min"), () => log.push("off"));
  whenever(hasMotion.becameFalse, () => log.push("still"));
  await pass(5 * MINUTE);
  assert.deepEqual(log, []); // Nobody knows yet.
  hasMotion.set(true);
  await pass(5 * MINUTE);
  hasMotion.set(false);
  await pass(MINUTE);
  hasMotion.set(true);
  await pass(MINUTE);
  hasMotion.set(false);
  await pass(MINUTE);
  assert.deepEqual(log.splice(0), ["still", "still"]);
  await pass(5 * MINUTE);
  assert.deepEqual(log, ["off"]);
});

test("values that depend on the time are right even if nobody watches them", () => {
  const isOpen = observable(false);
  const isOpenLong = isOpen.hasBeenTrueFor("5 min");
  isOpen.set(true);
  assert.equal(isOpenLong(), false);
  mock.timers.setTime(Date.now() + 5 * MINUTE);
  assert.equal(isOpenLong(), true);
  const isEvening = computed(() => clock("1 min")().getUTCHours() >= 18);
  assert.equal(isEvening(), false);
  mock.timers.setTime(Date.now() + 12 * 60 * MINUTE);
  assert.equal(isEvening(), true);
});

test("clock and every follow the time", async () => {
  const log: string[] = [];
  const now = clock("1 h");
  whenever(now.changed, (time) => log.push(time.toISOString().slice(11, 16)));
  const reaction = whenever(every("50 min"), () => log.push("every"));
  await pass(2 * 60 * MINUTE);
  reaction.cancel();
  await pass(60 * MINUTE);
  assert.deepEqual(log, ["every", "09:00", "every", "10:00", "11:00"]);
});

test("ifRunning decides what happens when it happens again", async () => {
  const run = async (ifRunning?: "skip" | "restart" | "queue" | "parallel") => {
    const pressed = event<number>();
    const log: string[] = [];
    whenever(pressed, async (number) => {
      log.push(`on ${number}`);
      try {
        await delayAsync("5 min");
        log.push(`done ${number}`);
      } finally {
        log.push(`off ${number}`);
      }
    }, { ifRunning });
    pressed.fire(1);
    await pass(3 * MINUTE);
    pressed.fire(2);
    await pass(20 * MINUTE);
    return log.join(", ");
  };
  assert.equal(await run(), "on 1, done 1, off 1");
  assert.equal(await run("restart"), "on 1, off 1, on 2, done 2, off 2");
  assert.equal(await run("queue"), "on 1, done 1, off 1, on 2, done 2, off 2");
  assert.equal(await run("parallel"), "on 1, on 2, done 1, off 1, done 2, off 2");
});

test("atMostEvery, stopWhen and maxWait", async () => {
  const [rang, bedtime] = [event(), event()];
  const log: string[] = [];
  whenever(rang, () => log.push("ring"), { atMostEvery: "10 min", stopWhen: bedtime });
  once(rang, () => log.push("late"), { maxWait: "0 ms" });
  await pass(1);
  rang.fire();
  await pass(5 * MINUTE);
  rang.fire();
  await pass(5 * MINUTE);
  rang.fire();
  bedtime.fire();
  await pass(60 * MINUTE);
  rang.fire();
  assert.deepEqual(log, ["ring", "ring"]);
});

test("cancelling reaches the code that waits, and finally can wait again", async () => {
  const pressed = event();
  const log: string[] = [];
  const watering = whenever(pressed, async ({ signal }) => {
    log.push("open");
    signal.addEventListener("abort", () => log.push("signal"));
    try {
      await (async () => delayAsync("30 min"))();
      log.push("never");
    } catch (error) {
      log.push(`cancelled ${isCancelled(error)}`);
      throw error;
    } finally {
      await delayAsync("1 min");
      log.push("closed");
    }
  });
  pressed.fire();
  await pass(MINUTE);
  watering.cancel();
  assert.equal(watering.state, "running");
  await pass(MINUTE);
  assert.deepEqual([log, watering.state], [["open", "signal", "cancelled true", "closed"], "ended"]);
  pressed.fire();
  assert.equal(log.length, 4);
});

test("one signal cancels everything that got it", async () => {
  const evening = new AbortController();
  const { signal } = evening;
  const pressed = event();
  let count = 0;
  whenever(pressed, () => count++, { signal });
  once(pressed, () => count++, { signal });
  const waits = [untilAsync(pressed, { signal }), delayAsync("1 h", { signal })].map((wait) => wait.catch((error) => error));
  evening.abort();
  pressed.fire();
  assert.equal(count, 0);
  assert.deepEqual(await Promise.all(waits), [signal.reason, signal.reason]);
  await assert.rejects(untilAsync(pressed, { signal }), { name: "AbortError" });
  assert.equal(whenever(pressed, () => count++, { signal }).state, "ended");
});

test("a scope cancels everything that was started in it, also later", async () => {
  const [opened, closed] = [event(), event()];
  const log: string[] = [];
  const page = scope(() => {
    whenever(opened, () => {
      once(closed, () => log.push("closed again"));
    });
  });
  opened.fire();
  closed.fire();
  opened.fire();
  page.cancel();
  closed.fire();
  opened.fire();
  assert.deepEqual(log, ["closed again"]);
});

test("loaded gets a value, again when what it reads changes, and only the newest one counts", async () => {
  const city = observable("Oslo");
  const asked: string[] = [];
  const weather = loaded(async ({ signal }) => {
    const name = city();
    asked.push(name);
    signal.addEventListener("abort", () => asked.push(`not ${name}`));
    await delayAsync(name === "Oslo" ? "10 min" : "1 min");
    if (name === "Atlantis") throw new Error("No such city");
    return `Sun in ${name}`;
  });
  const text = computed(() => `${weather()}!`);
  assert.deepEqual([weather.isLoading(), text.ifUnknown("…")], [true, "…"]);
  await pass(MINUTE);
  city.set("Bergen");
  await pass(MINUTE);
  assert.deepEqual([text(), weather.isLoading(), asked], ["Sun in Bergen!", false, ["Oslo", "not Oslo", "Bergen"]]);
  city.set("Atlantis");
  assert.equal(text(), "Sun in Bergen!");
  await pass(MINUTE);
  assert.throws(() => text(), /No such city/);
  assert.deepEqual(reported(), []);
  weather.cancel();
  city.set("Oslo");
  assert.deepEqual(asked.slice(3), ["not Bergen", "Atlantis", "not Atlantis"]);
});

test("mistakes are errors that say what to do", async () => {
  const isDark = observable(true, { label: "It's dark" });
  const problem = (work: () => unknown) => {
    try {
      work();
    } catch (error) {
      return (error as Error).message;
    }
    return "nothing";
  };
  assert.match(problem(computed(() => isDark.set(false) as never)), /set can't be used while .* is worked out/);
  assert.match(problem(computed(() => isDark as never)), /“It's dark” itself\. Write \(\)/);
  assert.match(problem(computed((async () => 1) as never)), /can't wait/);
  assert.match(problem(() => (isDark as never) > 25), /“It's dark” itself\. Write \(\)/);
  assert.match(problem(() => delayAsync("5 minutes" as never)), /"5 minutes" isn't a time/);
  assert.match(problem(() => whenever("door" as never, () => {})), /needs an event/);
  assert.match(problem(() => anyOf(isDark as never)), /only takes events/);
  const a: () => number = computed(() => b() + 1, { label: "a" });
  const b: () => number = computed(() => a() + 1, { label: "b" });
  assert.match(problem(a), /This depends on itself: “a” → “b” → “a”/);

  const pressed = event();
  whenever(pressed, () => void delayAsync("1 min"), { label: "Light" });
  pressed.fire();
  assert.match(reported()[0]!, /Write await in front .* “Light” has ended/);
});

test("an error in one reaction doesn't stop the others, and endless loops end", () => {
  const count = observable(0);
  const log: string[] = [];
  const first = whenever(count.changed, () => {
    throw new Error("Broken");
  });
  whenever(count.changed, () => log.push("fine"));
  count.set(1);
  assert.deepEqual([log, reported()], [["fine"], ["Broken"]]);
  first.cancel();
  whenever(count.changed, () => count.update((before) => before + 1), { label: "Counter" });
  count.set(2);
  assert.match(reported()[0]!, /a reaction without a label and “Counter” kept causing each other, so/);
});

test("explain says where a value comes from", () => {
  const sun = observable(false, { label: "Sun is up" });
  const isDark = computed(() => !sun(), { label: "It's dark" });
  const light = whenever(isDark, () => {}, { label: "Light" });
  const { kind, state, because } = explain(light);
  assert.deepEqual([kind, state, because[0]!.label, because[0]!.value], ["reaction", "waiting", "It's dark", true]);
  assert.deepEqual([because[0]!.because[0]!.label, because[0]!.because[0]!.of], ["Sun is up", sun]);
  assert.equal(explain(isDark.hasBeenTrueFor("5 min")).label, "It's dark for 5 min");
  assert.equal(explain(sun.changed).because[0]!.label, "Sun is up");
});

test("explain says what a function is waiting for and until when", async () => {
  const [pressed, isWet] = [event(), observable(false, { label: "The soil is wet" })];
  const start = Date.now();
  const watering = whenever(pressed, async () => {
    await untilAsync(isWet, { maxWait: "30 min" });
    await delayAsync("1 min");
  }, { ifRunning: "parallel" });
  assert.equal(explain(watering).waitingFor, undefined);
  pressed.fire();
  await pass(10 * MINUTE);
  pressed.fire();
  isWet.set(true);
  await pass();
  isWet.set(false);
  pressed.fire();
  const { state, since, waitingFor } = explain(watering);
  assert.deepEqual([state, since!.getTime() - start], ["running", 0]);
  assert.deepEqual(waitingFor!.map(({ what, endsAt }) => [what?.label, (endsAt!.getTime() - start) / MINUTE]), [
    [undefined, 11], [undefined, 11], ["The soil is wet", 40],
  ]);
  watering.cancel();
  await pass();
  assert.deepEqual([explain(watering).state, explain(watering).waitingFor], ["ended", undefined]);
  isWet.set(true);
  const reaction = whenever(isWet.hasBeenTrueFor("5 min"), () => {});
  assert.equal(explain(reaction).because[0]!.changesAt!.getTime() - Date.now(), 5 * MINUTE);
});

test("what a run has started ends when the next run starts, unless they are parallel", async () => {
  const [pressed, moved] = [event<string>(), event()];
  const log: string[] = [];
  const start = (name: string) => {
    whenever(moved, () => log.push(name));
    scope(() => scope(() => whenever(moved, () => log.push(`${name} in a scope`))));
    const movesAsync = async () => {
      await untilAsync(moved);
      log.push(`${name} raced`);
    };
    // The one that is slower is left behind.
    return Promise.race([movesAsync(), delayAsync("0 ms")]);
  };
  const one = whenever(pressed, start);
  pressed.fire("a");
  await pass(1);
  pressed.fire("b");
  await pass(1);
  moved.fire();
  await pass();
  assert.deepEqual(log.splice(0), ["b", "b in a scope", "b raced"]);
  one.cancel();
  const all = whenever(pressed, start, { ifRunning: "parallel" });
  pressed.fire("c");
  pressed.fire("d");
  await pass(1);
  moved.fire();
  await pass();
  assert.deepEqual(log.splice(0), ["c", "c in a scope", "d", "d in a scope", "c raced", "d raced"]);
  all.cancel();
  moved.fire();
  await pass();
  assert.deepEqual(log, []);
});

test("the signal of a run cancels when the next one starts", () => {
  const [pressed, clicks] = [event(), new EventTarget()];
  let count = 0;
  const reaction = whenever(pressed, ({ signal }) => clicks.addEventListener("click", () => count++, { signal }));
  pressed.fire();
  pressed.fire();
  clicks.dispatchEvent(new Event("click"));
  assert.equal(count, 1);
  reaction.cancel();
  clicks.dispatchEvent(new Event("click"));
  assert.equal(count, 1);
});

test("nothing starts any more in a run that is over", { skip: !knowsRuns }, async () => {
  const [pressed, other] = [event(), event()];
  let count = 0;
  const lateAsync = async () => {
    await new Promise((done) => setTimeout(done, 1000));
    whenever(other, () => count++);
    scope(() => whenever(other, () => count++));
    loaded(async () => count++);
    onActivity(() => count++);
    await assert.rejects(untilAsync(other), { name: "AbortError" });
  };
  const waited = whenever(pressed, lateAsync);
  const notWaited = whenever(pressed, () => void lateAsync());
  const itself = whenever(pressed, () => {
    itself.cancel();
    whenever(other, () => count++);
  });
  const page = scope(() => void lateAsync());
  pressed.fire();
  for (const one of [waited, notWaited, page]) one.cancel();
  await pass(MINUTE);
  other.fire();
  await pass();
  assert.equal(count, 0);
});

test("too many runs at once are an error, and it goes on when there are fewer", async () => {
  for (const ifRunning of ["queue", "parallel"] as const) {
    const [pressed, isOver] = [event(), observable(false)];
    let count = 0;
    const reaction = whenever(pressed, async () => {
      count++;
      await untilAsync(isOver);
    }, { ifRunning, label: "Stuck" });
    for (let index = 0; index < 3000; index++) pressed.fire();
    assert.equal(count, ifRunning === "queue" ? 1 : 1000);
    assert.deepEqual(reported(), ["1000 runs of “Stuck” haven't ended, so it doesn't start any more until one of them has."]);
    isOver.set(true);
    for (let round = 0; round < 1000; round++) await pass();
    assert.equal(count, 1000);
    pressed.fire();
    assert.equal(count, 1001);
    reaction.cancel();
  }
});

test("onActivity tells what reactions do", async () => {
  const log: string[] = [];
  const runs = new Set<unknown>();
  const activities = onActivity(({ what, reaction, run }) => {
    log.push(`${reaction.label} ${what}`);
    if (run) runs.add(run);
  });
  const pressed = event();
  const light = whenever(pressed, () => delayAsync("1 min"), { label: "Light" });
  pressed.fire();
  pressed.fire();
  await pass(MINUTE);
  pressed.fire();
  light.cancel();
  await pass();
  activities.cancel();
  light.cancel();
  assert.equal(runs.size, 2);
  assert.deepEqual(log.map((line) => line.slice(6)), ["created", "started", "skipped", "finished", "started", "cancelled"]);
});

test("untracked reads without depending", () => {
  const [a, b] = [observable(1), observable(1)];
  let times = 0;
  whenever(computed(() => (times++, a() + untracked(b))).changed, () => {});
  b.set(2);
  assert.equal(times, 1);
});

test("a map tells only who depends on the key", () => {
  const prices = observableMap([["milk", 20], ["bread", 30]]);
  let times = 0;
  const milk = computed(() => (times++, prices.get("milk") ?? 0));
  const total = computed(() => [...prices.values()].reduce((sum, price) => sum + price, 0));
  const names = computed(() => [...prices.keys()].join());
  const hasEggs = computed(() => prices.has("eggs"));
  assert.deepEqual([milk(), total(), names(), hasEggs()], [20, 50, "milk,bread", false]);
  const seen: unknown[] = [];
  for (const value of [milk, total, names, hasEggs]) whenever(value.changed as typeof total.changed, (now) => seen.push(now));
  whenever(prices.changed, (key) => seen.push(`changed ${key}`));
  times = 0;
  prices.set("bread", 35).set("bread", 35);
  assert.deepEqual([times, seen.splice(0)], [0, ["changed bread", 55]]);
  prices.set("eggs", 40);
  assert.deepEqual(seen.splice(0).sort(), [95, "changed eggs", "milk,bread,eggs", true].sort());
  prices.clear();
  assert.deepEqual([milk(), total(), names(), prices.size], [0, 0, "", 0]);
  assert.throws(() => computed(() => prices.set("milk", 1).size)(), /can't be used/);
});

test("a set tells only who depends on the value", () => {
  const home = observableSet(["Anna"]);
  let times = 0;
  const isBobHome = computed(() => (times++, home.has("Bob")));
  const isEmpty = computed(() => home.size === 0);
  const seen: string[] = [];
  whenever(isBobHome, () => seen.push("Bob is home"));
  whenever(isEmpty, () => seen.push("Nobody is home"));
  const names = computed(() => [...home].join());
  whenever(names.changed, (now) => seen.push(now));
  home.add("Carl");
  assert.equal(times, 1);
  home.add("Bob");
  home.clear();
  assert.deepEqual(seen.sort(), ["", "Anna,Carl", "Anna,Carl,Bob", "Bob is home", "Nobody is home"]);
  assert.ok(home instanceof Set);
});

test("reactions run in the order in which they were made, whatever they depend on", () => {
  const amount = observable(1);
  const [double, next] = [computed(() => amount() * 2), computed(() => amount() + 1)];
  const log: number[] = [];
  [double, next, double, amount, next, double].forEach((value, index) => whenever(value.changed, () => log.push(index)));
  amount.set(2);
  assert.deepEqual(log, [0, 1, 2, 3, 4, 5]);
});
