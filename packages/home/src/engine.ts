// Runs the files, and says what is going on in them.

import { explain, onActivity, onError, type Activity, type Explanation, type Reaction, type Readable } from "../../observable/src/index.ts";
import { accessor, NODE, readable, remember, type Accessor, type Happening } from "../../observable/src/inside.ts";
import { place } from "./clock.ts";
import { currentFile, File, fileAt, files, RULES, type Saved } from "./file.ts";
import { connect as connectHost, host, type Host } from "./host.ts";
import { OwnKeep } from "./keep.ts";
import { plain } from "./publish.ts";
import { rowOf } from "./state.ts";
import { unitOf } from "./units.ts";

/** Has to be called once, before any file starts. */
export function connect(around: Host): void {
  connectHost(around);
  remember({
    truthOf: (trigger, action) => currentFile()?.truthOf(`${textOf(trigger)} => ${textOf(action)}`),
    pastOf: (trigger, action) => currentFile()?.pastOf(`${(trigger as unknown as Happening).label} => ${textOf(action)}`),
  });
  const from = new WeakMap<Reaction, File>();
  onActivity(({ what, reaction, run, error }: Activity) => {
    if (what === "created") {
      const file = currentFile();
      if (!file) return;
      from.set(reaction, file);
      return file.follow(reaction, fileAt(new Error().stack));
    }
    const file = from.get(reaction);
    const rule = file?.ruleOf(reaction);
    if (!rule) return;
    if (what === "started") {
      rule.times++;
      rule.startedAt = Date.now();
      rule.problem = undefined;
      if (run) file!.runs.set(run, rule);
    } else if (what !== "skipped") {
      rule.endedAt = Date.now();
      if (error !== undefined && what === "failed") rule.problem = String((error as Error)?.message ?? error);
    }
  });
  onError((error) => {
    const place = fileAt((error as Partial<Error> | undefined)?.stack);
    host().log(currentFile()?.name ?? place?.slice(RULES.length).replace(/:\d+:\d+$/, ""), "error", inWords(error));
  });
  const log = (...words: unknown[]) => host().log(currentFile()?.name, "info", words.map(inWords).join(" "));
  Object.assign(globalThis, { console: { log, info: log, debug: log, warn: log, error: log } });
}

/** The code of a function. An observable has none that says anything. */
const textOf = (it: Function) => (NODE in it ? `value ${(it as unknown as Accessor)[NODE].label ?? ""}` : Function.prototype.toString.call(it));

/** An error with where it comes from, and anything else in the way that people read it. */
function inWords(value: unknown): string {
  if (value instanceof Error) {
    const cause = value.cause === undefined ? "" : `\nBecause: ${inWords(value.cause)}`;
    // Some engines begin the stack with the message, and others don't.
    const { stack = "" } = value;
    return `${stack.startsWith(value.name) ? "" : `${value.name}: ${value.message}\n`}${stack}${cause}`;
  }
  if (typeof value === "string") return value;
  if (typeof value !== "object" || value === null || Object.getPrototypeOf(value) !== Object.prototype && !Array.isArray(value)) return String(value);
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

/** Runs a file. `evaluate` runs its code and returns what it exports. */
export function startFile(name: string, version: string, saved: Saved, evaluate: () => Readonly<Record<string, unknown>>): void {
  new File(name, version, saved).start(evaluate);
}

export function stopFile(name: string): void {
  for (const file of [...files()]) if (file.name === name) file.stop();
}

/** Those that use others end before these do. */
export function stopFiles(): void {
  for (const file of [...files()].reverse()) file.stop();
}

/** A rule in a file, and what it's doing. In a form that JSON can hold. */
export interface RuleNow {
  readonly kind: "whenever" | "once" | "keep";
  readonly label?: string;
  /** Where in the code it is, as the engine says it. */
  readonly at?: string;
  readonly state: "waiting" | "running";
  /** What a `keep` sets, and what it wants it to be. */
  readonly keeps?: Reason;
  /** When it will want something else in the coming day, and what. */
  readonly next?: { readonly at: number; readonly value: unknown; readonly unit?: string };
  /** What the host knows a `keep` of a real device by. */
  readonly claim?: number;
  readonly times: number;
  readonly startedAt?: number;
  readonly endedAt?: number;
  /** Why it failed the last time. */
  readonly problem?: string;
  readonly because: readonly Reason[];
}

/** Something that a rule depends on, and what that comes from. */
export interface Reason {
  readonly kind: Explanation["kind"];
  readonly label?: string;
  /** For a state of a device. */
  readonly row?: string;
  readonly state?: string;
  /** Not there while nobody knows it. */
  readonly value?: unknown;
  readonly unit?: string;
  readonly problem?: string;
  readonly since?: number;
  readonly changesAt?: number;
  readonly because?: readonly Reason[];
}

/** Everything that a file is doing right now, and why. */
export function overview(): { file: string; rules: RuleNow[] }[] {
  return [...files()].map((file) => ({ file: file.name, rules: file.rules().map(ruleNow) }));
}

function ruleNow({ reaction, at, times, startedAt, endedAt, problem }: ReturnType<File["rules"]>[number]): RuleNow {
  const all = { ...(at && { at }), times, ...(startedAt && { startedAt }), ...(endedAt && { endedAt }), ...(problem && { problem }) };
  if (reaction instanceof OwnKeep) {
    const { label, state, wanted, claim } = reaction;
    const why = reasonOf(explain(wanted as never));
    const { value, unit, problem, because = [], since } = why;
    const target = reasonOf(explain(state as never));
    const [next] = (accessor(wanted, readable) as unknown as Readable<unknown>).ahead("24 h").ifUnknown([]);
    return {
      ...all, kind: "keep", ...(next?.value !== undefined && { next: { at: next.at, value: plain(next.value), ...(unitOf(next.value) && { unit: unitOf(next.value)! }) } }), ...(label && { label }), ...(claim && { claim }), state: "waiting", because,
      keeps: { kind: target.kind, ...(target.label && { label: target.label }), ...(target.row && { row: target.row, state: target.state! }), ...(value !== undefined && { value }), ...(unit && { unit }), ...(problem && { problem }), ...(since && { since }) },
    };
  }
  const { label, state, because } = explain(reaction as Reaction);
  const kind = (reaction as Reaction & { isOnce: boolean }).isOnce ? "once" : "whenever";
  return { ...all, kind, ...(label && { label }), state: state === "running" ? "running" : "waiting", because: because.map(reasonOf) };
}

function reasonOf({ kind, label, of, value, error, since, changesAt, because }: Explanation): Reason {
  const known = value !== undefined && typeof value !== "symbol" ? plain(value) : undefined;
  const unit = unitOf(value);
  const device = typeof of === "function" ? rowOf(of as Accessor) : undefined;
  // That the sun is up at home says it all.
  const causes = because.filter((one) => one.of !== place);
  return {
    kind, ...(label && { label }), ...device, ...(known !== undefined && known !== null && { value: known }), ...(unit && { unit }),
    ...(error !== undefined && { problem: String((error as Error)?.message ?? error) }), ...(since && { since: since.getTime() }),
    ...(changesAt && { changesAt: changesAt.getTime() }), ...(causes.length && { because: causes.map(reasonOf) }),
  };
}
