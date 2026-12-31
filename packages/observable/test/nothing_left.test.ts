import assert from "node:assert/strict";
import { test } from "node:test";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";

import {
  anyOf, computed, event, loaded, observable, observableMap, once, scope, untilAsync, whenever, type Readable,
} from "../src/index.ts";
import { valueOf } from "../src/graph.ts";

setFlagsFromString("--expose-gc");
const collect: () => void = runInNewContext("gc");

/** How many computeds and reactions hear about it when this value changes. */
function subscriptions(readable: Readable<any>): number {
  let count = 0;
  for (let link = valueOf(readable)!.subs; link; link = link.nextSub) count++;
  return count;
}

test("a computed subscribes only while something uses it", () => {
  const source = observable(1);
  const doubles = Array.from({ length: 5000 }, () => computed(() => source() * 2));
  const sum = computed(() => doubles.reduce((total, double) => total + double(), 0));
  assert.equal(sum(), 10_000);
  assert.equal(subscriptions(source), 0, "reading a computed leaves nothing behind");
  const reaction = whenever(sum.changed, () => {});
  assert.equal(subscriptions(source), 5000);
  source.set(2);
  assert.equal(sum(), 20_000);
  reaction.cancel();
  assert.equal(subscriptions(source), 0);
  source.set(3);
  assert.equal(sum(), 30_000, "it is still right afterwards");
});

test("a computed lets go of what it doesn't read any more", () => {
  const [which, ...values] = Array.from({ length: 1001 }, (_, index) => observable(index));
  which!.set(0);
  const chosen = computed(() => values[which!()]!());
  const reaction = whenever(chosen.changed, () => {});
  for (let index = 0; index < 1000; index++) which!.set(index);
  assert.equal(values.filter((value) => subscriptions(value) > 0).length, 1);
  reaction.cancel();
  assert.equal(values.filter((value) => subscriptions(value) > 0).length + subscriptions(which!), 0);
});

test("whatever is cancelled, done or too late leaves nothing behind", async () => {
  const isDone = observable(false);
  const { signal, abort } = Object.assign(new AbortController(), { abort() {} });
  const evening = new AbortController();
  for (let index = 0; index < 1000; index++) {
    whenever(isDone, () => {}).cancel();
    whenever(isDone, () => {}, { signal: evening.signal });
    whenever(isDone.changed, () => {}, { signal: evening.signal });
    once(isDone, () => {}, { maxWait: "1 ms" });
    void untilAsync(isDone, { maxWait: "1 ms" });
    untilAsync(isDone, { signal: evening.signal }).catch(() => {});
    whenever(event(), () => {}, { stopWhen: isDone }).cancel();
    scope(() => whenever(computed(() => !isDone()), () => {})).cancel();
    loaded(async () => isDone()).cancel();
  }
  void signal, abort;
  assert.ok(subscriptions(isDone) > 0);
  evening.abort();
  await new Promise((done) => setTimeout(done, 20));
  assert.equal(subscriptions(isDone), 0);
  once(isDone, () => {});
  void untilAsync(isDone);
  assert.equal(subscriptions(isDone), 2);
  isDone.set(true);
  assert.equal(subscriptions(isDone), 0);
});

test("what a reaction has started ends with it, and is forgotten once it has ended", async () => {
  const [opened, closed] = [event(), observable(false)];
  const door = whenever(opened, () => void once(closed, () => {}), { ifRunning: "parallel" });
  for (let index = 0; index < 1000; index++) opened.fire();
  assert.equal(subscriptions(closed), 1000);
  closed.set(true);
  assert.equal(subscriptions(closed), 0);
  closed.set(false);
  opened.fire();
  door.cancel();
  assert.equal(subscriptions(closed), 0);
});

test("only the latest run keeps what it has started", async () => {
  const [opened, closed] = [event(), observable(false)];
  const door = whenever(opened, async () => {
    whenever(closed, () => {});
    await Promise.race([untilAsync(closed), 1]);
  });
  for (let index = 0; index < 1000; index++) {
    opened.fire();
    await new Promise((done) => setImmediate(done));
  }
  assert.equal(subscriptions(closed), 2);
  door.cancel();
  assert.equal(subscriptions(closed), 0);
});

test("options that are wrong leave nothing behind", async () => {
  const isDone = observable(false);
  const wrong = { stopWhen: 5, maxWait: "5 minutes" };
  for (const [name, value] of Object.entries(wrong)) {
    assert.throws(() => once(isDone, () => {}, { [name]: value }), TypeError);
    await assert.rejects(async () => untilAsync(isDone, { [name]: value }), TypeError);
  }
  assert.equal(subscriptions(isDone), 0);
});

test("a signal that lives on doesn't collect what has ended", async () => {
  let listeners = 0;
  const signal = Object.assign(new EventTarget(), { aborted: false, reason: undefined }) as unknown as AbortSignal;
  const [add, remove] = [signal.addEventListener.bind(signal), signal.removeEventListener.bind(signal)];
  signal.addEventListener = ((...given: Parameters<typeof add>) => (listeners++, add(...given))) as typeof add;
  signal.removeEventListener = ((...given: Parameters<typeof remove>) => (listeners--, remove(...given))) as typeof remove;
  const pressed = event();
  const reaction = whenever(pressed, () => untilAsync(pressed, { signal }), { signal });
  once(pressed, () => {}, { signal });
  loaded(async () => 1, { signal }).cancel();
  pressed.fire();
  await untilAsync(pressed, { signal, maxWait: "1 ms" });
  assert.equal(listeners, 2);
  reaction.cancel();
  await new Promise((done) => setTimeout(done));
  assert.equal(listeners, 0);
});

test("a map forgets the keys that nobody depends on", () => {
  const map = observableMap<number, number>();
  const seen = Array.from({ length: 1000 }, (_, key) => whenever(computed(() => map.has(key)), () => {}));
  seen.forEach((reaction) => reaction.cancel());
  collect();
  const before = process.memoryUsage().heapUsed;
  for (let round = 0; round < 50; round++) {
    for (let key = 0; key < 1000; key++) whenever(computed(() => map.get(key + round * 1000) === 1), () => {}).cancel();
  }
  collect();
  assert.ok(process.memoryUsage().heapUsed - before < 500_000);
});

test("what nobody uses is removed from memory, although the source stays", async () => {
  const [source, pressed] = [observable(1), event()];
  const made = (() => {
    const text = computed(() => `${source()}`);
    text();
    const reaction = whenever(anyOf(pressed, text.changed), () => {});
    source.set(2);
    reaction.cancel();
    return [text, reaction].map((thing) => new WeakRef<object>(thing));
  })();
  await new Promise((done) => setTimeout(done));
  collect();
  assert.deepEqual(made.map((thing) => thing.deref()), [undefined, undefined]);
});
