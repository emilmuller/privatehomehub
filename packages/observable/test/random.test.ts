import assert from "node:assert/strict";
import { test } from "node:test";

import { batch, computed, observable, unknown, whenever, type Readable, type Reaction } from "../src/index.ts";
import { valueOf } from "../src/graph.ts";

/** Always the same numbers for the same seed, so that a failure can be repeated. */
function random(seed: number): (below: number) => number {
  return (below) => {
    seed = (seed * 1_103_515_245 + 12_345) % 2 ** 31;
    return Math.floor((seed / 2 ** 31) * below);
  };
}

const NONE = Symbol("none");
const EVERY = Number(process.env.SEEDS ?? 300);

test("random values, computeds and reactions agree with working everything out each time", () => {
  for (let seed = 1; seed <= EVERY; seed++) {
    const pick = random(seed);
    const sources = Array.from({ length: 4 }, () => observable<number>(pick(3)));
    /** The same without the library: every read works everything out again. */
    const plain: (() => number | typeof NONE)[] = sources.map((source) => () => source.ifUnknown(NONE) as number);
    const all: Readable<number>[] = [...sources];
    for (let index = 0; index < 12; index++) {
      const [a, b, c] = [pick(all.length), pick(all.length), pick(all.length)];
      const way = pick(3);
      // Which ones it reads depends on what it reads.
      const from = (get: (index: number) => number) =>
        way === 0 ? (get(a) % 2 ? get(b) : get(c)) : way === 1 ? get(a) + get(b) : Math.min(get(a), 1);
      all.push(computed(() => from((at) => all[at]!())));
      plain.push(() => {
        try {
          return from((at) => {
            const value = plain[at]!();
            if (value === NONE) throw NONE;
            return value;
          });
        } catch {
          return NONE;
        }
      });
    }
    const expected = new Map<number, unknown>();
    const seen = new Map<number, unknown>();
    const reactions = new Map<number, Reaction>();
    let calls = 0;
    for (let step = 0; step < 60; step++) {
      const at = pick(all.length);
      const act = pick(6);
      if (act === 0 && !reactions.has(at)) {
        expected.set(at, plain[at]!());
        seen.set(at, plain[at]!());
        reactions.set(at, whenever(all[at]!.changed, (now) => (calls++, seen.set(at, now))));
      } else if (act === 1) {
        reactions.get(at)?.cancel();
        for (const map of [reactions, expected, seen]) map.delete(at);
      } else if (act === 2) {
        assert.equal(all[at]!.ifUnknown(NONE), plain[at]!(), `seed ${seed}, step ${step}`);
      } else {
        const change = () => sources[pick(4)]!.set(pick(5) ? pick(4) : unknown);
        calls = 0;
        if (act === 3) batch(() => [change(), pick(2) && all[at]!.ifUnknown(0), change()]);
        else change();
        let changes = 0;
        for (const watched of reactions.keys()) {
          const now = plain[watched]!();
          // Unknown is no news, so whoever watches keeps the last value.
          if (now !== NONE && now !== expected.get(watched)) {
            changes++;
            expected.set(watched, now);
          }
        }
        assert.deepEqual([...seen], [...expected], `seed ${seed}, step ${step}`);
        assert.equal(calls, changes, `seed ${seed}, step ${step}: once for each change`);
      }
    }
    for (const reaction of reactions.values()) reaction.cancel();
    assert.ok(all.every((value) => !valueOf(value)!.subs && !valueOf(value)!.deps), `seed ${seed}: nothing is left`);
  }
});
