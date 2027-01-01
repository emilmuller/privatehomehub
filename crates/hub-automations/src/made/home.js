import { A as Scene, An as enqueue, At as celsius, B as YesNoSensor, Bn as isCancelled, Bt as percent, C as Lock, Cn as NODE, Ct as Energy, D as Plug, Dn as Watcher, Dt as Power, E as MultiMode, Et as Percent, F as Thermostat, Fn as unknown, Ft as kelvin, H as once, I as Vacuum, In as untracked, It as kilowattHours, Kt as sun, L as Valve, Lt as kilowatts, M as SmokeAlarm, Mn as look, Mt as degrees, N as Switch, Nn as refuseInComputed, Nt as degreesFahrenheit, O as PowerMeter, On as batch, Ot as Temperature, P as TemperatureSensor, Pn as settle, Pt as fahrenheit, R as WaterSensor, Rn as freeze, Rt as lux, S as LightSensor, Sn as Failure, St as Color, T as MotionSensor, Tn as UnknownValueError, Tt as LightTemperature, U as whenever, Ut as watts, V as implement, Vn as report, Wt as at, Y as publishValue, Yt as host, _ as Fan, _n as listen, an as within, b as HumiditySensor, bn as milliseconds, c as Appliance, cn as computed, d as Button, en as DISPOSE, et as devices, f as ColorLight, fn as OwnEvent, g as DimmableLight, gn as every, h as Device, hn as event, i as test, in as scope, j as Sensor, jn as isWatched, jt as color, k as RainSensor, kn as depends, kt as TemperatureDifference, l as BatteryPowered, ln as observable$1, m as Cover, mn as becameTrue, n as noteMessage, nn as Wait, on as accessor, p as ContactSensor, pn as anyOf, qt as time, rn as currentRun, s as AdjustableBlind, sn as clock, t as expect, tn as Run, u as Blind, un as readable, ut as keep, v as Gate, vt as currentFile, w as MediaPlayer, wn as Source, wt as Illuminance, x as Light, xt as register, y as Heater, yn as Timer, z as WhiteLight, zn as same } from "./shared.js";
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
	noteMessage(whom, words);
	host().tell(currentFile()?.name ?? "", whom, words);
}
// src/room.ts
/** So far it may be from the target before something goes on or off, in °C. Otherwise it would do so every minute. */
const BAND = .3;
/** With so much missing, one heater isn't enough, if that lasts. */
const TOO_FAR = 1;
const MINUTES_TO_HELP = 30;
/** Nobody wants a room to be colder or warmer, and a mistake must not heat it to 60°. */
const LIMITS = [celsius(5), celsius(30)];
/** Modes in which a heat pump doesn't do it. */
const CANNOT = {
	heat: [
		"off",
		"cool",
		"dry",
		"fan",
		"fan_only"
	],
	cool: [
		"off",
		"heat",
		"dry",
		"fan",
		"fan_only"
	]
};
/**
* Keeps one temperature in a room. People set it in the app, like at a thermostat:
*
*     import { bedroom } from "rooms";
*     export const temperature = new RoomThermostat(bedroom, { sensors: [bedroomSensor], heatWith: [heatPump, bedroomHeater] });
*
* It's in that room in the app, and has its name. Without rooms, give it a name instead.
* A heat pump that several rooms share belongs to only one of them. If no sensor answers for 15 minutes, switches go off.
*/
var RoomThermostat = class extends Thermostat {
	targetTemperature;
	/** "heat" or "cool", if there is something for it, and "off". */
	mode;
	temperature;
	isHeating;
	isCooling;
	/** The names of those that heat right now. */
	heatingWith;
	/** The names of those that cool right now. */
	coolingWith;
	limits = LIMITS;
	constructor(room, { sensors = [], heatWith = [], coolWith = [], target = celsius(20) }) {
		const name = typeof room === "string" ? room : room.name;
		super(name, typeof room === "string" ? void 0 : room);
		if (typeof room !== "string") Object.defineProperty(this, "name", {
			get: () => room.name,
			enumerable: true
		});
		this.targetTemperature = observable(target);
		const devices = [.../* @__PURE__ */ new Set([...heatWith, ...coolWith])];
		const measured = [...sensors, ...sensors.length ? [] : devices.filter((device) => device instanceof Thermostat)];
		if (!devices.length) throw new TypeError(`“${name}” needs something in heatWith or coolWith.`);
		if (!measured.length) throw new TypeError(`“${name}” needs a sensor for the temperature.`);
		const works = [["heat", heatWith], ["cool", coolWith]].filter(([, devices]) => devices.length).map(([work]) => work);
		this.mode = new Mode("Mode", [
			works[0],
			...works.slice(1),
			"off"
		]);
		this.temperature = computed(() => average(measured));
		const at = (work, devices) => computed(() => this.mode() === work ? devices.filter((device) => does(device, work).ifUnknown(false)).map((device) => device.name) : []);
		[this.heatingWith, this.coolingWith] = [at("heat", heatWith), at("cool", coolWith)];
		[this.isHeating, this.isCooling] = [computed(() => this.heatingWith().length > 0), computed(() => this.coolingWith().length > 0)];
		const wanted = computed(() => {
			const wanted = this.targetTemperature();
			return wanted < LIMITS[0] ? LIMITS[0] : wanted > LIMITS[1] ? LIMITS[1] : wanted;
		});
		const efforts = {
			heat: new Effort("heat", heatWith, this.temperature, wanted),
			cool: new Effort("cool", coolWith, this.temperature, wanted)
		};
		/** What the room wants right now from those that can do it. */
		const effortOf = (device) => {
			const mode = this.mode();
			return mode !== "off" && efforts[mode].devices.includes(device) ? efforts[mode] : void 0;
		};
		for (const device of devices) if (device instanceof Thermostat) {
			this.keep(device.targetTemperature, () => {
				const effort = effortOf(device);
				if (!effort) return device instanceof MultiMode ? void 0 : LIMITS[0];
				return effort.targetOf(device);
			});
			if (device instanceof MultiMode) this.#follow(device, effortOf);
		} else this.keep(device.isOn, () => effortOf(device)?.needs(device) ?? false, { failSafe: "off" });
	}
	/** Changes its mode together with the one of the room. Which mode it has in between is up to people. */
	#follow(device, effortOf) {
		this.whenever(this.mode.changed, () => {
			const work = effortOf(device)?.work;
			if (!work) device.mode.set("off");
			else if (CANNOT[work].includes(device.mode.ifUnknown(""))) device.mode.set(work);
		});
	}
};
implement(RoomThermostat, () => [MultiMode]);
function average(all) {
	const known = all.map((one) => one.temperature.ifUnknown(void 0)).filter((one) => one !== void 0);
	if (!known.length) return all[0].temperature();
	return celsius(known.reduce((sum, one) => sum + one.celsius, 0) / known.length);
}
/** How a room gets warmer, or colder. */
var Effort = class {
	work;
	devices;
	#target;
	#wants;
	#needed;
	constructor(work, devices, now, target) {
		[this.work, this.devices, this.#target] = [
			work,
			devices,
			target
		];
		const missing = computed(() => Math.round((target().celsius - now().celsius) * (work === "heat" ? 100 : -100)) / 100);
		let wanted = false;
		this.#wants = computed(() => wanted = missing() > BAND || wanted && missing() > -.3);
		const isTooFar = computed(() => missing() > TOO_FAR);
		this.#needed = devices.map((_, index) => {
			const before = devices.slice(0, index);
			const hasWaited = isTooFar.hasBeenTrueFor(`${Math.max(1, index) * MINUTES_TO_HELP} min`);
			let helped = false;
			return computed(() => {
				const [has, wants] = [hasWaited(), this.#wants()];
				helped = has || helped && wants;
				return helped || !before.some((device) => can(device, work));
			});
		});
	}
	#isNeeded(device) {
		return this.#needed[this.devices.indexOf(device)];
	}
	/** Whether something that only goes on and off has to be on. */
	needs(device) {
		const [wants, isNeeded] = [this.#wants(), this.#isNeeded(device)()];
		return wants && isNeeded;
	}
	/** What a thermostat is set to. One that isn't needed yet waits a bit further away. */
	targetOf(device) {
		if (this.#isNeeded(device).ifUnknown(false)) return this.#target();
		return this.work === "heat" ? this.#target().minus(degrees(TOO_FAR)) : this.#target().plus(degrees(TOO_FAR));
	}
};
/** Whether a device does this right now. */
function does(device, work) {
	if (!(device instanceof Thermostat)) return device.isOn;
	return work === "heat" ? device.isHeating : device.isCooling ?? NEVER;
}
const NEVER = computed(() => false);
function can(device, work) {
	if (!device.isReachable()) return false;
	return !(device instanceof MultiMode) || !CANNOT[work].includes(device.mode.ifUnknown(""));
}
export { AdjustableBlind, Appliance, BatteryPowered, Blind, Button, Color, ColorLight, ContactSensor, Cover, Device, DimmableLight, Energy, Fan, Gate, Heater, HumiditySensor, Illuminance, Light, LightSensor, LightTemperature, Lock, MediaPlayer, Mode, MotionSensor, MultiMode, Percent, Plug, Power, PowerMeter, RainSensor, RoomThermostat, Scene, Sensor, SmokeAlarm, Switch, Temperature, TemperatureDifference, TemperatureSensor, Thermostat, Vacuum, Valve, WaterSensor, WhiteLight, YesNoSensor, anyOf, at, batch, becameTrue, celsius, clock, color, computed, degrees, degreesFahrenheit, delayAsync, devices, event, every, expect, fahrenheit, isCancelled, keep, kelvin, kilowattHours, kilowatts, loaded, lux, observable, observableMap, observableSet, once, percent, scope, sun, tell, test, time, unknown, untilAsync, untracked, watts, whenever };
