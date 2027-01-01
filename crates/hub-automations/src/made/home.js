import { $t as Timer, A as Vacuum, B as publishValue, Bt as accessor, C as RainSensor, Ct as watts, D as Switch, Dt as time, E as SmokeAlarm, Et as sun, Ft as Run, Ht as computed, I as once, It as Wait, Jt as becameTrue, Kt as OwnEvent, L as whenever, Lt as currentRun, M as WaterSensor, N as WhiteLight, O as TemperatureSensor, P as YesNoSensor, Pt as DISPOSE, Rt as scope, S as PowerMeter, T as Sensor, U as devices, Ut as observable$1, Vt as clock, Wt as readable, Xt as every, Y as keep, Yt as event, Zt as listen, _ as Lock, _t as kelvin, a as Button, an as UnknownValueError, at as Energy, b as MultiMode, bn as isCancelled, bt as lux, c as Cover, cn as batch, ct as Percent, d as Fan, dn as isWatched, dt as TemperatureDifference, en as milliseconds, et as currentFile, f as Gate, fn as look, ft as celsius, g as LightSensor, gn as untracked, gt as fahrenheit, h as Light, hn as unknown, ht as degreesFahrenheit, i as Blind, in as Source, it as Color, j as Valve, k as Thermostat, kt as host, l as Device, ln as depends, lt as Power, m as HumiditySensor, mn as settle, mt as degrees, n as Appliance, nn as Failure, o as ColorLight, ot as Illuminance, p as Heater, pn as refuseInComputed, pt as color, qt as anyOf, r as BatteryPowered, rn as NODE, rt as register, s as ContactSensor, sn as Watcher, st as LightTemperature, t as AdjustableBlind, u as DimmableLight, un as enqueue, ut as Temperature, v as MediaPlayer, vn as freeze, vt as kilowattHours, w as Scene, wt as at, x as Plug, xn as report, xt as percent, y as MotionSensor, yn as same, yt as kilowatts, zt as within } from "./shared.js";
// ../observable/src/collections.ts
const MISSING = Symbol("missing");
/** Knows who depends on which key of a map or set. A key takes up space here only while something depends on it. */
var Dependents = class {
	changed;
	/** Changes when a key is added or deleted. */
	#keys;
	/** Changes with everything. */
	#all;
	#each = /* @__PURE__ */ new Map();
	#label;
	constructor(label) {
		this.#label = label;
		this.#keys = new Source(0, label);
		this.#all = new Source(0, label);
		this.changed = new OwnEvent(label);
	}
	onKey(key, content) {
		if (!depends()) return;
		if (!isWatched()) return void look(this.#all);
		let source = this.#each.get(key);
		if (!source) {
			source = new Source(content, this.#label && `${this.#label}: ${String(key)}`);
			source.unwatched = () => void this.#each.delete(key);
			this.#each.set(key, source);
		}
		look(source);
	}
	onKeys() {
		look(this.#keys);
	}
	onAll() {
		look(this.#all);
	}
	tell(key, content, isOther) {
		batch(() => {
			this.#each.get(key)?.set(content);
			if (isOther) count(this.#keys);
			count(this.#all);
			this.changed.fire(key);
		});
	}
};
const count = (source) => source.set(source.latest + 1);
/**
* A `Map` that computeds can depend on. Reading a key depends on this key alone, so a change to another one costs nothing:
*
*     const prices = observableMap([["milk", 20]]);
*     const milk = computed(() => prices.get("milk"));
*/
var ObservableMap = class extends Map {
	#dependents;
	constructor(entries = [], options = {}) {
		super();
		this.#dependents = new Dependents(options.label);
		for (const [key, value] of entries) super.set(key, freeze(value));
	}
	/** Happens for each key that was added, deleted or has a new value. It comes with the key. */
	get changed() {
		return this.#dependents.changed;
	}
	get size() {
		this.#dependents?.onKeys();
		return super.size;
	}
	get(key) {
		const value = super.get(key);
		this.#dependents.onKey(key, value === void 0 && !super.has(key) ? MISSING : value);
		return value;
	}
	has(key) {
		this.get(key);
		return super.has(key);
	}
	set(key, value) {
		refuseInComputed("set");
		const isNew = !super.has(key);
		if (isNew || !same(super.get(key), value)) {
			super.set(key, freeze(value));
			this.#dependents.tell(key, value, isNew);
		}
		return this;
	}
	delete(key) {
		refuseInComputed("delete");
		const wasThere = super.delete(key);
		if (wasThere) this.#dependents.tell(key, MISSING, true);
		return wasThere;
	}
	clear() {
		batch(() => {
			for (const key of [...super.keys()]) this.delete(key);
		});
	}
	keys() {
		this.#dependents.onKeys();
		return super.keys();
	}
	values() {
		this.#dependents.onAll();
		return super.values();
	}
	entries() {
		this.#dependents.onAll();
		return super.entries();
	}
	[Symbol.iterator]() {
		return this.entries();
	}
	forEach(work, self) {
		this.#dependents.onAll();
		super.forEach(work, self);
	}
};
/** A `Set` that computeds can depend on. `has` depends on this one value alone. */
var ObservableSet = class extends Set {
	#dependents;
	constructor(values = [], options = {}) {
		super();
		this.#dependents = new Dependents(options.label);
		for (const value of values) super.add(value);
	}
	/** Happens for each value that was added or deleted, and comes with it. */
	get changed() {
		return this.#dependents.changed;
	}
	get size() {
		this.#dependents?.onKeys();
		return super.size;
	}
	has(value) {
		const isThere = super.has(value);
		this.#dependents.onKey(value, isThere);
		return isThere;
	}
	add(value) {
		refuseInComputed("add");
		if (!super.has(value)) {
			super.add(value);
			this.#dependents.tell(value, true, true);
		}
		return this;
	}
	delete(value) {
		refuseInComputed("delete");
		const wasThere = super.delete(value);
		if (wasThere) this.#dependents.tell(value, false, true);
		return wasThere;
	}
	clear() {
		batch(() => {
			for (const value of [...super.values()]) this.delete(value);
		});
	}
	keys() {
		return this.values();
	}
	values() {
		this.#dependents.onKeys();
		return super.values();
	}
	entries() {
		this.#dependents.onKeys();
		return super.entries();
	}
	[Symbol.iterator]() {
		return this.values();
	}
	forEach(work, self) {
		this.#dependents.onKeys();
		super.forEach(work, self);
	}
};
for (const name of [
	"union",
	"intersection",
	"difference",
	"symmetricDifference",
	"isSubsetOf",
	"isSupersetOf",
	"isDisjointFrom"
]) {
	const method = Set.prototype[name];
	if (!method) continue;
	Object.defineProperty(ObservableSet.prototype, name, {
		configurable: true,
		writable: true,
		value(...given) {
			this.size;
			return method.apply(this, given);
		}
	});
}
function observableMap(entries, options) {
	return new ObservableMap(entries, options);
}
function observableSet(values, options) {
	return new ObservableSet(values, options);
}
// ../observable/src/loaded.ts
const LOADER = Symbol("loader");
var Loader = class {
	value;
	isLoading = observable$1(false);
	#work;
	#watcher = new Watcher(() => this.reload());
	#signal;
	#outer = currentRun();
	#onAbort = () => this.cancel();
	/** The latest one, also after it has ended, because what it has started ends with the next one. */
	#run = void 0;
	#isPlanned = false;
	#isOver = false;
	constructor(work, { label, signal }) {
		this.value = new Source(unknown, label);
		this.#work = work;
		this.#signal = signal;
		if (signal?.aborted || this.#outer?.isCancelled) {
			this.#isOver = true;
			return;
		}
		signal?.addEventListener("abort", this.#onAbort);
		this.#outer?.add(this);
		this.reload();
	}
	reload() {
		if (this.#isOver || this.#isPlanned) return;
		this.#isPlanned = true;
		enqueue(() => {
			this.#isPlanned = false;
			if (!this.#isOver) this.#load();
		});
		settle();
	}
	hold() {}
	letGo() {}
	keeps(run) {
		return run === this.#run && !this.#isOver;
	}
	cancel() {
		if (this.#isOver) return;
		this.#isOver = true;
		this.#watcher.stop();
		this.#signal?.removeEventListener("abort", this.#onAbort);
		this.#outer?.remove(this);
		this.#run?.cancel();
		this.isLoading.set(false);
	}
	#load() {
		this.#run?.cancel();
		const run = this.#run = new Run(this, this.#outer);
		this.isLoading.set(true);
		const end = (content, error) => {
			run.end(this.value.label ? `“${this.value.label}”` : "what loads a value", void 0, true);
			if (!this.keeps(run)) return error === void 0 || isCancelled(error) ? void 0 : report(error);
			batch(() => {
				this.value.set(content);
				this.isLoading.set(false);
			});
		};
		const fail = (error) => end(error instanceof UnknownValueError ? unknown : new Failure(error), error);
		let result;
		try {
			result = this.#watcher.track(() => within(run, () => this.#work(run)));
		} catch (error) {
			return fail(error);
		}
		Promise.resolve(result).then((content) => end(content), fail);
	}
};
const loadable = {
	__proto__: readable,
	get isLoading() {
		return this[LOADER].isLoading;
	},
	reload() {
		this[LOADER].reload();
	},
	cancel() {
		this[LOADER].cancel();
	},
	[DISPOSE]() {
		this[LOADER].cancel();
	}
};
/**
* Makes a value that takes time to get, such as an answer from the internet:
*
*     const weather = loaded(async ({ signal }) => {
*       const answer = await fetch(`/weather/${city()}`, { signal });
*       return answer.json();
*     });
*
* It loads again whenever something changes that the function reads before its first `await`, here `city`, and cancels what
* it was loading before. Until the new value is there, it keeps the old one.
*/
function loaded(work, options = {}) {
	refuseInComputed("loaded");
	const loader = new Loader(work, options);
	const value = accessor(loader.value, loadable);
	value[LOADER] = loader;
	return value;
}
// ../observable/src/waits.ts
function wait(name, signal, pause, begin) {
	refuseInComputed(name);
	const run = currentRun();
	return new Wait((resolve, reject) => {
		const parts = [];
		let isOver = false;
		const stop = () => {
			isOver = true;
			for (const part of parts) part.stop();
		};
		const cancel = (reason) => {
			if (isOver) return;
			stop();
			reject(reason);
		};
		if (signal?.aborted) return cancel(signal.reason);
		const owed = run?.takeOwed();
		if (owed) return cancel(owed);
		try {
			begin((value) => {
				if (isOver) return;
				stop();
				resolve(value);
			}, parts);
		} catch (error) {
			return cancel(error);
		}
		if (isOver) return stop();
		if (run) {
			run.addWait(cancel, pause);
			parts.push({ stop: () => run.removeWait(cancel) });
		}
		if (signal) {
			const abort = () => cancel(signal.reason);
			signal.addEventListener("abort", abort);
			parts.push({ stop: () => signal.removeEventListener("abort", abort) });
		}
	}).belongsTo(run);
}
function untilAsync(what, { signal, maxWait, stopWhen } = {}) {
	const ms = maxWait && milliseconds(maxWait);
	return wait("untilAsync", signal, ms === void 0 ? { what } : {
		what,
		endsAt: Date.now() + ms
	}, (done, parts) => {
		parts.push(listen(what, { hear: (payload) => done(payload.length ? payload[0] : true) }));
		if (stopWhen) parts.push(listen(stopWhen, { hear: () => done(false) }));
		if (ms !== void 0) parts.push(new Timer(ms, () => done(false)));
	});
}
/** Waits this long: `await delayAsync("5 min")`. */
function delayAsync(time, { signal } = {}) {
	const ms = milliseconds(time);
	return wait("delayAsync", signal, { endsAt: Date.now() + ms }, (done, parts) => parts.push(new Timer(ms, done)));
}
// src/own.ts
/** A value that people see and set, once its file exports it. */
var Own = class {
	file = currentFile();
	ownKey = void 0;
	#value;
	#options;
	#stop;
	constructor(value, options) {
		this.#value = value;
		this.#options = options;
	}
	moveIn(key) {
		if (this.file) this.#stop = publishValue(this.file.name, key, this.#value, this.#options);
	}
	parts() {
		return [["", this.#value]];
	}
	leave() {
		this.#stop?.();
	}
};
function observable(...given) {
	return make(given.length ? given[0] : unknown, given[1]);
}
function make(first, options, choices) {
	const value = observable$1(first, options);
	const own = value;
	Object.assign(value, {
		expected: () => value(),
		setAsync: async (next) => value.set(next)
	});
	const fits = (next) => !choices || choices.includes(next);
	currentFile()?.keep({
		node: own[NODE],
		set: (next) => value.set(next),
		fits
	});
	register(own, new Own(own, choices));
	return own;
}
const modes = /* @__PURE__ */ new WeakSet();
var OwnMode = class {
	static [Symbol.hasInstance](it) {
		return typeof it === "function" && modes.has(it);
	}
	constructor(name, all) {
		if (!all.length) throw new TypeError(`The mode “${name}” needs something to choose from.`);
		const value = make(all[0], { label: name }, all);
		const set = value.set;
		Object.assign(value, {
			modes: Object.freeze([...all]),
			set(next) {
				if (!all.includes(next)) throw new RangeError(`“${next}” isn't a mode of “${name}”. There are: ${all.join(", ")}.`);
				set.call(value, next);
			}
		});
		modes.add(value);
		return value;
	}
};
/**
* Makes a mode that people choose in the app. It begins with the first one:
*
*     export const houseMode = new Mode("House", ["Normal", "Vacation", "Guests"]);
*/
const Mode = OwnMode;
// src/people.ts
/** Sends a message to somebody at home, or to everyone: `tell("everyone", "The washing is done")`. */
function tell(whom, words) {
	refuseInComputed("tell");
	host().tell(currentFile()?.name ?? "", whom, words);
}
export { AdjustableBlind, Appliance, BatteryPowered, Blind, Button, Color, ColorLight, ContactSensor, Cover, Device, DimmableLight, Energy, Fan, Gate, Heater, HumiditySensor, Illuminance, Light, LightSensor, LightTemperature, Lock, MediaPlayer, Mode, MotionSensor, MultiMode, Percent, Plug, Power, PowerMeter, RainSensor, Scene, Sensor, SmokeAlarm, Switch, Temperature, TemperatureDifference, TemperatureSensor, Thermostat, Vacuum, Valve, WaterSensor, WhiteLight, YesNoSensor, anyOf, at, batch, becameTrue, celsius, clock, color, computed, degrees, degreesFahrenheit, delayAsync, devices, event, every, fahrenheit, isCancelled, keep, kelvin, kilowattHours, kilowatts, loaded, lux, observable, observableMap, observableSet, once, percent, scope, sun, tell, time, unknown, untilAsync, untracked, watts, whenever };
