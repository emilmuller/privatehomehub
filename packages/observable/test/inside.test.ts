import assert from "node:assert/strict";
import { test } from "node:test";

import { batch, computed, observable, scope, unknown, whenever } from "../src/index.ts";
import { currentRun, remember, Wait } from "../src/inside.ts";

class Length {
  readonly #meters: number;
  constructor(meters: number) {
    this.#meters = meters;
  }
  equals(other: Length): boolean {
    return this.#meters === other.#meters;
  }
}

test("objects of a class are the same if they say so", () => {
  const length = observable(new Length(2));
  let changes = 0;
  whenever(length.changed, () => changes++);
  length.set(new Length(2));
  assert.equal(changes, 0);
  length.set(new Length(3));
  assert.equal(changes, 1);
});

test("what starts in a scope later ends with it", () => {
  const isOn = observable(false);
  let runs = 0;
  const page = scope(() => {});
  assert.equal(page.run(() => (whenever(isOn.becameTrue, () => runs++), "done")), "done");
  isOn.set(true);
  page.cancel();
  isOn.set(false);
  isOn.set(true);
  assert.equal(runs, 1);
  page.run(() => whenever(isOn, () => runs++));
  assert.equal(runs, 1, "nothing starts in a cancelled scope");
});

test("everything knows the scope that it comes from in the end", () => {
  const isOn = observable(false);
  const roots = new Set<unknown>();
  scope(() => {
    roots.add(currentRun()!.root);
    scope(() => roots.add(currentRun()!.root));
    whenever(isOn, () => roots.add(currentRun()!.root));
  });
  isOn.set(true);
  assert.equal(roots.size, 1);
});

test("a condition that was true before a restart hasn't become true again", () => {
  const known = new Map<string, boolean>();
  remember({
    truthOf: (trigger) => ({
      wasTrue: known.get(String(trigger)) ?? false,
      note: (isTrue) => void known.set(String(trigger), isTrue),
    }),
    pastOf: () => undefined,
  });
  const temperature = observable<number>(30);
  let runs = 0;
  const start = () => scope(() => whenever(() => temperature() > 25, () => runs++));
  start().cancel();
  assert.equal(runs, 1);
  temperature.set(unknown);
  const again = start();
  temperature.set(30);
  assert.equal(runs, 1);
  temperature.set(20);
  temperature.set(26);
  assert.equal(runs, 2);
  again.cancel();
  temperature.set(20);
  start();
  assert.equal(runs, 2);
  remember(undefined);
  assert.equal(computed(() => temperature() > 25)(), false);
});

test("in a batch, only what is true at the end counts", () => {
  const guests = observable(false);
  let runs = 0;
  batch(() => {
    whenever(() => !guests(), () => runs++);
    guests.set(true);
  });
  assert.equal(runs, 0);
  guests.set(false);
  assert.equal(runs, 1);
});

test("code after a wait knows what it belongs to", async () => {
  const isOn = observable(false);
  const found: unknown[] = [];
  whenever(isOn, async () => {
    const run = currentRun();
    await Wait.carry(Promise.resolve());
    found.push(currentRun() === run);
  });
  isOn.set(true);
  await new Promise((done) => setTimeout(done));
  assert.deepEqual(found, [true]);
  assert.equal(currentRun(), undefined);
});
