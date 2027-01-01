// What TypeScript has to find before the code runs, and the types that it has to know by itself. `npm run check` checks this.

import { test } from "node:test";

import {
  anyOf, computed, delayAsync, event, loaded, observable, observableMap, once, unknown, untilAsync, whenever, type Computed, type Observable,
} from "../src/index.ts";

type Is<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;
const is = <_ extends true>() => {};

test("the types are right", () => {});

export function mistakes() {
  const isOn = observable(false);
  const degrees = observable(20);
  const mood = observable<"cozy" | "bright">("cozy");
  const isWarm = computed(() => degrees() > 25);
  const pressed = event();
  const said = event<string>();

  is<Is<typeof isOn, Observable<boolean>>>();
  is<Is<typeof isWarm, Computed<boolean>>>();
  is<Is<ReturnType<typeof mood>, "cozy" | "bright">>();
  is<Is<typeof all, Computed<{ on: boolean; level: number }>>>();
  const all = computed(() => ({ on: isOn(), level: degrees() }));
  const maybe = computed(() => (isOn() ? degrees() : unknown));
  is<Is<typeof maybe, Computed<number>>>();
  const text = loaded(async () => "text");
  is<Is<ReturnType<typeof text>, string>>();

  whenever(said, (words, { signal }) => (words.length, signal.aborted));
  whenever(pressed, ({ signal }) => signal.aborted);
  whenever(degrees.changed, (now, { before }) => (now.toFixed(), before?.toFixed()));
  whenever(anyOf(said, degrees.changed), (value) => is<Is<typeof value, string | number>>());
  whenever(() => degrees() > 25 && isOn(), () => {});
  once(isWarm, () => {}, { maxWait: "2 h" });
  void (async () => {
    const words = await untilAsync(said);
    is<Is<typeof words, string>>();
    const answer = await untilAsync(said, { maxWait: "5 min" });
    is<Is<typeof answer, string | false>>();
    const isDone = await untilAsync(pressed);
    is<Is<typeof isDone, true>>();
  });

  // @ts-expect-error A computed isn't set.
  isWarm.set(true);
  // @ts-expect-error The wrong kind of value.
  isOn.set("yes");
  // @ts-expect-error Not one of the two.
  mood.set("dark");
  // @ts-expect-error Only true and false can be turned around.
  degrees.toggle();
  // @ts-expect-error A forgotten ().
  computed(() => isOn);
  // @ts-expect-error A forgotten ().
  const text1 = isOn ? "on" : "off";
  // @ts-expect-error A forgotten ().
  const isHot = degrees > 25;
  // @ts-expect-error A forgotten ().
  whenever(() => isOn, () => {});
  // @ts-expect-error Neither an event nor true or false.
  whenever(degrees, () => {});
  // @ts-expect-error A computed can't wait.
  computed(async () => 1);
  // @ts-expect-error A number can't be true for a while.
  degrees.hasBeenTrueFor("5 min");
  // @ts-expect-error A number doesn't become true.
  whenever(degrees.becameTrue, () => {});
  // @ts-expect-error A time that is written wrong.
  void delayAsync("5 minutes");
  // @ts-expect-error A time without a unit.
  void delayAsync(5000);
  // @ts-expect-error An option that is written wrong.
  whenever(pressed, () => {}, { ifRuning: "restart" });
  // @ts-expect-error An option of once.
  whenever(pressed, () => {}, { maxWait: "5 min" });
  // @ts-expect-error The event comes with a text.
  said.fire();
  // @ts-expect-error The event comes with nothing.
  pressed.fire("now");
  // @ts-expect-error Only events that your code has made can be fired.
  degrees.changed.fire(3);
  // @ts-expect-error The wrong kind of value.
  observableMap([["milk", 20]]).set("milk", "20");
  return [text1, isHot];
}
