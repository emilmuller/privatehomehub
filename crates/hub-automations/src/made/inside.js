import { An as accessor, Bt as fileAt, Cn as onError, Dt as place, En as Wait, Fn as Happening, Ft as realState, Gn as Derived, Hn as Alarm, It as rowOf, J as act, Jn as Source, Kn as Failure, Lt as File, Mt as answered, Nt as belongsTo, Pn as readable, Pt as offeredAs, Q as plain, Rt as RULES, Sn as onActivity, Vt as files, W as implement, X as now, Xn as Value, Y as isValue, Z as orderOf, Zn as Watcher, _ as Device, a as testsOf, ar as unknown, at as gone, bn as OwnReaction, ct as idOf, dt as floorAs, et as calledInCode, fn as pack, ft as roomAs, gn as unpack, hn as unitOf, ht as learned, jt as recalled, lt as namesFor, nr as look, nt as deviceAs, o as tryTest, ot as happened, qn as NODE, r as stepped, rt as deviceWith, s as setWeather, sr as valueOf$1, st as hear, tt as describeDevices, ut as arrange, vn as connect$1, vt as OwnKeep, wt as setElectricity, xn as remember, yn as host, zt as currentFile } from "./shared.js";
// ../observable/src/explain.ts
/**
* Says what something comes from, down to the values that your code sets. An app can show it as a picture:
*
*     explain(light).because   // [{ label: "It's dark", value: true, since: …, because: […] }, …]
*/
function explain(what) {
	const known = /* @__PURE__ */ new Map();
	const watchers = [];
	try {
		return describe(what);
	} finally {
		for (const watcher of watchers) watcher.stop();
	}
	function describe(thing) {
		const value = thing instanceof Value ? thing : valueOf$1(thing);
		const key = value ?? thing;
		let found = known.get(key);
		if (!found) known.set(key, found = value ? ofValue(value) : ofOther(thing));
		return found;
	}
	function ofValue(value) {
		const watcher = new Watcher();
		watchers.push(watcher);
		watcher.track(() => look(value));
		const because = [];
		let changesAt = 1e400;
		for (let link = value.deps; link; link = link.nextDep) if (link.dep instanceof Alarm) changesAt = Math.min(changesAt, link.dep.at);
		else because.push(describe(link.dep));
		const { label, content } = value;
		return {
			kind: value instanceof Derived ? "computed" : "observable",
			label,
			of: value.accessor,
			...content instanceof Failure ? { error: content.error } : { value: content },
			since: new Date(value.changedAt),
			...changesAt < 1e400 && { changesAt: new Date(changesAt) },
			because
		};
	}
	function ofOther(thing) {
		if (thing instanceof Happening) {
			const { kind, label, from } = thing;
			const next = thing.nextAt();
			return {
				kind,
				label,
				of: thing,
				...next !== void 0 && { changesAt: new Date(next) },
				because: from.map(describe)
			};
		}
		if (thing instanceof OwnReaction) {
			const { label, state, trigger } = thing;
			const runs = [...thing.runs];
			const waitingFor = runs.flatMap((run) => [...run.pauses]).map(({ what, endsAt }) => ({
				...what && { what: describe(what) },
				...endsAt !== void 0 && { endsAt: new Date(endsAt) }
			}));
			return {
				kind: "reaction",
				label,
				of: thing,
				state,
				...runs.length && {
					since: new Date(runs[0].startedAt),
					waitingFor
				},
				because: [describe(trigger)]
			};
		}
		throw new TypeError("Only an observable, a computed, an event or what whenever and once return can be explained.");
	}
}
// src/prelude.ts
var Signal = class {
	aborted = false;
	reason = void 0;
	#listeners = /* @__PURE__ */ new Set();
	addEventListener(type, listener) {
		if (type === "abort") this.#listeners.add(listener);
	}
	removeEventListener(_type, listener) {
		this.#listeners.delete(listener);
	}
	throwIfAborted() {
		if (this.aborted) throw this.reason;
	}
	/** Only for the controller. */
	end(reason) {
		this.aborted = true;
		this.reason = reason;
		for (const listener of [...this.#listeners]) listener({ type: "abort" });
		this.#listeners.clear();
	}
};
var Controller = class {
	signal = new Signal();
	abort(reason = Object.assign(/* @__PURE__ */ new Error("This was cancelled."), { name: "AbortError" })) {
		if (!this.signal.aborted) this.signal.end(reason);
	}
};
/** What `setTimeout` still has to do. */
const timers = /* @__PURE__ */ new Map();
let last = 0;
/** It's time for something that `setTimeout` was asked for. */
function wake(id) {
	const work = timers.get(id);
	timers.delete(id);
	work?.();
}
const global = globalThis;
global["AbortSignal"] ??= Signal;
global["AbortController"] ??= Controller;
global["queueMicrotask"] ??= (work) => void Promise.resolve().then(work);
global["setTimeout"] ??= (work, time = 0, ...given) => {
	timers.set(++last, () => work(...given));
	host().wait(last, Math.max(0, Number(time) || 0));
	return last;
};
global["clearTimeout"] ??= (id) => {
	if (id !== void 0 && timers.delete(id)) host().unwait(id);
};
// src/engine.ts
/** Has to be called once, before any file starts. */
function connect(around) {
	connect$1(around);
	remember({
		truthOf: (trigger, action) => currentFile()?.truthOf(`${textOf(trigger)} => ${textOf(action)}`),
		pastOf: (trigger, action) => currentFile()?.pastOf(`${trigger.label} => ${textOf(action)}`)
	});
	const from = /* @__PURE__ */ new WeakMap();
	onActivity(({ what, reaction, run, error }) => {
		if (what === "created") {
			const file = currentFile();
			if (!file) return;
			from.set(reaction, file);
			return file.follow(reaction, fileAt((/* @__PURE__ */ new Error()).stack));
		}
		const file = from.get(reaction);
		const rule = file?.ruleOf(reaction);
		if (!rule) return;
		if (what === "started") {
			rule.times++;
			rule.startedAt = Date.now();
			rule.problem = void 0;
			if (run) file.runs.set(run, rule);
		} else if (what !== "skipped") {
			rule.endedAt = Date.now();
			if (error !== void 0 && what === "failed") rule.problem = String(error?.message ?? error);
		}
	});
	onError((error) => {
		const place = fileAt(error?.stack);
		host().log(currentFile()?.name ?? place?.slice(6).replace(/:\d+:\d+$/, ""), "error", inWords(error));
	});
	const log = (...words) => host().log(currentFile()?.name, "info", words.map(inWords).join(" "));
	Object.assign(globalThis, { console: {
		log,
		info: log,
		debug: log,
		warn: log,
		error: log
	} });
}
/** The code of a function. An observable has none that says anything. */
const textOf = (it) => NODE in it ? `value ${it[NODE].label ?? ""}` : Function.prototype.toString.call(it);
/** An error with where it comes from, and anything else in the way that people read it. */
function inWords(value) {
	if (value instanceof Error) {
		const cause = value.cause === void 0 ? "" : `\nBecause: ${inWords(value.cause)}`;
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
function startFile(name, version, saved, evaluate) {
	new File(name, version, saved).start(evaluate);
}
function stopFile(name) {
	for (const file of [...files()]) if (file.name === name) file.stop();
}
/** Those that use others end before these do. */
function stopFiles() {
	for (const file of [...files()].reverse()) file.stop();
}
/** Everything that a file is doing right now, and why. */
function overview() {
	return [...files()].map((file) => ({
		file: file.name,
		rules: file.rules().map(ruleNow)
	}));
}
function ruleNow({ reaction, at, times, startedAt, endedAt, problem }) {
	const all = {
		...at && { at },
		times,
		...startedAt && { startedAt },
		...endedAt && { endedAt },
		...problem && { problem }
	};
	if (reaction instanceof OwnKeep) {
		const { label, state, wanted, claim } = reaction;
		const { value, unit, problem, because = [], since } = reasonOf(explain(wanted));
		const target = reasonOf(explain(state));
		const [next] = accessor(wanted, readable).ahead("24 h").ifUnknown([]);
		return {
			...all,
			kind: "keep",
			...next?.value !== void 0 && { next: {
				at: next.at,
				value: plain(next.value),
				...unitOf(next.value) && { unit: unitOf(next.value) }
			} },
			...label && { label },
			...claim && { claim },
			state: "waiting",
			because,
			keeps: {
				kind: target.kind,
				...target.label && { label: target.label },
				...target.row && {
					row: target.row,
					state: target.state
				},
				...value !== void 0 && { value },
				...unit && { unit },
				...problem && { problem },
				...since && { since }
			}
		};
	}
	const { label, state, because } = explain(reaction);
	const kind = reaction.isOnce ? "once" : "whenever";
	return {
		...all,
		kind,
		...label && { label },
		state: state === "running" ? "running" : "waiting",
		because: because.map(reasonOf)
	};
}
function reasonOf({ kind, label, of, value, error, since, changesAt, because }) {
	const known = value !== void 0 && typeof value !== "symbol" ? plain(value) : void 0;
	const unit = unitOf(value);
	const device = typeof of === "function" ? rowOf(of) : void 0;
	const causes = because.filter((one) => one.of !== place);
	return {
		kind,
		...label && { label },
		...device,
		...known !== void 0 && known !== null && { value: known },
		...unit && { unit },
		...error !== void 0 && { problem: String(error?.message ?? error) },
		...since && { since: since.getTime() },
		...changesAt && { changesAt: changesAt.getTime() },
		...causes.length && { because: causes.map(reasonOf) }
	};
}
// src/others.ts
const valueOf = (it) => {
	const value = pack(it);
	return value === void 0 ? {} : { value };
};
/** What a file gives under these names. From now on, the host hears of each change. Undefined if the file doesn't run. */
function lend(name, names) {
	const file = [...files()].find((file) => file.name === name);
	if (!file) return void 0;
	const all = {};
	for (const name of names) {
		const it = file.exports[name];
		if (it instanceof Device) {
			const device = idOf(it);
			if (device) all[name] = { device };
		} else if (isValue(it)) {
			file.lend(name, it[NODE], (value) => host().lend(file.name, name, valueOf(value)));
			const { label } = it[NODE];
			const { modes } = it;
			all[name] = {
				...valueOf(now(it)),
				...label && { label },
				...offeredAs(it),
				...modes && { modes }
			};
		}
	}
	return all;
}
const given = /* @__PURE__ */ new Map();
const tellers = /* @__PURE__ */ new Map();
/** What a file of an engine elsewhere gives to the files here. Comes again when that file has started again. */
function borrow(file, all) {
	given.set(file, all);
	for (const [name, lent] of Object.entries(all)) if (!("device" in lent)) lentNow(file, name, lent);
}
/** One of its values is another one now. */
function lentNow(file, name, value) {
	tellers.get(`${file}/${name}`)?.(value);
}
/** What a file here gets when it imports this. */
function borrowed(file, name) {
	const lent = given.get(file)?.[name];
	if (!lent) return void 0;
	if ("device" in lent) return deviceWith(lent.device);
	const { label, row, state: part, modes } = lent;
	let state;
	let tell;
	if (row && part) {
		({state, tell} = realState(row, part, label ?? name, orderOf(modes)));
		belongsTo(state, row, part);
	} else {
		const source = new Source(unknown, label);
		state = accessor(source, readable);
		tell = (value) => source.set(value);
	}
	if (modes) Object.assign(state, { modes });
	const hear = ({ value }) => tell(value === void 0 ? unknown : unpack(value));
	hear(lent);
	tellers.set(`${file}/${name}`, hear);
	return state;
}
// src/inside.ts
const TELLS = [
	"order",
	"claim",
	"letGo",
	"comes",
	"publish",
	"withdraw",
	"lend",
	"due",
	"save",
	"tell",
	"step",
	"tested",
	"log",
	"wait",
	"unwait",
	"offset",
	"all",
	"recall"
];
/** `undefined` and `null` are not the same to a claim, and JSON has only one of them. */
const UNKNOWN = { unknown: true };
/**
* For a program in another language: all that goes out goes through one function, as JSON. Rules only work out what they will
* want if `looksAhead`.
*/
function connectTo(call, looksAhead) {
	const tells = TELLS.filter((what) => what !== "comes" || looksAhead);
	connect(Object.fromEntries(tells.map((what) => [what, (...given) => {
		const answer = call(what, JSON.stringify(what === "claim" && given[2] === void 0 ? [...given.slice(0, 2), UNKNOWN] : given));
		return answer === void 0 ? void 0 : JSON.parse(answer);
	}])));
}
/** What that program can ask for. */
const does = {
	act: (row, command) => act(row, command),
	answered: (order, problem) => answered(order, problem ?? void 0),
	arrange,
	borrow,
	calledInCode,
	describeDevices,
	gone,
	happened,
	hear,
	learned,
	lend,
	lentNow,
	namesFor,
	overview,
	recalled,
	stepped,
	stopFiles,
	testsOf,
	tryTest,
	wake,
	electricity: setElectricity,
	weather: setWeather,
	place: (to) => place.set(to ?? void 0)
};
/** All that comes in comes through here, as JSON. */
function take(what, given) {
	return JSON.stringify(does[what](...JSON.parse(given))) ?? "null";
}
export { RULES, Wait, act, answered, arrange, borrow, borrowed, calledInCode, connect, connectTo, describeDevices, deviceAs, floorAs, gone, happened, hear, implement, learned, lend, lentNow, namesFor, overview, place, recalled, roomAs, setElectricity, setWeather, startFile, stepped, stopFile, take, testsOf, tryTest, wake };
