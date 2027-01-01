// A home without a hub, for the tests.

import * as home from "../src/inside.ts";
import type { Host } from "../src/inside.ts";
import type { Command, Row, Shown, Step } from "../src/host.ts";

export const ordered: { row: string; command: Command; origin?: { file: string; at?: string } | undefined }[] = [];
export const claims = new Map<number, { file: string; row: string; state: string; byHand?: number | string; failSafe?: "off"; wanted: Command | null | undefined }>();
/** What each claim will want. */
export const coming = new Map<number, readonly { at: number; wanted: Command | null }[]>();
export const published = new Map<string, Row>();
export const values = new Map<string, Shown[]>();
export const saved = new Map<string, Record<string, unknown>>();
export const told: string[] = [];
export const lent: [name: string, value: unknown][] = [];
export const logged: string[] = [];
/** What a test wants from the home that it runs in, and how each test went. */
export const steps: { id: number; what: Step; words: string }[] = [];
/** What was planned and is due. */
export const due: [row: string, command: Command][] = [];
export const tested: ({ words: string; at?: string } | undefined)[] = [];

const host: Host = {
  order(id, row, command, origin) {
    ordered.push({ row, command, origin });
    if (id) answers.push(id);
  },
  claim: (claim, of, wanted) => void claims.set(claim, { ...of, wanted }),
  letGo: (claim) => void (claims.delete(claim), coming.delete(claim)),
  comes: (claim, changes) => void coming.set(claim, changes),
  publish(_file, rows, shown) {
    for (const row of rows) published.set(row.key, structuredClone(row));
    if (rows[0]) values.set(rows[0].key, structuredClone(shown));
  },
  due: (row, command) => void (due.push([row, command]), home.act(row, command)),
  lend: (file, name, { value }) => void lent.push([`${file}/${name}`, value]),
  withdraw: (_file, keys) => keys.forEach((key) => published.delete(key)),
  save(file, name, value) {
    const all = saved.get(file) ?? {};
    if (value === undefined) delete all[name];
    else all[name] = JSON.parse(JSON.stringify(value));
    saved.set(file, all);
  },
  tell: (_file, whom, words) => void told.push(`${whom}: ${words}`),
  step: (id, what, words) => void steps.push({ id, what, words }),
  tested: (problem) => void tested.push(problem),
  log: (_file, level, words) => void logged.push(`${level}: ${words}`),
  offset: () => 60,
  all: () => unheard.splice(0),
  recall: (id, row, from, until) => void recalls.push({ id, row, from, until }),
  wait: () => {},
  unwait: () => {},
};
/** What code wants to know of the past. */
export const recalls: { id: number; row: string; from: number; until: number }[] = [];
/** Devices that the host only tells about when code looks at all of them. */
export const unheard: home.Told[] = [];
home.connect(host);

const answers: number[] = [];
/** The devices do what was asked. */
export const answer = (problem?: string) => answers.splice(0).forEach((id) => home.answered(id, problem));

export const row = (key: string, name: string, kind: string, more: Partial<Row> = {}): Row => ({
  key, name, kind, details: {}, can: [], careful: [], reachable: true, ...more,
});

/** Runs a file as the engine does. */
export function run<T extends Record<string, unknown>>(name: string, evaluate: () => T, version = "1"): T {
  let exports!: T;
  home.startFile(name, version, structuredClone(saved.get(name) ?? {}), () => (exports = evaluate()));
  return exports;
}

export * from "../src/inside.ts";
