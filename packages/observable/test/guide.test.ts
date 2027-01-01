import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { test } from "node:test";

/** What the examples use without saying where it comes from. */
const AROUND = `
import * as all from "../src/index.ts";
import {
  observable, computed, loaded, observableMap, unknown, event, every, whenever, once, untilAsync, scope, batch,
} from "../src/index.ts";
declare const light: { turnOn(): void }, fan: { start(): void }, valve: { open(): void; close(): void };
declare const button: { pressed: all.Event }, soil: { isWet: all.Computed<boolean> }, washer: typeof soil & { isDone: all.Computed<boolean> };
declare const hall: { motion: all.Observable<boolean> }, user: all.Observable<string>, isSunUp: all.Computed<boolean>;
declare const tell: (text: string) => void, showWelcome: () => void, search: () => void, send: () => void, checkMail: () => void;
declare const evening: { begins: all.Event, ends: all.Event }, fileAdded: all.Event<{ changed: all.Event }>, save: (file: object) => void;
declare const waterAsync: () => Promise<void>, results: all.Observable<unknown>;
declare const amount: all.Observable<number>, price: typeof amount, progress: typeof amount, temperature: typeof amount;
declare const isOpen: all.Observable<boolean>, isWarm: typeof isOpen, searchText: all.Observable<string>, doorbell: all.FireableEvent;
`;

test("the examples in the guide are right", () => {
  const guide = readFileSync(new URL("../README.md", import.meta.url), "utf8");
  const examples = [...guide.matchAll(/```ts\n(.*?)```/gs)].map(([, code]) => `(async () => {\n${code}\n});`);
  assert.ok(examples.length > 15);
  const file = new URL("examples.tmp.ts", import.meta.url);
  writeFileSync(file, `${AROUND}${examples.join("\n")}`);
  try {
    execFileSync(process.execPath, [new URL("../node_modules/typescript/bin/tsc", import.meta.url).pathname, "--noUnusedLocals", "false"], {
      cwd: new URL("..", import.meta.url),
      stdio: "pipe",
    });
  } catch (error) {
    assert.fail(String((error as { stdout: Buffer }).stdout));
  } finally {
    rmSync(file);
  }
});
