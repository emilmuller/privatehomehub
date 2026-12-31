import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

import { computed, event, observable, onActivity, onError, untilAsync, whenever, type Readable } from "../src/index.ts";
import { valueOf } from "../src/graph.ts";

let errors: string[] = [];
beforeEach(() => {
  errors = [];
});
const listening = onError((error) => errors.push((error as Error).message));

const messageOf = (work: () => unknown) => {
  try {
    work();
  } catch (error) {
    return (error as Error).message;
  }
  return undefined;
};

/** `length` computeds, each of which reads the one before. */
function chain(first: Readable<number>, length: number): Readable<number> {
  let last = first;
  for (let index = 0; index < length; index++) {
    const before = last;
    last = computed(() => before() + 1);
  }
  return last;
}

test("a circle is an error that names all of it, and it is over when the circle is", () => {
  const isCircle = observable(true);
  const a: Readable<number> = computed(() => (isCircle() ? b() : 1), { label: "a" });
  const b: Readable<number> = computed(() => c() + 1, { label: "b" });
  const c: Readable<number> = computed(() => a() + 1, { label: "c" });
  assert.equal(messageOf(a), "This depends on itself: “a” → “b” → “c” → “a”.");
  assert.match(messageOf(c)!, /depends on itself/);
  isCircle.set(false);
  assert.deepEqual([a(), b(), c()], [1, 3, 2]);
  const seen: number[] = [];
  const reactions = [a, b, c].map((value) => whenever(value.changed, (now) => seen.push(now)));
  isCircle.set(true);
  assert.equal(messageOf(b), "This depends on itself: “a” → “b” → “c” → “a”.");
  isCircle.set(false);
  assert.deepEqual([a(), b(), c(), seen], [1, 3, 2, []]);
  reactions.forEach((reaction) => reaction.cancel());
  assert.equal(valueOf(isCircle)!.subs, undefined);
});

test("a very long circle is an error, too", () => {
  const start = observable(0);
  let last: Readable<number> = start;
  const first: Readable<number> = computed(() => last() + start());
  last = chain(first, 10_000);
  assert.match(messageOf(first)!, /depends on itself/);
  whenever(last.changed, () => {});
  assert.match(messageOf(last)!, /depends on itself/);
  last = start;
  start.set(1);
  assert.equal(first(), 2);
});

test("a chain of 100,000 computeds fits, watched or not", () => {
  const start = observable(1);
  const end = chain(start, 100_000);
  assert.equal(end(), 100_001);
  start.set(2);
  assert.equal(end(), 100_002);
  const seen: number[] = [];
  const reaction = whenever(end.changed, (now) => seen.push(now));
  start.set(3);
  start.set(4);
  assert.deepEqual([end(), seen], [100_004, [100_003, 100_004]]);
  reaction.cancel();
  assert.equal(valueOf(start)!.subs, undefined);
  assert.equal(end(), 100_004);
});

test("a function that catches every error can't break a long chain", () => {
  const start = observable(1);
  const careless = (before: Readable<number>) => computed(() => {
    try {
      return before() + 1;
    } catch {
      return -1000;
    }
  });
  let last: Readable<number> = start;
  for (let index = 0; index < 500; index++) last = careless(last);
  assert.equal(last(), 501);
});

test("a full stack is an error like any other, and everything works afterwards", () => {
  const start = observable(1);
  const deep = computed(() => {
    const dive = (): number => dive() + 1;
    return start() === 1 ? dive() : start();
  });
  const fine = computed(() => start() * 2);
  const seen: number[] = [];
  whenever(fine.changed, (now) => seen.push(now));
  whenever(deep.changed, (now) => seen.push(now));
  assert.match(messageOf(deep)!, /stack/);
  start.set(5);
  assert.deepEqual([deep(), seen], [5, [10, 5]]);
  const everywhere = (): number => computed(() => everywhere() + 1)();
  assert.match(messageOf(everywhere)!, /never ends/);
  start.set(6);
  assert.deepEqual([deep(), fine()], [6, 12]);
});

test("an error reaches only what depends on it, and ends when the value is fine again", () => {
  const amount = observable(1);
  const price = computed(() => {
    if (amount() < 0) throw new Error("Negative");
    return amount() * 10;
  });
  const text = computed(() => `${price()} kr`);
  const other = computed(() => amount() + 1);
  const seen: unknown[] = [];
  whenever(text.changed, (now) => seen.push(now));
  whenever(other.changed, (now) => seen.push(now));
  whenever(() => price() > 100, () => seen.push("expensive"));
  amount.set(-1);
  amount.set(-2);
  assert.deepEqual([seen.splice(0), errors.splice(0), messageOf(text)], [[0, -1], ["Negative"], "Negative"]);
  amount.set(11);
  assert.deepEqual([seen, errors], [["110 kr", 12, "expensive"], []]);
});

test("reactions that keep causing each other are stopped, and work again after the next change", () => {
  const [left, right] = [observable(0), observable(0)];
  let isEndless = true;
  let others = 0;
  whenever(left.changed, (now) => isEndless && right.set(now + 1), { label: "Left" });
  whenever(right.changed, (now) => isEndless && left.set(now + 1), { label: "Right" });
  whenever(event(), () => {});
  whenever(left.changed.where((now) => now === 1), () => others++);
  left.set(1);
  assert.equal(errors.length, 1);
  assert.match(errors[0]!, /“Left” and “Right” kept causing each other/);
  assert.equal(others, 1);
  isEndless = false;
  left.set(1);
  assert.deepEqual([others, errors.length], [2, 1]);
});

test("whatever throws, the rest goes on", async () => {
  const pressed = event();
  let count = 0;
  listening.cancel();
  const failing = onError(() => {
    throw new Error("Even this one fails");
  });
  const { error } = console;
  console.error = () => count++;
  const activities = onActivity(() => {
    throw new Error("Broken listener");
  });
  try {
    whenever(pressed, () => {
      throw undefined;
    });
    whenever(pressed, async () => {
      await untilAsync(pressed);
      throw new Error("Late");
    });
    whenever(pressed.where(() => {
      throw new Error("Broken test");
    }), () => count += 1000);
    let runs = 0;
    whenever(pressed, () => runs++);
    pressed.fire();
    pressed.fire();
    await new Promise((done) => setTimeout(done));
    assert.equal(runs, 2);
    assert.ok(count > 0 && count < 1000);
  } finally {
    console.error = error;
    activities.cancel();
    failing.cancel();
  }
});
