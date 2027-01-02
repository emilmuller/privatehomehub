// node_modules/alien-signals/esm/system.mjs
function createReactiveSystem({ update, notify, unwatched }) {
	return {
		link,
		unlink,
		propagate,
		checkDirty,
		shallowPropagate
	};
	function link(dep, sub, version) {
		const prevDep = sub.depsTail;
		if (prevDep !== void 0 && prevDep.dep === dep) return;
		const nextDep = prevDep !== void 0 ? prevDep.nextDep : sub.deps;
		if (nextDep !== void 0 && nextDep.dep === dep) {
			nextDep.version = version;
			sub.depsTail = nextDep;
			return;
		}
		const prevSub = dep.subsTail;
		if (prevSub !== void 0 && prevSub.version === version && prevSub.sub === sub) return;
		const newLink = sub.depsTail = dep.subsTail = {
			version,
			dep,
			sub,
			prevDep,
			nextDep,
			prevSub,
			nextSub: void 0
		};
		if (nextDep !== void 0) nextDep.prevDep = newLink;
		if (prevDep !== void 0) prevDep.nextDep = newLink;
		else sub.deps = newLink;
		if (prevSub !== void 0) prevSub.nextSub = newLink;
		else dep.subs = newLink;
	}
	function unlink(link, sub = link.sub) {
		const { dep, prevDep, nextDep, nextSub, prevSub } = link;
		if (nextDep !== void 0) nextDep.prevDep = prevDep;
		else sub.depsTail = prevDep;
		if (prevDep !== void 0) prevDep.nextDep = nextDep;
		else sub.deps = nextDep;
		if (nextSub !== void 0) nextSub.prevSub = prevSub;
		else dep.subsTail = prevSub;
		if (prevSub !== void 0) prevSub.nextSub = nextSub;
		else if ((dep.subs = nextSub) === void 0) unwatched(dep);
		return nextDep;
	}
	function propagate(link, innerWrite) {
		let next = link.nextSub;
		let stack;
		top: do {
			const sub = link.sub;
			let flags = sub.flags;
			if (!(flags & 60)) {
				sub.flags = flags | 32;
				if (innerWrite) sub.flags |= 8;
			} else if (!(flags & 12)) flags = 0;
			else if (!(flags & 4)) sub.flags = flags & -9 | 32;
			else if (!(flags & 48) && isValidLink(link, sub)) {
				sub.flags = flags | 40;
				flags &= 1;
			} else flags = 0;
			if (flags & 2) notify(sub);
			if (flags & 1) {
				const subSubs = sub.subs;
				if (subSubs !== void 0) {
					const nextSub = (link = subSubs).nextSub;
					if (nextSub !== void 0) {
						stack = {
							value: next,
							prev: stack
						};
						next = nextSub;
					}
					continue;
				}
			}
			if ((link = next) !== void 0) {
				next = link.nextSub;
				continue;
			}
			while (stack !== void 0) {
				link = stack.value;
				stack = stack.prev;
				if (link !== void 0) {
					next = link.nextSub;
					continue top;
				}
			}
			break;
		} while (true);
	}
	function checkDirty(link, sub) {
		let stack;
		let checkDepth = 0;
		let dirty = false;
		top: do {
			const dep = link.dep;
			const flags = dep.flags;
			if (sub.flags & 16) dirty = true;
			else if ((flags & 17) === 17) {
				const subs = dep.subs;
				if (update(dep)) {
					if (subs.nextSub !== void 0) shallowPropagate(subs);
					dirty = true;
				}
			} else if ((flags & 33) === 33) {
				stack = {
					value: link,
					prev: stack
				};
				link = dep.deps;
				sub = dep;
				++checkDepth;
				continue;
			}
			if (!dirty) {
				const nextDep = link.nextDep;
				if (nextDep !== void 0) {
					link = nextDep;
					continue;
				}
			}
			while (checkDepth--) {
				link = stack.value;
				stack = stack.prev;
				if (dirty) {
					const subs = sub.subs;
					if (update(sub)) {
						if (subs.nextSub !== void 0) shallowPropagate(subs);
						sub = link.sub;
						continue;
					}
					dirty = false;
				} else sub.flags &= -33;
				sub = link.sub;
				const nextDep = link.nextDep;
				if (nextDep !== void 0) {
					link = nextDep;
					continue top;
				}
			}
			return dirty && !!sub.flags;
		} while (true);
	}
	function shallowPropagate(link) {
		do {
			const sub = link.sub;
			const flags = sub.flags;
			if ((flags & 48) === 32) {
				sub.flags = flags | 16;
				if ((flags & 6) === 2) notify(sub);
			}
		} while ((link = link.nextSub) !== void 0);
	}
	function isValidLink(checkLink, sub) {
		let link = sub.depsTail;
		while (link !== void 0) {
			if (link === checkLink) return true;
			link = link.prevDep;
		}
		return false;
	}
}
// ../observable/src/errors.ts
/** Who wants to hear about errors that no code can catch. Without anybody, they go to the console. */
const onErrors = /* @__PURE__ */ new Set();
function report(error) {
	if (!onErrors.size) return console.error(error);
	for (const listener of [...onErrors]) try {
		listener(error);
	} catch (another) {
		console.error(another);
	}
}
/** What a wait throws after it was cancelled. It has the name that the browsers use, so all code recognizes it. */
var CancelledError = class extends Error {
	name = "AbortError";
	constructor() {
		super("This was cancelled.");
	}
};
/** Whether an error only says that something was cancelled. */
function isCancelled(error) {
	return error?.name === "AbortError";
}
// ../observable/src/same.ts
/** Deeper than this, two objects count as different. It also ends the comparison of objects that contain themselves. */
const DEEPEST$1 = 50;
const isPlain = (value) => {
	const prototype = Object.getPrototypeOf(value);
	return prototype === Object.prototype || prototype === null;
};
const isComparable = (value) => typeof value.equals === "function";
/**
* Whether two values say the same. Lists, plain objects and dates are compared by what is in them, and objects of a class by
* its method `equals`, if it has one.
*/
function same(one, other) {
	if (one === other) return true;
	if (typeof one !== "object" || typeof other !== "object") return one !== one && other !== other;
	return sameInside(one, other, 0);
}
function sameInside(one, other, depth) {
	if (Object.is(one, other)) return true;
	if (typeof one !== "object" || typeof other !== "object" || !one || !other || depth > DEEPEST$1) return false;
	if (Array.isArray(one)) return Array.isArray(other) && one.length === other.length && one.every((item, index) => sameInside(item, other[index], depth + 1));
	if (isComparable(one)) return one.constructor === other.constructor && one.equals(other);
	if (one instanceof Date) return other instanceof Date && one.getTime() === other.getTime();
	if (Array.isArray(other) || !isPlain(one) || !isPlain(other)) return false;
	const names = Object.keys(one);
	return names.length === Object.keys(other).length && names.every((name) => Object.hasOwn(other, name) && sameInside(one[name], other[name], depth + 1));
}
/**
* Makes lists and plain objects read-only. Changing one in place would go unnoticed, so it has to fail where it happens.
*/
function freeze(value) {
	if (typeof value === "object" && value !== null && !Object.isFrozen(value) && (Array.isArray(value) || isPlain(value))) {
		Object.freeze(value);
		for (const item of Object.values(value)) freeze(item);
	}
	return value;
}
// ../observable/src/graph.ts
const MUTABLE = 1;
const WATCHING = 2;
const RUNNING = 4;
const DIRTY = 16;
const PENDING = 32;
/** The content is unknown or a failure. */
const BAD = 64;
/** Something watches this computed, directly or through others. */
const HOT = 128;
/** A computed that nobody watches, so its flags don't say whether it is up to date. */
const COLD = 256;
/** It has read itself, so it doesn't know everything that it depends on. */
const LOOP = 512;
/** It depends on the time and nobody watches it, so the content only counts for the moment. */
const VOLATILE = 1024;
/** The value of an observable that has none yet, such as a sensor that hasn't reported. */
const unknown = Symbol("unknown");
var UnknownValueError = class extends Error {
	name = "UnknownValueError";
};
/** What a computed holds after its function threw. Whoever reads it gets the error. */
var Failure = class {
	error;
	constructor(error) {
		this.error = error;
	}
};
/** Thrown inside a computed, where nobody reads the text, so one is enough for all. */
const STILL_UNKNOWN = new UnknownValueError("A value that this depends on is still unknown.");
const NOTHING_YET = Symbol("nothing yet");
/** How many computeds can be worked out inside each other. Many more would fill the stack, which is small in some engines. */
const DEEPEST = 50;
/** After this many times of going deeper, it isn't a long chain but one without an end. */
const LONGEST$1 = 1e4;
const TOO_DEEP = /* @__PURE__ */ new Error("Too many values depend on each other.");
/** What couldn't be worked out, because it was too deep. */
let tooDeep;
let isUnrolling = false;
/** The computeds that are being worked out, each of them needed for the one before. */
const running$1 = [];
/** What each of them, and before that whoever is outside, has asked for last. */
const asked$2 = [];
/** What the values that are read now belong to: a computed that is worked out, or something that watches. */
let tracking;
/** When the latest of the values that `tracking` has read changed. */
let newest = 0;
let round$1 = 0;
/** Counts how often any source has changed. */
let version = 0;
/** The time of the last change. */
let changedLast = 0;
let batches = 0;
let isSettling = false;
let watchers = [];
let actions = [];
/** Counts the changes from outside, so that a reaction can tell how often it ran after the same one. */
let change = 0;
const { link, unlink, propagate, checkDirty, shallowPropagate } = createReactiveSystem({
	update: (node) => node.update(),
	notify(node) {
		node.flags &= -3;
		watchers.push(node);
	},
	unwatched(node) {
		letGo.push(node);
		if (letGo.length > 1) return;
		for (let index = 0; index < letGo.length; index++) letGo[index].unwatched();
		letGo.length = 0;
	}
});
const letGo = [];
/** Something with a value: a `Source`, which is set, or a `Derived`, which is worked out. */
var Value = class {
	flags;
	subs = void 0;
	subsTail = void 0;
	deps = void 0;
	depsTail = void 0;
	content;
	changedAt = 0;
	label;
	/** The function that people call for this. */
	accessor = void 0;
	constructor(flags, content, label) {
		this.flags = flags;
		this.content = content;
		this.label = label;
	}
	get isGood() {
		return !(this.flags & BAD);
	}
	/** Nobody watches this any more. */
	unwatched() {}
};
const goodOrBad = (content) => content === unknown || content instanceof Failure ? BAD : 0;
var Source = class extends Value {
	/** The content, also in the middle of a batch. */
	latest;
	#latestAt;
	constructor(content, label) {
		super(MUTABLE | goodOrBad(content), freeze(content), label);
		this.latest = content;
		this.changedAt = this.#latestAt = Date.now();
	}
	/** `at` is for a value that has been so for longer than this program knows it. */
	/** What somebody knows about later, such as a plan: gives back the content at the time of this look into the future. */
	ahead = void 0;
	set(content, at = Date.now()) {
		if (same(this.latest, content)) return;
		this.latest = freeze(content);
		this.#latestAt = changedLast = at;
		version++;
		if (this.subs) {
			this.flags |= DIRTY;
			propagate(this.subs, false);
			settle();
		} else this.update();
	}
	update() {
		this.flags = MUTABLE | goodOrBad(this.latest);
		if (same(this.content, this.latest)) return false;
		this.content = this.latest;
		this.changedAt = this.#latestAt;
		return true;
	}
};
/**
* A value that is worked out. It is hot while something watches it, directly or through others: only then the values that it
* reads know about it. Otherwise it holds on to nothing and nothing holds on to it, and it is worked out when somebody reads
* it, unless nothing has changed since the last time.
*/
var Derived = class extends Value {
	#work;
	/** Its function keeps something from one time to the next, so it must not run for a time that isn't there yet. */
	remembers;
	/** The `version` that the content belongs to while this isn't hot. */
	#version = -1;
	constructor(work, label, remembers = false) {
		super(257, NOTHING_YET, label);
		this.#work = work;
		this.remembers = remembers;
	}
	/** What the function gives back in a look into the future, where nothing of it is kept. */
	foresee() {
		if (running$1.includes(this)) throw new Error(`This depends on itself: ${[...running$1.slice(running$1.indexOf(this)), this].map(describe).join(" → ")}.`);
		if (running$1.length >= DEEPEST) throw TOO_DEEP;
		const depth = running$1.length;
		running$1[depth] = this;
		try {
			return usable(this.#work());
		} catch (error) {
			return error instanceof UnknownValueError ? unknown : new Failure(error);
		} finally {
			running$1.length = depth;
			asked$2.length = depth + 1;
		}
	}
	/** Brings this up to date where the flags of the algorithm alone don't say how. */
	prepare() {
		const { flags } = this;
		if (flags & RUNNING) this.#refuseCircle();
		if (flags & HOT || tracking && !(tracking.flags & COLD)) {
			this.flags = 145;
			refresh(this);
		} else if (this.#version !== version || flags & VOLATILE && !isUnrolling) this.update();
	}
	#refuseCircle() {
		running$1.at(-1).flags |= LOOP;
		const circle = [
			...running$1.slice(running$1.indexOf(this)),
			...wayTo(this, asked$2[running$1.length]),
			this
		];
		throw new Error(`This depends on itself: ${circle.map(describe).join(" → ")}.`);
	}
	update() {
		if (this.flags & RUNNING) this.#refuseCircle();
		if (running$1.length >= DEEPEST) {
			this.#putOff();
			tooDeep = this;
			throw TOO_DEEP;
		}
		const hasChanged = this.#workOut();
		if (!tooDeep) return hasChanged;
		if (running$1.length || isUnrolling) throw TOO_DEEP;
		return this.#unroll();
	}
	/** Runs the function. If something was too deep, there is no result, even if the function has caught the error. */
	#workOut() {
		const depth = running$1.length;
		const outer = tracking;
		const outerNewest = newest;
		const heat = this.flags & 384;
		let content = NOTHING_YET;
		let readNewest = 0;
		try {
			running$1[depth] = this;
			tracking = this;
			newest = 0;
			this.depsTail = void 0;
			this.flags = 21 | heat;
			this.#version = version;
			round$1++;
			content = usable(this.#work());
		} catch (error) {
			content = error instanceof UnknownValueError ? unknown : new Failure(error);
		} finally {
			readNewest = newest;
			newest = outerNewest;
			tracking = outer;
			running$1.length = depth;
			asked$2.length = depth + 1;
			this.flags = MUTABLE | heat | this.flags & 1536;
			if (content === NOTHING_YET || tooDeep) this.#putOff();
		}
		if (heat === HOT) forgetOld(this);
		if (tooDeep) return false;
		this.flags |= goodOrBad(content);
		return this.#keep(content, readNewest);
	}
	#keep(content, changedAt) {
		if (same(this.content, content) || isSameFailure(this.content, content)) return false;
		this.content = freeze(content);
		this.changedAt = changedAt;
		return true;
	}
	/** Has it worked out again the next time. */
	#putOff() {
		this.#version = -1;
		if (this.flags & HOT) this.flags |= DIRTY;
	}
	/**
	* Works out a long chain without filling the stack: starts with what was too deep and then goes back up. That is possible
	* because a computed changes nothing, so its function can be stopped and run again.
	*/
	#unroll() {
		const chain = [this];
		const inChain = new Set(chain);
		const watchers = [];
		isUnrolling = true;
		version++;
		try {
			for (;;) {
				const deeper = tooDeep;
				tooDeep = void 0;
				if (inChain.has(deeper) || chain.length > LONGEST$1) {
					this.flags = this.flags & 384 | 577;
					const problem = inChain.has(deeper) ? `This depends on itself: ${describe(deeper)} → … → ${describe(deeper)}.` : `What ${describe(this)} depends on never ends.`;
					return this.#keep(new Failure(new Error(problem)), changedLast);
				}
				chain.push(deeper);
				inChain.add(deeper);
				while (!tooDeep) {
					const next = chain.at(-1);
					if (next === this) {
						const hasChanged = this.#workOut();
						if (!tooDeep) return hasChanged;
						break;
					}
					const watcher = new Watcher$1();
					watchers.push(watcher);
					if (this.flags & COLD) watcher.flags |= COLD;
					try {
						watcher.track(() => bring(next));
					} catch (error) {
						if (error !== TOO_DEEP) throw error;
					}
					if (!tooDeep) inChain.delete(chain.pop());
				}
			}
		} finally {
			tooDeep = void 0;
			isUnrolling = false;
			for (const watcher of watchers) watcher.stop();
		}
	}
	unwatched() {
		this.flags = 257;
		this.#version = -1;
		this.depsTail = void 0;
		forgetOld(this);
	}
};
/**
* What values will be if nothing happens but that the time goes on. It reads them at one moment after the other, and each
* time it finds out which one is the next where something may be different.
*/
var Foresight = class {
	/** The moment that it looks at. */
	at;
	/** The next one that is worth a look. */
	#next = 1e400;
	#now = /* @__PURE__ */ new Map();
	/** What each value was at the last of the moments before that it was needed for. */
	#last = /* @__PURE__ */ new Map();
	#changedAt = /* @__PURE__ */ new Map();
	constructor(at) {
		this.at = at;
	}
	goOn() {
		for (const [value, content] of this.#now) this.#last.set(value, {
			content,
			at: this.at
		});
		[this.at, this.#next, this.#now] = [
			this.#next,
			1e400,
			/* @__PURE__ */ new Map()
		];
		return this.at;
	}
	last(value) {
		return this.#last.get(value);
	}
	/** Something may be different from this moment on, if it isn't over yet. Says whether it is. */
	comes(at) {
		if (at <= this.at) return true;
		this.#next = Math.min(this.#next, at);
		return false;
	}
	look(value) {
		if (this.#now.has(value)) return this.#now.get(value);
		const content = value instanceof Derived && !value.remembers ? value.foresee() : this.#really(value);
		this.#now.set(value, content);
		const last = this.#last.get(value);
		if (last && !same(last.content, content)) this.#changedAt.set(value, this.at);
		return content;
	}
	/** As it is now. Whoever looks into the future hears when that changes. */
	#really(value) {
		const content = lookReally(value);
		return value instanceof Source && value.ahead ? value.ahead(content, this) : content;
	}
	changedAt(value) {
		return this.#changedAt.get(value) ?? (lookReally(value), value.changedAt);
	}
};
let foresight;
function lookReally(value) {
	const outer = foresight;
	foresight = void 0;
	try {
		bring(value);
		return value.content;
	} finally {
		foresight = outer;
	}
}
/**
* Looks at a value at each moment until then where it may be different, but not at more than `most`, and not at any after
* `see` has said that it's enough. Gives back the first one after the beginning.
*/
function foresee(from, until, most, value, see) {
	const outer = foresight;
	const ahead = new Foresight(from);
	foresight = ahead;
	let first = 1e400;
	try {
		for (let count = 0; count < most && ahead.at <= until; count++) {
			const isEnough = see(ahead.look(value), ahead.at);
			const next = ahead.goOn();
			if (!count) first = next;
			if (isEnough) break;
		}
	} finally {
		foresight = outer;
	}
	return first;
}
/** This moment, or in a look into the future the one that it's about. */
const now$3 = () => foresight?.at ?? Date.now();
/** See `Foresight.comes`. Undefined if this isn't a look into the future. */
const comes$1 = (at) => foresight?.comes(at);
/** When a value has become what it is. Whoever asks has read it. */
const changedAt = (value) => foresight?.changedAt(value) ?? value.changedAt;
let ages = 0;
/** Calls `look` each time that a value has changed. */
var Watcher$1 = class {
	/** Whoever was there first hears about a change first. */
	age = ++ages;
	flags = WATCHING;
	deps = void 0;
	depsTail = void 0;
	constructor(look) {
		if (look) this.look = look;
	}
	look() {}
	check() {
		const { flags } = this;
		if (!flags) return;
		const hasChanged = flags & DIRTY || flags & PENDING && checkDirty(this.deps, this);
		this.flags = WATCHING;
		if (hasChanged) this.look();
	}
	stop() {
		this.flags = 0;
		this.depsTail = void 0;
		forgetOld(this);
	}
	/** Runs something and watches every value that it reads right away. */
	track(work) {
		const outer = tracking;
		const outerNewest = newest;
		tracking = this;
		this.depsTail = void 0;
		this.flags = this.flags & COLD | 6;
		round$1++;
		try {
			return work();
		} finally {
			tracking = outer;
			newest = outerNewest;
			if (this.flags) this.flags = WATCHING;
			else this.depsTail = void 0;
			forgetOld(this);
		}
	}
};
/** Watches a single value. In a batch, `see` may also be called for a value that has changed and then changed back. */
var ValueWatcher = class extends Watcher$1 {
	value;
	constructor(value) {
		super();
		this.value = value;
		const outer = tracking;
		const outerNewest = newest;
		tracking = this;
		round$1++;
		bring(value);
		tracking = outer;
		newest = outerNewest;
	}
	look() {
		bring(this.value);
		this.see(this.value.content);
	}
};
/** Unlinks what the last run didn't read again. */
function forgetOld(node) {
	let old = node.depsTail ? node.depsTail.nextDep : node.deps;
	while (old) old = unlink(old, node);
}
/** The values that `to` was found through, starting with `from`. */
function wayTo(to, from) {
	const before = /* @__PURE__ */ new Map();
	if (from && from !== to) before.set(from, void 0);
	for (const value of before.keys()) for (let dep = value.deps; dep; dep = dep.nextDep) {
		const next = dep.dep;
		if (next === to) {
			const way = [];
			for (let step = value; step; step = before.get(step)) way.unshift(step);
			return way;
		}
		if (!before.has(next)) before.set(next, value);
	}
	return [];
}
function refresh(value) {
	const { flags } = value;
	if (flags & DIRTY || flags & PENDING && checkDirty(value.deps, value)) {
		if (value.update() && value.subs) shallowPropagate(value.subs);
	} else if (flags & PENDING) value.flags = flags & -33;
}
/** Brings a value up to date. Whatever is being worked out depends on it from now on. */
function bring(value) {
	const { flags } = value;
	if (flags !== MUTABLE && flags !== 129) {
		asked$2[running$1.length] = value;
		if (flags & 772) value.prepare();
		else if (flags & 48) refresh(value);
		asked$2[running$1.length] = void 0;
	}
	if (!tracking) return;
	if (value.changedAt > newest) newest = value.changedAt;
	if (!(tracking.flags & COLD)) link(value, tracking, round$1);
	else if (value.flags & VOLATILE) tracking.flags |= VOLATILE;
}
function read(value) {
	if (foresight) {
		const content = foresight.look(value);
		if (content instanceof Failure) throw content.error;
		if (content === unknown) throw STILL_UNKNOWN;
		return content;
	}
	bring(value);
	return value.flags & BAD ? fail(value) : value.content;
}
/** Reads the content as it is, also if it is unknown or a failure. */
function look(value) {
	if (foresight) return foresight.look(value);
	bring(value);
	return value.content;
}
function fail(value) {
	if (value.content instanceof Failure) throw value.content.error;
	if (tracking || running$1.length) throw STILL_UNKNOWN;
	throw new UnknownValueError(`${describe(value)} is still unknown. Use ifUnknown(…) to say what counts until then.`);
}
/** Whether something is being worked out or watched that depends on what is read now. */
const depends = () => tracking !== void 0;
/**
* Whether something is watching what is being worked out. If not, the result only counts for this moment, because nobody
* would hear about it when the time comes.
*/
function isWatched() {
	if (!tracking) return false;
	if (!(tracking.flags & COLD)) return true;
	tracking.flags |= VOLATILE;
	return false;
}
/** Finds what can't be a result, because the function of a computed is easy to get wrong in these two ways. */
function usable(content) {
	if (typeof content === "function" && valueOf(content)) throw new TypeError(`The result is ${describe(valueOf(content))} itself. Write () after it to get its value.`);
	if (typeof content?.then === "function") throw new TypeError("A computed can't wait for something. Use loaded for that.");
	return content;
}
const isSameFailure = (one, other) => one instanceof Failure && other instanceof Failure && String(one.error) === String(other.error);
/** Where the function that people call keeps the value behind it. */
const NODE = Symbol("node");
const valueOf = (accessor) => accessor[NODE];
const describe = (value) => value.label ? `“${value.label}”` : "a value without a label";
/** A computed only says what something is. If it could change anything, the result would depend on who asks and when. */
function refuseInComputed(what) {
	if (running$1.length) throw new Error(`${what} can't be used while ${describe(running$1.at(-1))} is worked out. Use whenever for that.`);
}
/** Reads values without depending on them. */
function untracked(work) {
	const outer = tracking;
	tracking = void 0;
	try {
		return work();
	} finally {
		tracking = outer;
	}
}
/** Changes several values as one step: everything that depends on them sees only the end. */
function batch(work) {
	batches++;
	try {
		return work();
	} finally {
		batches--;
		settle();
	}
}
/** Whether several changes are being made that count as one. */
const isInBatch = () => batches > 0;
/** Lets something run after the current change, one after the other. */
function enqueue(action) {
	actions.push(action);
}
/**
* Runs everything that a change leads to: first those who watch find out, in the order in which they started to, and then the
* actions run one after the other, each of them as one step.
*/
function settle() {
	if (batches || isSettling || running$1.length || !(watchers.length || actions.length)) return;
	const outer = tracking;
	tracking = void 0;
	isSettling = true;
	change++;
	for (let acted = 0; watchers.length || acted < actions.length;) if (watchers.length) {
		const found = watchers;
		watchers = [];
		if (found.length > 1) found.sort((one, other) => one.age - other.age);
		for (const watcher of found) try {
			watcher.check();
		} catch (error) {
			report(error);
		}
	} else try {
		actions[acted++]();
	} catch (error) {
		report(error);
	}
	actions = [];
	isSettling = false;
	tracking = outer;
}
// ../observable/src/time.ts
const UNITS = {
	ms: 1,
	s: 1e3,
	min: 6e4,
	h: 36e5,
	day: 864e5,
	days: 864e5
};
/** The longest time that a timer of JavaScript can take. */
const LONGEST = 2 ** 31 - 1;
function milliseconds(time) {
	const [, amount, unit] = /^(\d+(?:\.\d+)?) (ms|s|min|h|days?)$/.exec(time) ?? [];
	if (!unit) throw new TypeError(`${JSON.stringify(time)} isn't a time. Write it like "30 s", "5 min", "2 h" or "1 day".`);
	return Number(amount) * UNITS[unit];
}
/** Runs something later, also after more than the 24 days that `setTimeout` can wait. */
var Timer = class {
	#run;
	#timer = void 0;
	constructor(ms, run) {
		this.#run = run;
		this.#wait(ms);
	}
	#wait(left) {
		this.#timer = left > LONGEST ? setTimeout(() => this.#wait(left - LONGEST), LONGEST) : setTimeout(this.#run, left);
	}
	stop() {
		clearTimeout(this.#timer);
	}
};
// ../observable/src/alarm.ts
/** Changes when a certain time has come. */
var Alarm = class extends Source {
	/** When it comes, while somebody waits for it. */
	at = 1e400;
	#timer = void 0;
	constructor() {
		super(0, void 0);
	}
	/** Whether it is this time already. If not, whoever asks is worked out again when it is. */
	hasCome(at) {
		const isOver = comes$1(at);
		if (isOver !== void 0) return isOver;
		const count = read(this);
		const left = at - Date.now();
		if (left <= 0) return true;
		if (isWatched() && this.at !== at) {
			this.#timer?.stop();
			this.at = at;
			this.#timer = new Timer(left, () => {
				this.at = 1e400;
				this.set(count + 1, at);
			});
		}
		return false;
	}
	unwatched() {
		this.#timer?.stop();
		this.at = 1e400;
	}
};
// ../observable/src/foresight.ts
/** So many moments are looked at, which is enough for a day of everything but a clock that shows the seconds. */
const MOST$2 = 500;
/** Each change of a value in this time, if nothing happens but that the time goes on, or only the first `most` of them. */
function changesOf(value, within, most = 1e400) {
	const alarm = new Alarm();
	return () => {
		const found = [];
		const begin = now$3();
		const first = foresee(begin, begin + within, MOST$2, value, (content, at) => {
			if (content === unknown || content instanceof Failure) return false;
			if (!found.length || !same(found.at(-1).value, content)) found.push({
				at,
				value: content
			});
			return found.length > most;
		});
		alarm.hasCome(Math.min(first, begin + within / 4));
		return found.filter(({ at }) => at > begin);
	};
}
// ../observable/src/events.ts
/** What is behind every event. */
var Happening = class {
	label;
	constructor(label) {
		this.label = label;
	}
	/** For those that only depend on the time. */
	nextAt() {}
	where(test) {
		return new Where(this, test);
	}
};
var Where = class extends Happening {
	kind = "where";
	from;
	#test;
	constructor(from, test) {
		super();
		this.from = [from];
		this.#test = test;
	}
	listen(listener) {
		return this.from[0].listen({ hear: (payload, before) => this.#passes(payload[0], before) && listener.hear(payload, before) });
	}
	#passes(value, before) {
		try {
			return untracked(() => this.#test(value, { before }));
		} catch (error) {
			report(error);
			return false;
		}
	}
};
var Subscription = class {
	listener;
	#all;
	constructor(all, listener) {
		this.listener = listener;
		this.#all = all;
		all.add(this);
	}
	stop() {
		this.#all.delete(this);
	}
};
var OwnEvent = class extends Happening {
	kind = "event";
	from = [];
	#all = /* @__PURE__ */ new Set();
	listen(listener) {
		return new Subscription(this.#all, listener);
	}
	fire(...payload) {
		refuseInComputed("fire");
		for (const { listener } of [...this.#all]) listener.hear(payload);
		settle();
	}
};
/** Makes an event that your code fires: `const pressed = event()`, or `event<string>()` if it comes with a value. */
function event(options) {
	return new OwnEvent(options?.label);
}
var ChangedEvent = class extends Happening {
	kind = "changed";
	value;
	constructor(value) {
		super();
		this.value = value;
	}
	get from() {
		return [this.value];
	}
	listen(listener) {
		return new ChangeWatcher(this.value, listener);
	}
};
var ChangeWatcher = class extends ValueWatcher {
	#listener;
	#before;
	constructor(value, listener) {
		super(value);
		this.#listener = listener;
		this.#before = value.isGood ? value.content : unknown;
	}
	see(now) {
		if (now === unknown || now instanceof Failure || same(this.#before, now)) return;
		const before = this.#before === unknown ? void 0 : this.#before;
		this.#before = now;
		this.#listener.hear([now], before);
	}
};
var TruthEvent = class extends Happening {
	kind = "became true";
	value;
	constructor(value) {
		super();
		this.value = value;
	}
	get from() {
		return [this.value];
	}
	listen(listener) {
		return new TruthWatcher(this.value, false, listener);
	}
};
/**
* A condition that is unknown for a while and then still true hasn't become true again. In a batch, only what it is at the
* end counts.
*/
var TruthWatcher = class extends ValueWatcher {
	#listener;
	#truth;
	#wasTrue = false;
	#isOver = false;
	constructor(value, isNowEnough, listener, truth) {
		super(value);
		this.#listener = listener;
		this.#truth = truth;
		if (truth) this.#wasTrue = truth.wasTrue;
		if (isNowEnough && isInBatch()) enqueue(() => !this.#isOver && this.look());
		else if (isNowEnough || !value.isGood) this.see(value.content);
		else this.#wasTrue = Boolean(value.content);
	}
	stop() {
		this.#isOver = true;
		super.stop();
	}
	see(now) {
		if (now instanceof Failure) return report(now.error);
		if (now === unknown) return;
		const isTrue = Boolean(now);
		const isNew = isTrue && !this.#wasTrue;
		if (isTrue !== this.#wasTrue) this.#truth?.note(isTrue);
		this.#wasTrue = isTrue;
		if (isNew) this.#listener.hear([]);
	}
};
/** A function as a value that can be watched. */
const conditionOf = (condition) => valueOf(condition) ?? new Derived(condition, void 0);
/** Happens each time that a condition turns from false to true: `whenever(becameTrue(() => temperature() > 25), …)`. */
function becameTrue(condition) {
	return new TruthEvent(conditionOf(condition));
}
/** What listens to several events. */
var Several = class {
	#parts;
	constructor(parts) {
		this.#parts = parts;
	}
	stop() {
		for (const part of this.#parts) part.stop();
	}
};
var AnyEvent = class extends Happening {
	kind = "any of";
	from;
	constructor(from) {
		super();
		this.from = from;
	}
	listen(listener, past) {
		return new Several(this.from.map((event) => event.listen(listener, past)));
	}
	/** Only if all of them know it. */
	nextAt() {
		const all = this.from.map((event) => event.nextAt());
		return all.includes(void 0) ? void 0 : Math.min(...all);
	}
};
/** Happens each time that any of these events happens. */
function anyOf(...events) {
	if (!events.every((event) => event instanceof Happening)) throw new TypeError("anyOf only takes events. For conditions, use || in a function: () => isOpen() || isWarm().");
	return new AnyEvent(events);
}
var Ticks = class {
	#ms;
	#listener;
	#next = Date.now();
	#timer;
	constructor(ms, listener) {
		this.#ms = ms;
		this.#listener = listener;
		this.#plan();
	}
	#plan() {
		this.#next = Math.max(this.#next + this.#ms, Date.now());
		this.#timer = new Timer(this.#next - Date.now(), () => {
			this.#plan();
			this.#listener.hear([]);
			settle();
		});
	}
	stop() {
		this.#timer.stop();
	}
};
var EveryEvent = class extends Happening {
	kind = "every";
	from = [];
	#ms;
	constructor(time) {
		super(`Every ${time}`);
		this.#ms = milliseconds(time);
		if (!this.#ms) throw new RangeError("Something can't happen every 0 ms.");
	}
	listen(listener) {
		return new Ticks(this.#ms, listener);
	}
};
/** Happens again and again, the first time after this time: `whenever(every("10 min"), …)`. */
function every(time) {
	return new EveryEvent(time);
}
/** Tells the listener each time that something happens. If it is a condition, one that is true already counts, too. */
function listen(trigger, listener, truth, past) {
	if (trigger instanceof Value) return new TruthWatcher(trigger, true, listener, truth);
	if (trigger instanceof Happening) return trigger.listen(listener, past);
	if (typeof trigger === "function") return new TruthWatcher(conditionOf(trigger), true, listener, truth);
	throw new TypeError("This needs an event, an observable or a function, such as () => temperature() > 25.");
}
// ../observable/src/values.ts
/** What the function of a computed gives back for a content that it passes on. */
function pass(content) {
	if (content instanceof Failure) throw content.error;
	return content;
}
/** A computed that belongs to a value, such as `door.isOpen.hasBeenTrueFor("5 min")`. There is one of each, so asking twice is fine. */
function own(source, name, make, remembers = false) {
	let all = owned.get(source);
	if (!all) owned.set(source, all = /* @__PURE__ */ new Map());
	let found = all.get(name);
	if (!found) all.set(name, found = accessor(new Derived(make(), source.label && `${source.label} ${name}`, remembers), readable));
	return found;
}
const owned = /* @__PURE__ */ new WeakMap();
const readable = {
	__proto__: Function.prototype,
	get label() {
		return this[NODE].label;
	},
	get changed() {
		return new ChangedEvent(this[NODE]);
	},
	get becameTrue() {
		return becameTrue(this);
	},
	get becameFalse() {
		const source = this[NODE];
		return becameTrue(own(source, "is false", () => () => !pass(look(source))));
	},
	get isKnown() {
		const source = this[NODE];
		return own(source, "is known", () => () => pass(look(source)) !== unknown);
	},
	ifUnknown(fallback) {
		return look(this[NODE]) === unknown ? fallback : this();
	},
	hasBeenTrueFor(time) {
		const source = this[NODE];
		const ms = milliseconds(time);
		return own(source, `for ${time}`, () => {
			const alarm = new Alarm();
			return () => this() ? alarm.hasCome(changedAt(source) + ms) : false;
		});
	},
	hasBeenFalseFor(time) {
		const source = this[NODE];
		const ms = milliseconds(time);
		return own(source, `false for ${time}`, () => {
			const alarm = new Alarm();
			return () => this() ? false : alarm.hasCome(changedAt(source) + ms);
		});
	},
	debounced(time) {
		const source = this[NODE];
		const ms = milliseconds(time);
		return own(source, `debounced ${time}`, () => {
			const alarm = new Alarm();
			let settled = untracked(() => look(source));
			return () => {
				const now = look(source);
				if (!same(now, settled) && alarm.hasCome(source.changedAt + ms)) settled = now;
				return pass(settled);
			};
		}, true);
	},
	atMostEvery(time) {
		const source = this[NODE];
		const ms = milliseconds(time);
		return own(source, `at most every ${time}`, () => {
			const alarm = new Alarm();
			let shown = untracked(() => look(source));
			let shownAt = -1e400;
			return () => {
				const now = look(source);
				if (!same(now, shown) && alarm.hasCome(shownAt + ms)) {
					shown = now;
					shownAt = Date.now();
				}
				return pass(shown);
			};
		}, true);
	},
	ahead(time) {
		const source = this[NODE];
		return own(source, `ahead for ${time}`, () => changesOf(source, milliseconds(time)), true);
	},
	/** `temperature > 25` would compare the function itself, which is always false. */
	[Symbol.toPrimitive]() {
		throw new TypeError(`This uses ${describe(this[NODE])} itself. Write () after it to get its value.`);
	}
};
const settable = {
	__proto__: readable,
	set(value) {
		refuseInComputed("set");
		this[NODE].set(value);
	},
	update(change) {
		refuseInComputed("update");
		this[NODE].set(change(untracked(this)));
	},
	toggle() {
		refuseInComputed("toggle");
		this[NODE].set(!untracked(this));
	}
};
function readThis() {
	return read(this);
}
function accessor(value, methods) {
	const get = readThis.bind(value);
	get[NODE] = value;
	value.accessor = get;
	return Object.setPrototypeOf(get, methods);
}
function observable(...[value, options]) {
	return accessor(new Source(arguments.length ? value : unknown, options?.label), settable);
}
/**
* Makes a value that is worked out from others, and again whenever one of them has changed:
*
*     const isDark = computed(() => sun.isDown() && !lamp.isOn());
*
* The function only works something out. It can't set or start anything.
*/
function computed(work, options) {
	return accessor(new Derived(work, options?.label), readable);
}
/** The time, as a value that changes with each full step: `const now = clock("1 min")`. */
function clock(step = "1 s") {
	const ms = milliseconds(step);
	if (36e5 % ms) throw new RangeError(`An hour can't be divided into steps of ${step}. Use one like "1 s", "5 min" or "1 h".`);
	let found = clocks.get(ms);
	if (!found) {
		const alarm = new Alarm();
		found = computed(() => {
			const at = now$3();
			const offset = new Date(at).getTimezoneOffset() * 6e4;
			const begin = Math.floor((at - offset) / ms) * ms + offset;
			alarm.hasCome(begin + ms);
			return new Date(begin);
		}, { label: "Time" });
		clocks.set(ms, found);
	}
	return found;
}
const clocks = /* @__PURE__ */ new Map();
// ../observable/src/runs.ts
/** Older engines don't have it yet. */
const DISPOSE = Symbol.dispose ?? Symbol.for("Symbol.dispose");
/** A single run of a function, with everything that it starts. */
var Run = class {
	#holder;
	/** The run that this was started in. */
	outer;
	/** The one that all of this comes from in the end, such as that of the outermost scope. */
	root;
	/** Counts the runs of the same holder. */
	number;
	/** For a run that is about a change. */
	before = void 0;
	startedAt = 0;
	/** Reactions and scopes that it has started. */
	#parts = void 0;
	#waits = void 0;
	/** Waits that nobody has awaited yet. */
	#loose = void 0;
	#hasEnded = false;
	/** The run was cancelled while it waited for something that the library doesn't know. The next wait throws this. */
	#owed = void 0;
	#reason = void 0;
	#controller = void 0;
	#isSignalUsed = false;
	constructor(holder, outer, number = 1) {
		this.#holder = holder;
		this.outer = outer;
		this.root = outer?.root ?? this;
		this.number = number;
	}
	get signal() {
		this.#controller ??= new AbortController();
		if (this.isCancelled) this.#controller.abort(this.#reason);
		return this.#controller.signal;
	}
	/** The holder may have let go of this before it was cancelled itself, so nobody has told this about it. */
	get isCancelled() {
		if (!this.#reason && !this.#holder.keeps(this)) this.cancel();
		return this.#reason !== void 0;
	}
	get pauses() {
		return this.#waits?.values() ?? [];
	}
	/** Throws in the function where it waits, but only once. So what it does in `finally` can wait for something again. */
	cancel() {
		if (this.#reason) return;
		this.#reason = new CancelledError();
		if (this.#waits?.size) for (const cancel of [...this.#waits.keys()]) cancel(this.#reason);
		else this.#owed = this.#reason;
		this.#controller?.abort(this.#reason);
		if (this.#parts) for (const part of [...this.#parts]) part.cancel();
		this.#tellHolder();
	}
	/** What the next wait has to throw, because the run was cancelled before it. */
	takeOwed() {
		if (!this.isCancelled) return void 0;
		const owed = this.#owed;
		this.#owed = void 0;
		return owed;
	}
	add(part) {
		(this.#parts ??= /* @__PURE__ */ new Set()).add(part);
		if (this.#hasEnded) this.#holder.hold(this);
	}
	remove(part) {
		if (this.#parts?.delete(part)) this.#tellHolder();
	}
	addWait(cancel, pause) {
		(this.#waits ??= /* @__PURE__ */ new Map()).set(cancel, pause);
		if (this.#hasEnded) this.#holder.hold(this);
	}
	removeWait(cancel) {
		if (this.#waits?.delete(cancel)) this.#tellHolder();
	}
	addLoose(wait) {
		(this.#loose ??= /* @__PURE__ */ new Set()).add(wait);
	}
	removeLoose(wait) {
		this.#loose?.delete(wait);
	}
	/** The function has ended. What it has started goes on, and `isSignalUsed` says whether something may still need the signal. */
	end(name, error, isSignalUsed) {
		this.#hasEnded = true;
		this.#isSignalUsed = isSignalUsed && this.#controller !== void 0;
		if (error !== void 0) {
			if (!isCancelled(error)) this.#report(error);
		} else if (this.#loose?.size) {
			for (const wait of this.#loose) wait.catch(() => {});
			this.#report(/* @__PURE__ */ new Error(`Write await in front of untilAsync and delayAsync: ${name} has ended without waiting for it.`));
		}
		this.#loose = void 0;
		if (this.isCancelled) this.#owed = void 0;
		this.#tellHolder();
	}
	/** Whoever hears of it can find out which run it was. */
	#report(error) {
		within$1(this, report, error);
	}
	#tellHolder() {
		if (!this.#hasEnded) return;
		if (this.#waits?.size || this.#parts?.size || this.#isSignalUsed && !this.#reason) this.#holder.hold(this);
		else this.#holder.letGo(this);
	}
};
/** For browsers, which can't tell yet. `Wait` says when code goes on after an `await` and which run it belongs to. */
var Simple = class {
	#run = void 0;
	run(run, work, ...given) {
		const outer = this.#run;
		this.#run = run;
		try {
			return work(...given);
		} finally {
			this.#run = outer;
		}
	}
	getStore() {
		return this.#run;
	}
	/**
	* The code after an `await` runs in a microtask of its own, which `goOn` adds to the queue. So the run is known in between
	* the two that are added right before and after it, whatever else is in the queue.
	*/
	goOn(run, goOn) {
		queueMicrotask(() => this.#run = run);
		this.run(run, goOn);
		queueMicrotask(() => this.#run = void 0);
	}
};
let carrier;
function findCarrier() {
	const { AsyncContext, process } = globalThis;
	if (AsyncContext) {
		const variable = new AsyncContext.Variable();
		return {
			run: (run, work, ...given) => variable.run(run, work, ...given),
			getStore: () => variable.get()
		};
	}
	const hooks = process?.getBuiltinModule?.("node:async_hooks");
	return hooks ? new hooks.AsyncLocalStorage() : new Simple();
}
/** Runs a function so that everything it starts, also later, belongs to this run. */
function within$1(run, work, ...given) {
	return (carrier ??= findCarrier()).run(run, work, ...given);
}
const currentRun = () => carrier?.getStore();
var OwnScope = class {
	#outer = currentRun();
	#run = new Run(this, this.#outer);
	#isCancelled = false;
	start(work) {
		if (this.#outer?.isCancelled) this.#isCancelled = true;
		let result;
		try {
			result = within$1(this.#run, work);
		} catch (error) {
			this.cancel();
			throw error;
		}
		const end = (error) => this.#run.end("a scope", error, false);
		if (typeof result?.then !== "function") return end();
		this.hold();
		result.then(() => end(), (error) => end(error ?? /* @__PURE__ */ new Error("Rejected without an error.")));
	}
	hold() {
		if (!this.#isCancelled) this.#outer?.add(this);
	}
	letGo() {
		this.#outer?.remove(this);
	}
	keeps() {
		return !this.#isCancelled;
	}
	run(work) {
		return within$1(this.#run, work);
	}
	cancel() {
		this.#isCancelled = true;
		this.#run.cancel();
		this.letGo();
	}
	[DISPOSE]() {
		this.cancel();
	}
};
/**
* Runs a function and keeps everything together that it starts, also later. `cancel()` ends all of it:
*
*     const page = scope(() => {
*       whenever(search.changed, () => list.reload());
*       once(user.isKnown, () => greet());
*     });
*     page.cancel();
*/
function scope(work) {
	const found = new OwnScope();
	found.start(work);
	return found;
}
/** The promise of a wait. It notices whether somebody awaits it, so that a forgotten `await` doesn't go unnoticed. */
var Wait = class Wait extends Promise {
	#run = void 0;
	static get [Symbol.species]() {
		return Promise;
	}
	belongsTo(run) {
		this.#run = run;
		run?.addLoose(this);
		return this;
	}
	/**
	* For engines that can't tell which run the code after an `await` belongs to, if somebody changes the code beforehand:
	* `await x` becomes `await carry(x)`.
	*/
	static carry(value) {
		const run = currentRun();
		if (!run || value instanceof Wait) return value;
		const wait = new Wait((resolve) => resolve(value));
		wait.#run = run;
		return wait;
	}
	then(done, failed) {
		const run = this.#run;
		if (failed) run?.removeLoose(this);
		if (!run || !(carrier instanceof Simple)) return super.then(done, failed);
		const simple = carrier;
		const inRun = (goOn) => goOn && ((input) => {
			let result;
			simple.goOn(run, () => result = goOn(input));
			return result;
		});
		return super.then(inRun(done), inRun(failed));
	}
};
// ../observable/src/activity.ts
const onActivities = /* @__PURE__ */ new Set();
function subscribe(all, listener) {
	const outer = currentRun();
	const own = (what) => listener(what);
	const cancel = () => {
		all.delete(own);
		outer?.remove(subscription);
	};
	const subscription = {
		cancel,
		[DISPOSE]: cancel
	};
	if (!outer?.isCancelled) {
		all.add(own);
		outer?.add(subscription);
	}
	return subscription;
}
/** Calls the function for everything that `whenever` and `once` do from now on, and for each new one. */
const onActivity = (listener) => subscribe(onActivities, listener);
/**
* Calls the function for errors that no code can catch, such as one in a function that ran because something changed. As
* long as somebody does this, they don't go to the console.
*/
const onError = (listener) => subscribe(onErrors, listener);
function note$1(what, reaction, run, error) {
	if (!onActivities.size) return;
	const activity = {
		what,
		reaction,
		...run && { run },
		...error !== void 0 && { error }
	};
	for (const listener of [...onActivities]) try {
		listener(activity);
	} catch (problem) {
		report(problem);
	}
}
// ../observable/src/reactions.ts
/** How often a reaction may run after a single change. More than that means that reactions keep causing each other. */
const MOST_IN_A_ROW$1 = 1e3;
/** How many runs of one reaction can go on or wait for their turn. More than that means that they never end. */
const MOST_AT_ONCE = 1e3;
/** Those that have run suspiciously often after the current change. */
let busy = [];
let isEndless = false;
function reportEndless() {
	report(/* @__PURE__ */ new Error(`${busy.join(" and ")} kept causing each other, so they were stopped until the next change.`));
	isEndless = false;
}
let memory;
/** For a program that ends and starts again while the world goes on, such as one for a home. */
function remember(before) {
	memory = before;
}
/** What is behind every reaction. */
var OwnReaction = class {
	label;
	trigger;
	#action;
	#ifRunning;
	#rest;
	#isOnce;
	/** What this was started in. */
	#outer;
	#signal = void 0;
	#onAbort = void 0;
	/** What tells this that it has happened, or that it is over. */
	#parts = [];
	/** Whose function is still waiting for something. */
	#runs = void 0;
	/** Whose function has ended, but what it has started goes on. */
	#left = void 0;
	#latest = 0;
	#queue = void 0;
	/** What has happened already, but runs only after everything that came before. */
	#planned = 0;
	#startedAt = 0;
	#change = 0;
	#inARow = 0;
	#isListening = true;
	#isCancelled = false;
	#isFull = false;
	constructor(trigger, action, options, isOnce) {
		refuseInComputed(isOnce ? "once" : "whenever");
		const { label, signal, stopWhen, maxWait, ifRunning = "skip", atMostEvery } = options;
		this.trigger = typeof trigger === "function" ? conditionOf(trigger) : trigger;
		this.label = label;
		this.#action = action;
		this.#ifRunning = ifRunning;
		this.#rest = atMostEvery ? milliseconds(atMostEvery) : 0;
		this.#isOnce = isOnce;
		this.#outer = currentRun();
		if (signal?.aborted || this.#outer?.isCancelled) {
			this.#isListening = false;
			return;
		}
		try {
			const truth = typeof trigger === "function" ? memory?.truthOf(trigger, action) : void 0;
			const isForeseen = trigger instanceof Happening && trigger.nextAt() !== void 0;
			this.#keep(listen(this.trigger, this, truth, isForeseen ? memory?.pastOf(trigger, action) : void 0));
			if (stopWhen && this.#isListening) this.#keep(listen(stopWhen, { hear: () => this.#stop() }));
			if (maxWait && this.#isListening) this.#keep(new Timer(milliseconds(maxWait), () => this.#stop()));
		} catch (error) {
			this.cancel();
			throw error;
		}
		if (signal) {
			this.#signal = signal;
			this.#onAbort = () => this.cancel();
			signal.addEventListener("abort", this.#onAbort);
		}
		this.#outer?.add(this);
		note$1("created", this);
		this.#letGo();
		settle();
	}
	get state() {
		return this.#runs?.size ? "running" : this.#isListening ? "waiting" : "ended";
	}
	get isOnce() {
		return this.#isOnce;
	}
	/** The runs that wait for something in the middle of the function. */
	get runs() {
		return this.#runs ?? [];
	}
	cancel() {
		this.#isCancelled = true;
		this.#queue = void 0;
		this.#stop();
		for (const run of [...this.#runs ?? [], ...this.#left ?? []]) run.cancel();
	}
	[DISPOSE]() {
		this.cancel();
	}
	get #name() {
		return this.label ? `“${this.label}”` : "a reaction without a label";
	}
	/** Something that was true already may have ended this before the part could be kept. */
	#keep(part) {
		if (this.#isListening) this.#parts.push(part);
		else part.stop();
	}
	#stop() {
		if (!this.#isListening) return;
		this.#isListening = false;
		for (const part of this.#parts) part.stop();
		this.#parts = [];
		this.#letGo();
	}
	/** Once nothing can happen any more, nobody needs to know about this. */
	#letGo() {
		if (this.#isListening || this.#planned || this.#runs?.size || this.#left?.size) return;
		if (this.#onAbort) this.#signal?.removeEventListener("abort", this.#onAbort);
		this.#onAbort = void 0;
		this.#outer?.remove(this);
	}
	hold(run) {
		(this.#left ??= /* @__PURE__ */ new Set()).add(run);
	}
	letGo(run) {
		this.#left?.delete(run);
		this.#letGo();
	}
	keeps(run) {
		return !this.#isCancelled && (this.#ifRunning === "parallel" || run.number === this.#latest);
	}
	/** What it has reacted to has happened. */
	hear(...occasion) {
		this.#planned++;
		enqueue(() => {
			this.#planned--;
			if (!this.#isCancelled && this.#isWanted(occasion)) this.#start(...occasion);
			this.#letGo();
		});
		if (this.#isOnce) this.#stop();
	}
	/** Whether to start now, or not at all, or later. */
	#isWanted(occasion) {
		if (this.#change !== change) {
			this.#change = change;
			this.#inARow = 0;
			if (busy.length) busy = [];
		}
		this.#inARow++;
		if (this.#inARow === MOST_IN_A_ROW$1 / 2) busy.push(this.#name);
		if (this.#inARow > MOST_IN_A_ROW$1) {
			if (!isEndless) enqueue(reportEndless);
			isEndless = true;
			return false;
		}
		const isTooSoon = this.#rest !== 0 && this.#isResting();
		const running = this.#runs?.size ?? 0;
		if (!isTooSoon && !running) return true;
		if (isTooSoon || this.#ifRunning === "skip" || this.#isTooMuch(running + (this.#queue?.length ?? 0))) note$1("skipped", this);
		else if (this.#ifRunning === "parallel") return true;
		else if (this.#ifRunning === "queue") (this.#queue ??= []).push(occasion);
		else {
			this.#queue = [occasion];
			for (const run of this.#runs) run.cancel();
		}
		return false;
	}
	#isResting() {
		const rested = Date.now() - this.#startedAt;
		return rested >= 0 && rested < this.#rest;
	}
	#isTooMuch(count) {
		const wasFull = this.#isFull;
		this.#isFull = count >= MOST_AT_ONCE;
		if (this.#isFull && !wasFull) report(/* @__PURE__ */ new Error(`${MOST_AT_ONCE} runs of ${this.#name} haven't ended, so it doesn't start any more until one of them has.`));
		return this.#isFull;
	}
	#start(payload, before) {
		const run = new Run(this, this.#outer, ++this.#latest);
		run.before = before;
		if (this.#left?.size && this.#ifRunning !== "parallel") for (const old of [...this.#left]) old.cancel();
		if (this.#rest) this.#startedAt = Date.now();
		note$1("started", this, run);
		let result;
		try {
			result = within$1(run, this.#action, ...payload, run);
		} catch (error) {
			return this.#end(run, error);
		}
		if (typeof result?.then !== "function") return this.#end(run, void 0, true);
		run.startedAt = Date.now();
		(this.#runs ??= /* @__PURE__ */ new Set()).add(run);
		if (this.#isCancelled) run.cancel();
		result.then(() => this.#next(run), (error) => this.#next(run, error ?? /* @__PURE__ */ new Error("Rejected without an error.")));
	}
	#end(run, error, wasQuick = false) {
		run.end(this.#name, error, wasQuick || !(this.#isOnce || this.#ifRunning === "parallel"));
		note$1(run.isCancelled ? "cancelled" : error === void 0 ? "finished" : "failed", this, run, error);
	}
	#next(run, error) {
		this.#runs.delete(run);
		this.#end(run, error);
		if (this.#queue?.length) {
			this.#planned++;
			enqueue(() => {
				this.#planned--;
				const occasion = this.#queue?.shift();
				if (occasion) this.#start(...occasion);
				this.#letGo();
			});
		}
		this.#letGo();
		settle();
	}
};
/**
* Runs the function each time that an event happens or a condition becomes true:
*
*     whenever(door.opened, () => light.turnOn());
*     whenever(() => temperature() > 25, () => fan.start());
*
* If the condition is true already, the function runs right away. `isHot.becameTrue` is an event and only happens later.
*/
function whenever$1(what, action, options = {}) {
	return new OwnReaction(what, action, options, false);
}
/** Like `whenever`, but only a single time. */
function once$1(what, action, options = {}) {
	return new OwnReaction(what, action, options, true);
}
// src/host.ts
let around;
function connect(host) {
	around = host;
}
function host() {
	if (!around) throw new Error("This only works in a rule of the hub.");
	return around;
}
// src/units.ts
/** What all amounts can do. Compare them with <, >, <= and >=. */
var Amount = class Amount {
	/** In the unit that everything here is kept in. */
	#number;
	constructor(number) {
		if (!Number.isFinite(number)) throw new RangeError(`${number} isn't an amount.`);
		this.#number = number;
	}
	/** Whether this is the same amount. `===` compares two objects and is always false. */
	equals(other) {
		return other instanceof Amount && other.constructor === this.constructor && Math.abs(other.#number - this.#number) < 1e-9;
	}
	/** So that < and > work. */
	valueOf() {
		return this.#number;
	}
};
const round = (number, digits) => String(Number(number.toFixed(digits)));
/** An amount of something that can be added up. */
var Quantity = class extends Amount {
	plus(other) {
		return this.#of(this.valueOf() + other.valueOf());
	}
	minus(other) {
		return this.#of(this.valueOf() - other.valueOf());
	}
	times(factor) {
		return this.#of(this.valueOf() * factor);
	}
	#of(number) {
		return new this.constructor(number);
	}
};
/** How warm something is: `celsius(20)` or `fahrenheit(68)`. */
var Temperature = class Temperature extends Amount {
	get celsius() {
		return this.valueOf();
	}
	get fahrenheit() {
		return this.valueOf() * 1.8 + 32;
	}
	plus(difference) {
		return new Temperature(this.valueOf() + difference.valueOf());
	}
	minus(difference) {
		return new Temperature(this.valueOf() - difference.valueOf());
	}
	/** How much warmer this is: `inside.differenceTo(outside)`. */
	differenceTo(other) {
		return new TemperatureDifference(this.valueOf() - other.valueOf());
	}
	toString() {
		return `${round(this.valueOf(), 1)} °C`;
	}
};
/** How much warmer or colder something is: `degrees(0.5)`. */
var TemperatureDifference = class extends Quantity {
	toString() {
		return `${round(this.valueOf(), 1)} °C`;
	}
};
/** How bright, how far open, how loud or how humid: `percent(60)`. */
var Percent = class extends Quantity {
	get value() {
		return this.valueOf();
	}
	toString() {
		return `${round(this.valueOf(), 1)}%`;
	}
};
/** How much electricity something takes right now: `watts(60)`. */
var Power = class extends Quantity {
	get watts() {
		return this.valueOf();
	}
	toString() {
		return `${round(this.valueOf(), 1)} W`;
	}
};
/** How much electricity something has used: `kilowattHours(1.5)`. */
var Energy = class extends Quantity {
	get kilowattHours() {
		return this.valueOf();
	}
	toString() {
		return `${round(this.valueOf(), 2)} kWh`;
	}
};
/** What the home pays in, such as `NOK`. */
let currency = "";
const setCurrency = (to) => void (currency = to ?? "");
/** What electricity costs, in the money of the home: `perKilowattHour(1.5)`. */
var Price = class extends Quantity {
	get perKilowattHour() {
		return this.valueOf();
	}
	toString() {
		return currency ? `${round(this.valueOf(), 2)} ${currency}/kWh` : `${round(this.valueOf(), 2)} per kWh`;
	}
};
/** How much light falls on a sensor: `lux(100)`. */
var Illuminance = class extends Quantity {
	get lux() {
		return this.valueOf();
	}
	toString() {
		return `${round(this.valueOf(), 0)} lx`;
	}
};
/** How fast something is, such as the wind: `metersPerSecond(10)` or `kilometersPerHour(36)`. */
var Speed = class extends Quantity {
	get metersPerSecond() {
		return this.valueOf();
	}
	get kilometersPerHour() {
		return this.valueOf() * 3.6;
	}
	toString() {
		return `${round(this.valueOf(), 1)} m/s`;
	}
};
/** How much rain or snow falls, as the height of the water: `millimeters(2)`. */
var Precipitation = class extends Quantity {
	get millimeters() {
		return this.valueOf();
	}
	toString() {
		return `${round(this.valueOf(), 1)} mm`;
	}
};
/** How warm or cool white light is: `kelvin(2700)` is warm, `kelvin(5000)` is cool. */
var LightTemperature = class extends Amount {
	get kelvin() {
		return this.valueOf();
	}
	toString() {
		return `${round(this.valueOf(), 0)} K`;
	}
};
/** A color of light: `color("#ff8800")`. */
var Color = class Color {
	hex;
	constructor(hex) {
		if (!/^#[0-9a-f]{6}$/i.test(hex)) throw new TypeError(`${JSON.stringify(hex)} isn't a color. Write it like "#ff8800".`);
		this.hex = hex.toLowerCase();
	}
	equals(other) {
		return other instanceof Color && other.hex === this.hex;
	}
	toString() {
		return this.hex;
	}
};
const celsius = (degrees) => new Temperature(degrees);
const fahrenheit = (degrees) => new Temperature((degrees - 32) / 1.8);
/** A difference in degrees Celsius. */
const degrees = (celsius) => new TemperatureDifference(celsius);
/** A difference in degrees Fahrenheit. */
const degreesFahrenheit = (fahrenheit) => new TemperatureDifference(fahrenheit / 1.8);
const percent = (number) => new Percent(number);
const watts = (number) => new Power(number);
const kilowatts = (number) => new Power(number * 1e3);
const kilowattHours = (number) => new Energy(number);
const perKilowattHour = (number) => new Price(number);
const lux = (number) => new Illuminance(number);
const metersPerSecond = (number) => new Speed(number);
const kilometersPerHour = (number) => new Speed(number / 3.6);
const millimeters = (number) => new Precipitation(number);
const kelvin = (number) => new LightTemperature(number);
const color = (hex) => new Color(hex);
/** How each of them is written down, and what people see behind the number. */
const WRITTEN = [
	[
		"temperature",
		Temperature,
		"°C"
	],
	[
		"difference",
		TemperatureDifference,
		"°C"
	],
	[
		"percent",
		Percent,
		"%"
	],
	[
		"power",
		Power,
		"W"
	],
	[
		"energy",
		Energy,
		"kWh"
	],
	[
		"price",
		Price,
		"/kWh"
	],
	[
		"illuminance",
		Illuminance,
		"lx"
	],
	[
		"speed",
		Speed,
		"m/s"
	],
	[
		"precipitation",
		Precipitation,
		"mm"
	],
	[
		"lightTemperature",
		LightTemperature,
		"K"
	],
	[
		"color",
		Color,
		void 0
	]
];
/** The value in a form that JSON can hold. Undefined if there is none. */
function pack(value) {
	const known = WRITTEN.find(([, kind]) => value instanceof kind);
	if (known) return {
		$: known[0],
		of: value instanceof Color ? value.hex : Number(value)
	};
	if (typeof value === "function" || typeof value === "symbol") return void 0;
	return inEach(value, pack);
}
function unpack(packed) {
	const name = packed?.$;
	const known = WRITTEN.find(([known]) => known === name);
	return known ? new known[1](packed.of) : inEach(packed, unpack);
}
/** Lists and plain objects can have such values in them. */
function inEach(value, change) {
	if (Array.isArray(value)) return value.map(change);
	if (typeof value !== "object" || value === null || Object.getPrototypeOf(value) !== Object.prototype) return value;
	return Object.fromEntries(Object.entries(value).map(([name, one]) => [name, change(one)]));
}
/** The unit of an amount, for whoever shows it. */
const unitOf = (value) => value instanceof Price ? `${currency}/kWh` : WRITTEN.find(([, kind]) => value instanceof kind)?.[2];
// src/file.ts
var Saver = class extends ValueWatcher {
	#save;
	constructor(value, save) {
		super(value);
		this.#save = save;
	}
	see(now) {
		this.#save(this.value.isGood ? now : void 0);
	}
};
/** What modules of rules are called in the engine. The host gives them these names. */
const RULES = "rules/";
/** The first place in the code of whoever uses this, and not in the code around it. */
function fileAt(stack) {
	return stack?.split("\n").map((line) => /rules\/[^\s()]+:\d+:\d+/.exec(line)?.[0]).find(Boolean);
}
const loaded = /* @__PURE__ */ new Map();
/** By the run that everything in a file comes from in the end. */
const byRoot = /* @__PURE__ */ new WeakMap();
let loading;
/** Which file and which rule does what is done right now. */
function origin() {
	const file = currentFile();
	if (!file) return void 0;
	for (let run = currentRun(); run; run = run.outer) {
		const rule = file.runs.get(run);
		if (rule) return {
			file: file.name,
			...rule.at && { at: rule.at }
		};
	}
	return { file: file.name };
}
/** The file that the code belongs to that runs right now. */
function currentFile() {
	const root = currentRun()?.root;
	return (root && byRoot.get(root)) ?? loading;
}
/** A file says what it should do when it starts, and not later. */
function addTest(test) {
	if (!loading) throw new Error("A test has to be directly in the file, and not inside of a function.");
	loading.tests.push(test);
}
var File = class {
	name;
	#saved;
	/** The version of the file. What has no name is only known by its place, and so only as long as nothing is different. */
	#version;
	#scope = void 0;
	#kept = [];
	#residents = /* @__PURE__ */ new Set();
	#counts = /* @__PURE__ */ new Map();
	#rules = /* @__PURE__ */ new Map();
	#mostRules = 64;
	/** Which rule a run is of. */
	runs = /* @__PURE__ */ new WeakMap();
	/** What was saved and is still in the file. */
	#used = /* @__PURE__ */ new Set();
	#savers = [];
	/** What files elsewhere use of it. */
	#lent = /* @__PURE__ */ new Set();
	/** What ends with it. */
	#ends = [];
	/** What it brings along to try itself out. */
	tests = [];
	/** What it gives to others, by name. */
	exports = {};
	constructor(name, version, saved) {
		this.name = name;
		this.#version = version;
		this.#saved = saved;
	}
	/** Runs the file. Whatever it wants to do at once waits until everything has the value from before. */
	start(evaluate) {
		loaded.get(this.name)?.stop();
		loaded.set(this.name, this);
		try {
			this.#scope = scope(() => {
				const root = currentRun()?.root;
				if (root) byRoot.set(root, this);
				batch(() => {
					loading = this;
					try {
						this.exports = evaluate();
						this.#name();
					} finally {
						loading = void 0;
					}
				});
			});
		} catch (error) {
			this.stop();
			throw error;
		}
	}
	/** Ends everything in it. Code that waits goes on with its `finally`, and devices with their `dispose`. */
	stop() {
		this.#scope?.cancel();
		for (const saver of this.#savers) saver.stop();
		this.#savers = [];
		for (const resident of [...this.#residents]) resident.leave();
		for (const one of this.#ends.splice(0)) one.stop();
		if (loaded.get(this.name) === this) loaded.delete(this.name);
	}
	follow(reaction, at) {
		this.#rules.set(reaction, {
			reaction,
			at,
			times: 0,
			problem: void 0
		});
		if (this.#rules.size <= this.#mostRules) return;
		this.rules();
		this.#mostRules = Math.max(64, this.#rules.size * 2);
	}
	unfollow(reaction) {
		this.#rules.delete(reaction);
	}
	ruleOf(reaction) {
		return this.#rules.get(reaction);
	}
	/** Those that haven't ended. */
	rules() {
		for (const reaction of this.#rules.keys()) if ("state" in reaction && reaction.state === "ended") this.#rules.delete(reaction);
		return [...this.#rules.values()];
	}
	/** Whether a condition with this text was true when the file ended. Only for those that are there from the start on. */
	truthOf(text) {
		if (loading !== this) return void 0;
		const name = this.#key(`?${hash(text)}`);
		this.#used.add(name);
		return {
			wasTrue: this.#saved[name] === true,
			note: (isTrue) => host().save(this.name, name, isTrue || void 0)
		};
	}
	/** Up to when everything has happened at times like this. Only for those that are there from the start on. */
	pastOf(text) {
		if (loading !== this) return void 0;
		const name = this.#key(`?${hash(text)}`);
		this.#used.add(name);
		const until = this.#saved[name];
		return {
			until: typeof until === "number" ? until : void 0,
			note: (until) => host().save(this.name, name, until)
		};
	}
	/** An observable that was made while the file started. Later ones are only there for a moment. */
	keep(kept) {
		this.#kept?.push(kept);
	}
	/** Tells of each change of something that it exports, until it ends. */
	lend(name, value, tell) {
		if (this.#lent.has(name)) return;
		this.#lent.add(name);
		this.#savers.push(new Saver(value, tell));
	}
	add(resident) {
		this.#residents.add(resident);
		if (!this.#kept) queueMicrotask(() => this.#residents.has(resident) && resident.moveIn(this.#key(resident.ownKey ?? "device")));
	}
	remove(resident) {
		this.#residents.delete(resident);
	}
	/** The same key again gets a number. */
	#key(name) {
		const count = (this.#counts.get(name) ?? 0) + 1;
		this.#counts.set(name, count);
		return count === 1 ? name : `${name} ${count}`;
	}
	#name() {
		const kept = this.#kept ?? [];
		this.#kept = void 0;
		const names = /* @__PURE__ */ new Map();
		const keys = /* @__PURE__ */ new Map();
		for (const [name, value] of Object.entries(this.exports)) {
			const resident = residentOf(value);
			if (resident?.file !== this || keys.has(resident)) continue;
			this.#residents.add(resident);
			keys.set(resident, this.#key(name));
		}
		for (const resident of this.#residents) {
			const key = keys.get(resident) ?? this.#key(resident.ownKey ?? "device");
			keys.set(resident, key);
			for (const [part, value] of resident.parts()) {
				const node = kept.find((one) => isAccessorOf(value, one.node))?.node;
				if (node && !names.has(node)) names.set(node, part ? `${key}.${part}` : key);
			}
		}
		for (const [index, one] of kept.entries()) {
			const name = names.get(one.node) ?? `#${index} ${this.#version}`;
			this.#used.add(name);
			if (Object.hasOwn(this.#saved, name)) this.#restore(one, name);
			const plan = `${name} later`;
			this.#used.add(plan);
			this.#ends.push(one.plan(this.#saved[plan], (saved) => host().save(this.name, plan, saved)));
			this.#savers.push(new Saver(one.node, (value) => host().save(this.name, name, pack(value))));
		}
		for (const [resident, key] of keys) resident.moveIn(key);
		for (const name of Object.keys(this.#saved)) if (/^[#?]/.test(name) && !this.#used.has(name)) host().save(this.name, name, void 0);
	}
	#restore(kept, name) {
		try {
			const value = unpack(this.#saved[name]);
			if (value !== void 0 && isOfSameKind(value, kept.node.content) && kept.fits(value)) kept.set(value);
		} catch (error) {
			report(error);
		}
	}
};
/** Somebody may have made a temperature out of what was a number. */
function isOfSameKind(value, first) {
	if (typeof first === "symbol" || first === null || value === null) return true;
	if (typeof value !== typeof first) return false;
	return typeof value !== "object" || Object.getPrototypeOf(value) === Object.getPrototypeOf(first);
}
/** FNV-1a, which is short and enough to tell the conditions of one file apart. */
function hash(text) {
	let hash = 0x811c9dc5;
	for (let index = 0; index < text.length; index++) hash = Math.imul(hash ^ text.charCodeAt(index), 16777619);
	return (hash >>> 0).toString(36);
}
const residents = /* @__PURE__ */ new WeakMap();
/** Says what the value that people have in their code belongs to. */
const register = (value, resident) => void residents.set(value, resident);
const residentOf = (value) => value && (typeof value === "object" || typeof value === "function") ? residents.get(value) : void 0;
const isAccessorOf = (value, node) => typeof value === "function" && node.accessor === value;
const files = () => loaded.values();
// src/state.ts
/** One state of a real device. */
var Real$1 = class {
	said;
	asked = new Source(void 0, void 0);
	row;
	name;
	order;
	constructor(row, name, label, order) {
		this.row = row;
		this.name = name;
		this.order = order;
		this.said = new Source(unknown, label);
	}
	sendAsync(value) {
		refuseInComputed("set");
		const id = ++orders;
		this.asked.set({
			id,
			value
		});
		return new Promise((done, failed) => {
			waiting.set(id, {
				real: this,
				done,
				failed
			});
			host().order(id, this.row, this.order(value), origin());
		});
	}
	hear(id) {
		if (this.asked.content?.id === id) this.asked.set(void 0);
	}
};
let orders = 0;
const waiting = /* @__PURE__ */ new Map();
const reals = /* @__PURE__ */ new WeakMap();
/** A device has done what it was asked for, or not. */
function answered(id, problem) {
	const order = waiting.get(id);
	if (!order) return;
	waiting.delete(id);
	order.real.hear(id);
	if (problem === void 0) order.done();
	else order.failed(new Error(problem));
}
const realOf = (state) => reals.get(state[NODE]);
const pending = (real) => accessorOf(real.asked)();
const accessors = /* @__PURE__ */ new WeakMap();
/** Reads a source in a way that others can depend on. */
function accessorOf(source) {
	let found = accessors.get(source);
	if (!found) accessors.set(source, found = accessor(source, readable));
	return found;
}
const askable = {
	__proto__: readable,
	set(value) {
		realOf(this).sendAsync(value).catch(() => {});
	},
	setAsync(value) {
		return realOf(this).sendAsync(value);
	},
	expected() {
		const asked = pending(realOf(this));
		return asked ? asked.value : this();
	},
	toggle() {
		this.set(!untracked(() => this.expected()));
	}
};
/** A state of a real device, which `tell` brings up to date. */
function realState(row, name, label, order) {
	const real = new Real$1(row, name, label, order);
	reals.set(real.said, real);
	return {
		state: accessor(real.said, askable),
		tell: (value, at) => real.said.set(value, at)
	};
}
const rows = /* @__PURE__ */ new WeakMap();
const pasts = /* @__PURE__ */ new WeakMap();
/** Says how this value comes from a row, so that it can be found in the history. */
const hasPast = (state, row, from) => void pasts.set(state, {
	row,
	from
});
const pastOf = (state) => pasts.get(state);
/** Says which value of which row this is, so that an explanation can lead to the device. */
function belongsTo(state, row, name) {
	rows.set(state, {
		row,
		state: name
	});
}
const rowOf = (state) => rows.get(state);
/** What people can set of a virtual device, or a value of the home's own. */
const offered = /* @__PURE__ */ new WeakMap();
const offer = (state, claimed) => void offered.set(state[NODE], claimed);
/** Sets this value in the way that people do it, if they can. */
function setByHand$1(value, to) {
	const own = offered.get(value);
	if (own) host().due(own.row, own.order(to));
	return own !== void 0;
}
/** Where others set this value. */
function offeredAs(state) {
	const own = offered.get(state[NODE]);
	return own && {
		row: own.row,
		state: own.state
	};
}
const isVirtual = (state) => offered.has(state[NODE]);
/**
* What the host has to know to keep this state equal to something. A file decides about what it has made itself, and that
* needs no claim. For all others, a virtual device is like a real one: several can want something, and people come first.
*/
function claimOf(state, file) {
	const node = state[NODE];
	if (!node) return void 0;
	const real = reals.get(node);
	if (real) return {
		row: real.row,
		state: real.name,
		order: real.order
	};
	const own = offered.get(node);
	return own && own.file !== file ? own : void 0;
}
// src/ago.ts
const DAY$2 = 864e5;
/** More than a day, so that whoever looks a day ahead always finds something, and the hub only looks it up every 6 hours. */
const AT_ONCE = 108e6;
var Memory = class {
	#row;
	#ms;
	#stretch = new Source(void 0, void 0);
	read = accessor(this.#stretch, readable);
	#isAsked = false;
	constructor(row, ms) {
		this.#row = row;
		this.#ms = ms;
	}
	/** When there should be a new stretch. What was less than a day ago isn't all in the history yet. */
	renewAt({ until }) {
		return until - Math.min(DAY$2, this.#ms / 2) + this.#ms;
	}
	/** Has the hub bring what is needed from now on, unless it's here or on its way. */
	ask() {
		const at = Date.now();
		const stretch = this.#stretch.latest;
		const from = at - this.#ms;
		if (this.#isAsked || stretch && from >= stretch.from && at < this.renewAt(stretch)) return;
		this.#isAsked = true;
		const until = Math.min(from + AT_ONCE, at);
		const id = ++count;
		asked$1.set(id, (rows) => {
			this.#isAsked = false;
			this.#stretch.set({
				from,
				until,
				rows
			});
		});
		host().recall(id, this.#row, from, until);
	}
};
let count = 0;
const asked$1 = /* @__PURE__ */ new Map();
/** What the host found in its history. Empty if there is nothing. */
function recalled(id, rows) {
	const take = asked$1.get(id);
	asked$1.delete(id);
	take?.(rows);
}
const known$1 = /* @__PURE__ */ new WeakMap();
/**
* What a value of a device was this long ago, such as at the same time a week ago:
*
*     // While everyone is away, the lamp goes on and off as usual.
*     keep(sofaLamp.isOn, () => (houseMode() === "Vacation" ? ago(sofaLamp.isOn, "7 days")() : undefined));
*
* It's unknown while the hub looks it up, if the device was offline then, and if there is no history from that time, such
* as in a test. It changes when the value changed then, and `ago(…).ahead("6 h")` knows that before.
*/
function ago(value, time) {
	const node = value[NODE];
	const of = node && pastOf(value);
	if (!of) throw new TypeError("“ago” needs a value of a real device, such as sofaLamp.isOn. Only the hub's history knows what was before.");
	const ms = milliseconds(time);
	let all = known$1.get(node);
	if (!all) known$1.set(node, all = /* @__PURE__ */ new Map());
	let found = all.get(ms);
	if (!found) {
		const memory = new Memory(of.row, ms);
		const alarm = new Alarm();
		const was = () => {
			const stretch = memory.read();
			const at = now$3() - ms;
			if (!stretch || at < stretch.from || at >= stretch.until) {
				memory.ask();
				return unknown;
			}
			const next = stretch.rows.find(([since]) => since > at);
			const renewAt = memory.renewAt(stretch);
			if (now$3() >= renewAt) memory.ask();
			const wakeAt = Math.min(next ? next[0] + ms : 1e400, now$3() < renewAt ? renewAt : stretch.until + ms);
			if (Number.isFinite(wakeAt)) alarm.hasCome(wakeAt);
			const row = stretch.rows.findLast(([since]) => since <= at)?.[1];
			return row?.reachable ? of.from(row) ?? unknown : unknown;
		};
		all.set(ms, found = computed(was, { label: `${node.label ?? "Value"}, ${time} ago` }));
	}
	return found;
}
// src/clock.ts
const MINUTE$1 = 6e4;
const DAY$1 = 1440 * MINUTE$1;
/** What was missed because the hub restarted still happens, but not any later: that was meant for another time. */
const LATE = 10 * MINUTE$1;
/** After a start, devices need a moment until they answer. */
const SETTLES = MINUTE$1 / 2;
const WEEKDAYS = [
	"Sunday",
	"Monday",
	"Tuesday",
	"Wednesday",
	"Thursday",
	"Friday",
	"Saturday"
];
/** In milliseconds after midnight. */
function sinceMidnight(time) {
	const [, hours, minutes] = /^(\d\d?):(\d\d)$/.exec(time) ?? [];
	if (!minutes || Number(hours) > 23 || Number(minutes) > 59) throw new TypeError(`${JSON.stringify(time)} isn't a time of day. Write it like "07:00" or "22:30".`);
	return (Number(hours) * 60 + Number(minutes)) * MINUTE$1;
}
/** What the clocks at home show, as if they were in Greenwich. So the functions of `Date` that begin with `getUTC` say it. */
const shownAt = (at) => at + host().offset(at) * MINUTE$1;
/** When clocks at home will show this. An hour that is left out in spring counts as the one after it. */
function whenShown(shown) {
	const guess = shown - host().offset(shown) * MINUTE$1;
	return shown - host().offset(guess) * MINUTE$1;
}
const midnight = (shown) => Math.floor(shown / DAY$1) * DAY$1;
/** The next time that the clocks at home show this time of day. */
function next(time, after) {
	const today = midnight(shownAt(after));
	for (let day = 0;; day++) {
		const found = whenShown(today + day * DAY$1 + time);
		if (found > after) return found;
	}
}
/** The last time that the clocks at home showed this time of day, in milliseconds after midnight. Now counts. */
function last$1(time, until) {
	const today = midnight(shownAt(until));
	for (let day = 0;; day--) {
		const found = whenShown(today + day * DAY$1 + time);
		if (found <= until) return found;
	}
}
/** The next time that the clocks at home show this. */
const nextTime = (time) => next(sinceMidnight(time), Date.now());
/** Something that happens at moments that can be worked out. */
var Moments = class extends Happening {
	kind = "every";
	from = [];
	#next;
	#isAboutPlace;
	constructor(label, next, isAboutPlace = false) {
		super(label);
		this.#next = next;
		this.#isAboutPlace = isAboutPlace;
	}
	nextAt() {
		return this.#next(Date.now());
	}
	listen(listener, past) {
		let timer;
		let isOver = false;
		const start = Date.now();
		const plan = (after) => {
			timer?.stop();
			const at = this.#next(after);
			timer = new Timer(at !== void 0 && at <= start ? SETTLES : (at ?? after + DAY$1) - Date.now(), () => {
				const until = Math.max(Date.now(), at ?? 0);
				plan(until);
				if (isOver || at === void 0) return;
				past?.note(until);
				listener.hear([]);
				settle();
			});
		};
		if (past && past.until === void 0) past.note(start);
		plan(Math.min(start, Math.max(past?.until ?? start, start - LATE)));
		const moved = this.#isAboutPlace ? placeChanged(() => plan(Date.now())) : void 0;
		return { stop() {
			isOver = true;
			timer?.stop();
			moved?.stop();
			past?.note(void 0);
		} };
	}
};
/** Happens every day at this time: `whenever(at("07:00"), …)`. */
function at(time, { on } = {}) {
	const ms = sinceMidnight(time);
	const isWanted = (moment) => !on || on.includes(WEEKDAYS[new Date(shownAt(moment)).getUTCDay()]);
	if (on && !on.length) throw new TypeError("This needs at least one day.");
	const find = (after) => {
		let found = next(ms, after);
		while (!isWanted(found)) found = next(ms, found);
		return found;
	};
	return new Moments(!on || WEEKDAYS.every((day) => on.includes(day)) ? `Every day at ${time}` : `${time}, ${inWords$1(on)}`, find);
}
/** Days of the week in a few words, such as `Monday to Friday, Sunday`. */
function inWords$1(days) {
	const runs = [];
	let run;
	for (const day of [...WEEKDAYS.slice(1), WEEKDAYS[0]]) if (!days.includes(day)) run = void 0;
	else if (run) run.push(day);
	else runs.push(run = [day]);
	return runs.flatMap((run) => run.length > 2 ? [`${run[0]} to ${run.at(-1)}`] : run).join(", ");
}
/** One value for each time span that people ask for. */
const spans = /* @__PURE__ */ new Map();
const time = {
	/**
	* Whether it's between these two times of day at home, also over midnight:
	*
	*     const isNight = computed(() => time.isBetween("23:00", "06:00"));
	*/
	isBetween(from, to) {
		const key = `${from} ${to}`;
		let found = spans.get(key);
		if (!found) {
			const [begins, ends] = [sinceMidnight(from), sinceMidnight(to)];
			const alarm = new Alarm();
			found = computed(() => {
				const at = now$3();
				const [begin, end] = [next(begins, at), next(ends, at)];
				alarm.hasCome(Math.min(begin, end));
				return end < begin;
			}, { label: `Between ${from} and ${to}` });
			spans.set(key, found);
		}
		return found();
	},
	/** The day of the week at home. */
	weekday() {
		return today();
	},
	isWeekend() {
		return ["Saturday", "Sunday"].includes(today());
	}
};
const dayAlarm = new Alarm();
const today = computed(() => {
	const at = now$3();
	dayAlarm.hasCome(next(0, at));
	return WEEKDAYS[new Date(shownAt(at)).getUTCDay()];
}, { label: "Day of the week" });
/** Where the home is, if that is known. The host sets it. */
const place = observable(void 0);
var PlaceWatcher = class extends ValueWatcher {
	#moved;
	constructor(moved) {
		super(valueOf(place));
		this.#moved = moved;
	}
	see() {
		this.#moved();
	}
};
const placeChanged = (moved) => new PlaceWatcher(moved);
const RADIANS = Math.PI / 180;
/** How many degrees the middle of the sun is over the horizon. Right to a tenth of a degree, which is half a minute. */
function heightOfSun(at, latitude, longitude) {
	const days = at / DAY$1 + 2440587.5 - 2451545;
	const anomaly = (357.529 + .98560028 * days) * RADIANS;
	const along = (280.459 + .98564736 * days + 1.915 * Math.sin(anomaly) + .02 * Math.sin(2 * anomaly)) * RADIANS;
	const tilt = (23.439 - 36e-8 * days) * RADIANS;
	const ascension = Math.atan2(Math.cos(tilt) * Math.sin(along), Math.cos(along));
	const declination = Math.asin(Math.sin(tilt) * Math.sin(along));
	const hour = (280.46061837 + 360.98564736629 * days + longitude) * RADIANS - ascension;
	const wide = latitude * RADIANS;
	return Math.asin(Math.sin(wide) * Math.sin(declination) + Math.cos(wide) * Math.cos(declination) * Math.cos(hour)) / RADIANS;
}
/** When the upper edge of the sun is at the horizon, because the air bends its light and it isn't a point. */
const HORIZON = -.833;
const STEP$1 = 5 * MINUTE$1;
/** When the sun passes this height next, going up or down. Undefined if it doesn't within a day. */
function passes(height, after, isRising) {
	const home = untracked(place);
	if (!home) return void 0;
	const isOver = (at) => heightOfSun(at, home.latitude, home.longitude) > height;
	let was = isOver(after);
	for (let from = after; from < after + DAY$1 + STEP$1; from += STEP$1) {
		const is = isOver(from + STEP$1);
		if (is === was) continue;
		was = is;
		if (isRising !== void 0 && isRising !== is) continue;
		let [before, behind] = [from, from + STEP$1];
		while (behind - before > 1e3) {
			const middle = (before + behind) / 2;
			if (isOver(middle) === is) behind = middle;
			else before = middle;
		}
		return Math.ceil(behind);
	}
}
const heights = /* @__PURE__ */ new Map();
function isOver(height) {
	let found = heights.get(height);
	if (!found) {
		const alarm = new Alarm();
		found = computed(() => {
			const home = place();
			if (!home) throw new Error("The hub doesn't know where the home is. Set the address in the settings first.");
			const at = now$3();
			alarm.hasCome(passes(height, at) ?? at + DAY$1);
			return heightOfSun(at, home.latitude, home.longitude) > height;
		}, { label: height === HORIZON ? "The sun is up" : `The sun is above ${height}°` });
		heights.set(height, found);
	}
	return found();
}
/** The sun at home. */
const sun = {
	isUp: () => isOver(HORIZON),
	isDown: () => !isOver(HORIZON),
	/** Whether it's lower than this many degrees. At -6 it's too dark outside to read, and at 0 it has just set. */
	isBelow: (degrees) => !isOver(degrees),
	/** Happens each morning when it comes up. */
	rises: new Moments("Sunrise", (after) => passes(HORIZON, after, true), true),
	/** Happens each evening when it goes down. */
	sets: new Moments("Sunset", (after) => passes(HORIZON, after, false), true)
};
// src/electricity.ts
/** What the hub knows, in the order of the time. */
const prices = observable([]);
function setElectricity(to) {
	setCurrency(to.currency);
	prices.set(to.prices);
}
/** What it cost until then, for a test that changes the rest. */
const pricesUntil = (at) => untracked(prices).filter(({ from }) => from < at).map((span) => ({
	...span,
	until: Math.min(span.until, at)
}));
const MINUTE = 6e4;
/** Prices can change every 15 minutes. That's too often for what is switched on and off by them. */
const HOUR$1 = 60 * MINUTE;
/** A machine that runs in one go may begin at each of these. */
const STEP = 15 * MINUTE;
/** What it costs on average in this time. Undefined if nobody knows it for all of it. */
function average(all, { from, until }) {
	let [sum, known] = [0, 0];
	for (const one of all) {
		const time = Math.min(one.until, until) - Math.max(one.from, from);
		if (time <= 0) continue;
		sum += one.price * time;
		known += time;
	}
	return known > 0 && known >= until - from ? sum / known : void 0;
}
/** The hours in this time. The first and the last one can be shorter, because the clock also shows when a price begins. */
function hoursOf({ from, until }) {
	const all = [];
	for (let begin = from; begin < until;) {
		const end = Math.min((Math.floor(begin / HOUR$1) + 1) * HOUR$1, until);
		all.push({
			from: begin,
			until: end
		});
		begin = end;
	}
	return all;
}
const lengthOf = (spans) => spans.reduce((sum, { from, until }) => sum + until - from, 0);
/** The cheapest hours that are this long together, and the earliest ones of those that cost the same. */
function cheapestHours(all, within, time) {
	const hours = hoursOf(within).map((hour) => ({
		...hour,
		price: average(all, hour) ?? 1e400
	}));
	hours.sort((one, other) => one.price - other.price || one.from - other.from);
	const chosen = [];
	let left = time;
	for (const { from, until } of hours) {
		if (left <= 0) break;
		const end = Math.min(until, from + left);
		chosen.push({
			from,
			until: end
		});
		left -= end - from;
	}
	return chosen;
}
/** The cheapest time that is this long in one go. */
function cheapestInOneGo(all, { from, until }, time) {
	let best;
	for (let begin = from; begin + time <= until; begin = (Math.floor(begin / STEP) + 1) * STEP) {
		const span = {
			from: begin,
			until: begin + time
		};
		const price = average(all, span) ?? 1e400;
		if (!best || price < best.price) best = {
			...span,
			price
		};
	}
	return [best ?? {
		from,
		until
	}];
}
/** One alarm for both, because they change at the same time. */
const priceAlarm = new Alarm();
const price = computed((() => {
	const at = now$3();
	const span = prices().find(({ until }) => at < until);
	if (!span) return unknown;
	const isNow = span.from <= at;
	priceAlarm.hasCome(isNow ? span.until : span.from);
	return isNow ? perKilowattHour(span.price) : unknown;
}), { label: "Price of electricity" });
/** So many hours of a day can be cheap, and as many can be expensive. More of them only if they cost the same. */
const MOST_HOURS = 6;
/** And each of them has to differ by this much from the day's average. */
const MUCH = .1;
/** How the hour that has this moment compares with the rest of its day: -1 is cheap, and 1 is expensive. */
function levelAt(all, at) {
	const hours = hoursOf({
		from: last$1(0, at),
		until: next(0, at)
	});
	const price = average(all, hours.find(({ until }) => at < until));
	if (price === void 0) return void 0;
	const known = hours.map((hour) => average(all, hour)).filter((one) => one !== void 0);
	const usual = known.reduce((sum, one) => sum + one, 0) / known.length;
	if (Math.abs(price - usual) < Math.abs(usual) * MUCH || price === usual) return 0;
	const side = price < usual ? -1 : 1;
	return known.filter((one) => (one - price) * side > 0).length < MOST_HOURS ? side : 0;
}
/** A day doesn't begin with a full hour everywhere. */
const nextHour = (at) => Math.min((Math.floor(at / HOUR$1) + 1) * HOUR$1, next(0, at));
const levelAlarm = new Alarm();
const level$1 = computed((() => {
	const at = now$3();
	levelAlarm.hasCome(nextHour(at));
	return levelAt(prices(), at) ?? unknown;
}), { label: "Level of the price" });
/** So many hours before it gets expensive. Most of the warmth is still there when it does. */
const SOON = 2;
const soonAlarm = new Alarm();
const isExpensiveSoon = computed(() => {
	const at = now$3();
	const comes = nextHour(at);
	soonAlarm.hasCome(comes);
	if (level$1.ifUnknown(0) > 0) return false;
	return Array.from({ length: SOON }, (_, hour) => levelAt(prices(), comes + hour * HOUR$1)).some((level) => (level ?? 0) > 0);
}, { label: "Electricity gets expensive soon" });
/** One value for each of the times that people ask for. */
const asked = /* @__PURE__ */ new Map();
function amongCheapest(time, from, until, inOneGo, label) {
	const alarm = new Alarm();
	/** What was chosen for the time that begins then. New prices only change what is still to come. */
	const plans = /* @__PURE__ */ new Map();
	const choose = (all, span, at) => {
		const before = plans.get(span.from);
		if (before?.of === all) return before.chosen;
		const over = (before?.chosen ?? []).filter((one) => one.from < at);
		const find = inOneGo ? cheapestInOneGo : cheapestHours;
		let chosen;
		if (!before) chosen = find(all, span, time);
		else if (inOneGo && over.length) chosen = over;
		else {
			const done = over.map((one) => ({
				...one,
				until: Math.min(one.until, at)
			}));
			const left = time - lengthOf(done);
			chosen = left > 0 ? [...done, ...find(all, {
				from: at,
				until: span.until
			}, left)] : done;
		}
		for (const [begin, { end }] of plans) if (end <= Date.now()) plans.delete(begin);
		plans.set(span.from, {
			end: span.until,
			of: all,
			chosen
		});
		return chosen;
	};
	return computed(() => {
		const at = now$3();
		const begin = last$1(from, at);
		const end = next(until, begin);
		const again = next(from, at);
		const chosen = at < end ? choose(prices(), {
			from: begin,
			until: end
		}, at) : [];
		const changes = chosen.flatMap((one) => [one.from, one.until]).filter((change) => change > at);
		alarm.hasCome(Math.min(again, ...changes));
		return chosen.some((one) => one.from <= at && at < one.until);
	}, { label });
}
/**
* What electricity costs at home, with the grid fee and all taxes. Somebody has to say in Smart home > Electricity what the
* home pays. The prices of a day are known from the afternoon before:
*
*     keep(hotWater.isOn, () => electricity.isAmongCheapest("4 h", { from: "22:00", until: "06:00" }));
*/
const electricity = {
	/** What a kilowatt-hour costs now. Unknown while the hub doesn't know it. */
	price,
	/** Whether this hour is at least 10% cheaper than the day's average, and fewer than six hours of the day are cheaper. */
	isCheap: computed(() => level$1() < 0, { label: "Electricity is cheap" }),
	/** Whether this hour is at least 10% above the day's average, and fewer than six hours of the day are more expensive. */
	isExpensive: computed(() => level$1() > 0, { label: "Electricity is expensive" }),
	/** Whether it isn't expensive yet, but will be within the next two hours. */
	isExpensiveSoon,
	/**
	* Whether it's now one of the cheapest hours, which are this long together. Each day has as many of them, also while nobody
	* knows the prices. Then they are the first ones, so that the water still gets warm.
	*/
	isAmongCheapest(time, { from = "00:00", until = from, inOneGo = false } = {}) {
		const key = `${time} ${from} ${until} ${inOneGo}`;
		let found = asked.get(key);
		if (!found) {
			const label = `The cheapest ${time} from ${from} until ${until}`;
			const length = milliseconds(time);
			if (length <= 0) throw new RangeError("This needs a time that is longer than nothing.");
			found = amongCheapest(length, sinceMidnight(from), sinceMidnight(until), inOneGo, label);
			asked.set(key, found);
		}
		return found();
	}
};
// src/later.ts
const RANKS = [
	"high",
	void 0,
	"low"
];
const isSomething = (wish) => wish !== void 0 && wish !== unknown && !(wish instanceof Failure);
/** Nobody plans more than this for one value, so this many are a mistake in the code. */
const MOST$1 = 100;
/** What is known about the future of one value. */
var Later = class {
	#value;
	/** In the order of the time. */
	#plans = new Source([], void 0);
	#keepers = new Source([], void 0);
	/** What the first of them wants that wants something. */
	#wish = new Derived(() => look(this.#keepers).map(({ wanted }) => look(wanted)).find(isSomething), void 0);
	#timer;
	constructor(value) {
		this.#value = value;
	}
	/** As a value that others can depend on. */
	get plans() {
		return this.#plans;
	}
	get #known() {
		return this.#plans.latest;
	}
	/** At the same time, the newer one counts. */
	add(plan) {
		const others = this.#known.filter(({ at }) => at !== plan.at);
		if (others.length >= MOST$1) throw new RangeError(`There are ${MOST$1} plans for this already. Cancel them before you plan more.`);
		this.set([...others, plan].sort((one, other) => one.at - other.at));
	}
	/** The one at this time, or all. */
	cancel(at) {
		this.set(at === void 0 ? [] : this.#known.filter((plan) => plan.at !== at));
	}
	set(plans) {
		this.#timer?.stop();
		this.#timer = void 0;
		this.#plans.set(plans);
		savers.get(this.#value)?.(plans.length ? plans.map(({ at, value }) => ({
			at,
			value: pack(value)
		})) : void 0);
		const [first] = plans;
		if (!first) return;
		this.#timer = new Timer(Math.max(0, first.at - Date.now()), () => {
			enqueue(() => {
				const due = this.#known.filter(({ at }) => at <= Math.max(Date.now(), first.at)).at(-1);
				this.set(this.#known.filter(({ at }) => at > due.at));
				if (!setByHand$1(this.#value, due.value)) this.#value.set(due.value);
			});
			settle();
		});
	}
	keptBy(keeper) {
		const change = (keepers) => this.#keepers.set([...keepers].sort((one, other) => RANKS.indexOf(one.priority) - RANKS.indexOf(other.priority)));
		change([...this.#keepers.latest, keeper]);
		return { stop: () => change(this.#keepers.latest.filter((one) => one !== keeper)) };
	}
	/**
	* What is now stays until a plan is due or a rule wants something else. Until then, it may be what somebody has set by
	* hand, which also holds until the next change.
	*/
	ahead(content, foresight) {
		const due = foresight.look(this.#plans).filter(({ at }) => foresight.comes(at)).at(-1);
		const wish = foresight.look(this.#wish);
		const [last, lastWish] = [foresight.last(this.#value), foresight.last(this.#wish)];
		if (!last) return due ? due.value : content;
		if (due && last.at < due.at) return due.value;
		return isSomething(wish) && lastWish && !same(wish, lastWish.content) ? wish : last.content;
	}
	stop() {
		this.#timer?.stop();
	}
};
const laters = /* @__PURE__ */ new WeakMap();
const savers = /* @__PURE__ */ new WeakMap();
/** Everything about the future of this value, which begins to be known with this. */
function laterOf(value) {
	let found = laters.get(value);
	if (!found) laters.set(value, found = new Later(value));
	return found;
}
/** Whoever looks ahead at this value counts with what is known, and hears of plans and rules that come later. */
function looksAhead(value) {
	value.ahead = (content, foresight) => laterOf(value).ahead(content, foresight);
}
/** Goes on with what was planned before the last restart, and keeps what is planned from now on over the next one. */
function goOn(value, was, fits, save) {
	savers.set(value, save);
	const fitting = (Array.isArray(was) ? was : []).map(({ at, value }) => ({
		at,
		value: unpack(value)
	})).filter(({ value }) => value !== void 0 && fits(value));
	if (fitting.length) laterOf(value).set(fitting);
	else if (was !== void 0) save(void 0);
	return { stop: () => laters.get(value)?.stop() };
}
// src/keep.ts
const MOST_IN_A_ROW = 1e3;
/** Of what it will want, so much is enough to know which of several rules decides next. */
const CHANGES_AHEAD = 6;
const DAY = milliseconds("24 h");
function howLong(byHand) {
	if (byHand === "next change") return byHand;
	if (byHand.includes(" ")) return milliseconds(byHand);
	sinceMidnight(byHand);
	return byHand;
}
let claims = 0;
var OwnKeep = class {
	label;
	/** What it sets. */
	state;
	wanted;
	/** What the host knows it by, if it decides about a real device. */
	claim;
	#watcher;
	#letGo;
	/** Others who look ahead count with this. */
	#ahead;
	/** Tells the host what this will want. */
	#comes;
	priority;
	#outer = currentRun();
	#file = currentFile();
	constructor(state, wanted, { label, byHand, priority, failSafe }) {
		refuseInComputed("keep");
		this.label = label;
		this.state = state;
		this.priority = priority;
		this.wanted = valueOf(wanted) ?? new Derived(wanted, label);
		const claim = claimOf(state, this.#file?.name);
		const at = fileAt((/* @__PURE__ */ new Error()).stack);
		let tell;
		if (priority && !claim) throw new Error("priority is not for what this file makes itself");
		if (failSafe && (claim?.state !== "isOn" || isVirtual(state))) throw new Error("failSafe is only for the isOn of a device that is not virtual");
		if (claim) {
			const id = this.claim = ++claims;
			const of = {
				file: this.#file?.name ?? "",
				...at && { at },
				row: claim.row,
				state: claim.state,
				...byHand && { byHand: howLong(byHand) },
				...priority && { priority },
				...failSafe && { failSafe }
			};
			tell = (value, isKnown) => host().claim(id, of, !isKnown ? void 0 : value === void 0 ? null : claim.order(value));
			this.#letGo = () => host().letGo(id);
			if (host().comes) {
				const changes = changesOf(this.wanted, DAY, CHANGES_AHEAD);
				const coming = () => changes().map(({ at, value }) => ({
					at,
					wanted: value === void 0 ? null : claim.order(value)
				}));
				let isNone = true;
				this.#comes = new Watcher(new Derived(coming, void 0), (known) => {
					const all = known ?? [];
					if (!isNone || all.length) host().comes(id, all);
					isNone = !all.length;
				});
			}
		} else {
			tell = (value) => value !== void 0 && state.set(value);
			this.#letGo = () => {};
		}
		this.#watcher = new Watcher(this.wanted, tell);
		const node = valueOf(state);
		if ("setAt" in state && node instanceof Source) this.#ahead = laterOf(node).keptBy(this);
		this.#outer?.add(this);
		this.#file?.follow(this, at);
		enqueue(() => {
			this.#watcher.start();
			this.#comes?.start();
		});
		settle();
	}
	cancel() {
		this.#watcher.stop();
		this.#comes?.stop();
		this.#ahead?.stop();
		this.#letGo();
		this.#outer?.remove(this);
		this.#file?.unfollow(this);
	}
	[Symbol.dispose]() {
		this.cancel();
	}
};
var Watcher = class extends ValueWatcher {
	#tell;
	#isOver = false;
	#change = 0;
	#inARow = 0;
	constructor(value, tell) {
		super(value);
		this.#tell = tell;
	}
	start() {
		if (!this.#isOver) this.look();
	}
	see(now) {
		if (this.#change !== change) [this.#change, this.#inARow] = [change, 0];
		if (++this.#inARow > MOST_IN_A_ROW) return report(/* @__PURE__ */ new Error("What is kept changes what it depends on, so it was stopped until the next change."));
		if (now instanceof Failure) report(now.error);
		this.#tell(this.value.isGood ? now : void 0, this.value.isGood);
	}
	stop() {
		this.#isOver = true;
		super.stop();
	}
};
/**
* Keeps a state of a device equal to something else:
*
*     keep(lamp.isOn, () => hall.hasMotion() && sun.isDown());
*
* The device is told each time that the result changes. What somebody sets by hand comes first: it stays until the result is
* the same or `undefined`, or until a time, see `byHand`. While the result is unknown or `undefined`, the device stays as it
* is. If it wasn't reachable, it's told when it's back.
*/
function keep(state, wanted, options = {}) {
	return new OwnKeep(state, wanted, options);
}
// src/early.ts
/** Nothing is learned yet. Most rooms are faster than that. */
const CAREFUL = {
	gain: 1,
	loss: 0
};
const HOUR = 36e5;
/** Never earlier than this, also if a room can't get so warm. */
const MOST = 12 * HOUR;
/** So close a room gets to the temperature that it would have in the end, if it isn't enough. */
const CLOSE = .5;
const signOf = (work) => work === "heat" ? 1 : -1;
/** How warm a room gets in the end if everything works as much as it can. Undefined if nobody knows. */
const endOf = (work, { gain, loss }, outside) => outside === void 0 || loss <= 0 ? void 0 : outside + signOf(work) * gain / loss;
/** In how many hours a room gets from one temperature to the other, or as close as it can. */
function hours$1(work, from, to, speed, outside) {
	const sign = signOf(work);
	const missing = (to - from) * sign;
	if (missing <= 0) return 0;
	const end = endOf(work, speed, outside);
	const careful = missing / CAREFUL.gain;
	if (end === void 0) return speed.gain > 0 ? missing / speed.gain : careful;
	const inHours = (to) => Math.log((end - from) / (end - to)) / speed.loss;
	const near = end - sign * CLOSE;
	if ((near - to) * sign >= 0) return inHours(to);
	return (near - from) * sign > 0 ? Math.max(careful, inHours(near)) : careful;
}
/** Says whether the target is another one than it was last time, and not because that was planned: somebody has set it. */
function setByHand(target) {
	const ahead = target.ahead("24 h");
	let before = [];
	let last;
	return () => {
		const [is, changes] = [target.ifUnknown(void 0), ahead()];
		const isPlanned = !is || !last || is.equals(last) || before.some(({ at, value }) => at <= now$3() && value.equals(is));
		[before, last] = [changes, is];
		return !isPlanned;
	};
}
/** Looks at what a room should be later, and begins in time. */
var EarlyStart = class {
	#learned = new Source({}, void 0);
	/** What the room gets ready for next. */
	next;
	/** Undefined while nothing is heated or cooled. */
	pace;
	constructor({ work, temperature, target }) {
		const alarm = new Alarm();
		const ahead = target.ahead("24 h");
		const learned = accessor(this.#learned, readable);
		const isSet = setByHand(target);
		let begun;
		/** Somebody has set another target by hand in the meantime, so they don't want it. */
		let refused;
		const next = () => {
			const [does, is, wanted] = [
				work(),
				temperature.ifUnknown(void 0),
				target.ifUnknown(void 0)
			];
			const [changes, isByHand] = [ahead(), isSet()];
			if (begun && (!changes.some(({ at }) => at === begun.at) || !does)) begun = void 0;
			if (begun && isByHand) [refused, begun] = [begun.at, void 0];
			if (!does || !is || !wanted) return void 0;
			const { [does]: speed = CAREFUL, outside } = learned();
			const sign = signOf(does);
			let first;
			let wakes = 1e400;
			for (const [index, { at, value }] of changes.entries()) {
				if (at === refused || (value.celsius - wanted.celsius) * sign <= 0) continue;
				const starts = begun?.at === at ? begun.starts : at - Math.min(MOST, hours$1(does, is.celsius, value.celsius, speed, outside) * HOUR);
				if (starts <= now$3()) {
					begun ??= {
						at,
						starts
					};
					return {
						at,
						target: value,
						starts,
						hasBegun: true
					};
				}
				wakes = Math.min(wakes, starts);
				if (!index) first = {
					at,
					target: value,
					starts,
					hasBegun: false
				};
			}
			if (wakes < 1e400) alarm.hasCome(wakes);
			return first;
		};
		this.next = accessor(new Derived(next, void 0, true), readable);
		this.pace = () => {
			const [does, is] = [work(), temperature.ifUnknown(void 0)];
			if (!does || !is) return void 0;
			const { [does]: speed = CAREFUL, outside } = learned();
			const sign = signOf(does);
			const perHour = Math.max(0, speed.gain - (outside === void 0 ? 0 : speed.loss * (is.celsius - outside) * sign));
			const end = endOf(does, speed, outside);
			return {
				work: does,
				perHour,
				...end !== void 0 && { most: end - sign * CLOSE },
				isLearned: speed !== CAREFUL
			};
		};
	}
	learn(what) {
		this.#learned.set(what ?? {});
	}
};
const all = /* @__PURE__ */ new WeakMap();
const byRow = /* @__PURE__ */ new Map();
const startsEarly = (device, early) => void all.set(device, early);
const earlyOf = (device) => all.get(device);
/** The hub knows a device by its row, until that is withdrawn. */
function hasRow(device, row) {
	const early = all.get(device);
	if (early) byRow.set(row, early);
	return () => void byRow.delete(row);
}
/** The hub has learned something about a room. */
const learned = (row, what) => byRow.get(row)?.learn(what ?? void 0);
// src/presence.ts
const last = new Source(void 0, void 0);
const readLast = accessor(last, readable);
/** The sensors that see motion right now, by their keys. */
const moving = new Source(/* @__PURE__ */ new Map(), void 0);
const readMoving = accessor(moving, readable);
const note = (sign) => {
	if (sign.at >= Math.min(last.latest?.at ?? 0, Date.now())) last.set(sign);
};
/** What the value of a device shows, as it is told one after the other. Nobody was seen while it was away. */
function witness(key, device, by, isNotSomeone) {
	let before;
	return (value, at) => {
		const was = before;
		before = value ?? before;
		if (by === "change") {
			if (value !== void 0 && was !== void 0 && value !== was) note({
				device,
				at
			});
			return;
		}
		const all = moving.latest;
		if (value ? all.has(key) || was === true || isNotSomeone() : !all.has(key)) return;
		const next = new Map(all);
		if (value) next.set(key, {
			device,
			at
		});
		else next.delete(key);
		if (value === false) note({
			device,
			at
		});
		moving.set(next);
	};
}
/** Someone has done something at a device, such as pressed a button. */
const didSomething = (device) => note({
	device,
	at: Date.now()
});
const within = /* @__PURE__ */ new Map();
/**
* Signs of someone in the house: motion, a door or window that was opened or closed, or a button that was pressed. Motion
* while a robot vacuum runs doesn't count.
*/
const presence = {
	/**
	* Whether someone was noticed in this time. If not, they may still be there, such as asleep:
	*
	*     const isAway = () => houseMode() === "Vacation" && presence.someoneNoticedWithin("1 h")();
	*     whenever(isAway, () => tell("everyone", "Someone is in the house"), { label: "Someone is there during the vacation" });
	*/
	someoneNoticedWithin(time) {
		const ms = milliseconds(time);
		let found = within.get(ms);
		if (!found) {
			const alarm = new Alarm();
			const isNoticed = () => {
				hearOfAll();
				if (readMoving().size) return true;
				const sign = readLast();
				return sign !== void 0 && !alarm.hasCome(sign.at + ms);
			};
			within.set(ms, found = computed(isNoticed, { label: `Someone noticed within ${time}` }));
		}
		return found;
	},
	/** The last sign, or one that goes on. Unknown until there is one, also after a restart of the hub. */
	lastSign: computed((() => {
		hearOfAll();
		const sign = [...readMoving().values()].at(-1) ?? readLast();
		return sign ? {
			device: sign.device(),
			at: new Date(sign.at)
		} : unknown;
	}), { label: "Last sign of someone" })
};
// src/words.ts
/** What people read instead of a name in code, such as `Target temperature` for `targetTemperature`. */
function wordsOf(name) {
	const words = name.replace(/([\p{Ll}\d])(\p{Lu})/gu, "$1 $2").replaceAll("_", " ").toLowerCase();
	return words.charAt(0).toUpperCase() + words.slice(1);
}
const camelCase = (words) => {
	return words.normalize("NFC").split(/[^\p{L}\p{N}]+/u).filter(Boolean).map((part, index) => {
		const small = part === part.toUpperCase() ? part.toLowerCase() : part;
		return index ? small.charAt(0).toUpperCase() + small.slice(1) : small.charAt(0).toLowerCase() + small.slice(1);
	}).join("");
};
// src/rooms.ts
const layout = new Source({
	floors: [],
	rooms: [],
	places: {}
}, void 0);
const now$2 = accessor(layout, readable);
function arrange(next) {
	layout.set(next);
}
/** A room of the home. Rules get it by its name: `import { bedroom } from "rooms"`. */
var Room = class {
	#as;
	/** All devices in it: `bedroom.devices.of(Light)`. */
	devices;
	constructor(as) {
		this.#as = as;
		this.devices = among((device) => device.room === this);
	}
	get #now() {
		return now$2().rooms.find((room) => room.as === this.#as);
	}
	/** What people call it. */
	get name() {
		return this.#now?.name ?? wordsOf(this.#as);
	}
	/** The floor that it's on, if somebody has said so. */
	get floor() {
		const floor = now$2().floors.find(({ id }) => id === this.#now?.floor);
		return floor && floorAs(floor.as);
	}
};
/** A floor of the home. Rules get it by its name: `import { upstairs } from "floors"`. */
var Floor = class {
	#as;
	/** All devices in its rooms: `upstairs.devices.of(Light)`. */
	devices;
	constructor(as) {
		this.#as = as;
		this.devices = among((device) => device.room?.floor === this);
	}
	/** What people call it. */
	get name() {
		return now$2().floors.find(({ as }) => as === this.#as)?.name ?? wordsOf(this.#as);
	}
	get rooms() {
		return now$2().rooms.map(({ as }) => roomAs(as)).filter((room) => room.floor === this);
	}
};
const rooms = /* @__PURE__ */ new Map();
const floors = /* @__PURE__ */ new Map();
/** The room with this name in code. One that was removed is there all the same, without any devices. */
function roomAs(name) {
	let room = rooms.get(name);
	if (!room) rooms.set(name, room = new Room(name));
	return room;
}
function floorAs(name) {
	let floor = floors.get(name);
	if (!floor) floors.set(name, floor = new Floor(name));
	return floor;
}
/** The keys of the parts that a device object stands for. */
const keys = /* @__PURE__ */ new WeakMap();
/** Where the code of a virtual device says that it belongs. */
const said = /* @__PURE__ */ new WeakMap();
const hasKeys = (device, its) => void keys.set(device, its);
const keysOf = (device) => keys.get(device) ?? [];
const belongsIn = (device, room) => void said.set(device, room);
/** The id of that room, if it is still there. */
const saidRoom = (device) => {
	const room = said.get(device);
	return room && now$2().rooms.find(({ as }) => roomAs(as) === room)?.id;
};
function roomOf(device) {
	const { rooms, places } = now$2();
	for (const key of keys.get(device) ?? []) {
		const room = Object.hasOwn(places, key) && rooms.find(({ id }) => id === places[key]);
		if (room) return roomAs(room.as);
	}
	return said.get(device);
}
// src/table.ts
const traitsOf = ({ kind, what, unit, can, careful, is_on, details }) => ({
	kind,
	what,
	unit,
	can,
	careful,
	isOnOrOff: is_on !== void 0,
	hasPower: details.power !== void 0,
	hasBattery: details.battery !== void 0
});
const nameOf = (act) => typeof act === "string" ? act : act.do;
const property = (property) => property;
/** Yes or no, with a word for each. */
const yesOrNo = (yes, no, isTurned = false) => ({
	from: (row) => row.is_on === void 0 ? void 0 : row.is_on !== isTurned,
	into(row, value) {
		row.is_on = value !== isTurned;
		row.state = value ? yes : no;
	}
});
const isOn = property({
	...yesOrNo("on", "off"),
	order: (value) => ({ do: value ? "on" : "off" }),
	can: ["on", "off"],
	take: ({ do: name }) => name === "on" ? true : name === "off" ? false : void 0
});
const level = property({
	from: ({ level }) => level === void 0 ? void 0 : percent(level),
	into(row, value) {
		row.level = value.value;
	},
	order: (value) => ({
		do: "level",
		to: value.value
	}),
	can: ["level"],
	take: ({ do: name, to: value }) => name === "level" ? percent(Number(value)) : void 0
});
const degreesOf = (number, { unit }) => number === void 0 ? void 0 : unit === "°F" ? fahrenheit(number) : celsius(number);
/** A virtual device says it in °C, and a real one in what it has always said it in. */
const inUnitOf = (row, value) => (row.unit ??= "°C") === "°F" ? value.fahrenheit : value.celsius;
const temperature = property({
	from: (row) => degreesOf(row.value, row),
	into(row, value) {
		row.value = inUnitOf(row, value);
	}
});
const targetTemperature = property({
	from: (row) => degreesOf(row.target, row),
	into(row, value) {
		row.target = inUnitOf(row, value);
	},
	order: (value, row) => ({
		do: "target",
		to: row.unit === "°F" ? value.fahrenheit : value.celsius
	}),
	can: ["target"],
	take: ({ do: name, to: value }) => name === "target" ? celsius(Number(value)) : void 0
});
/** Which devices do the work right now, by what people call them. */
const through = property({
	from: () => void 0,
	into(row, value) {
		row.details.through = [...row.details.through ?? [], ...value];
	}
});
const does = (states, idle) => ({
	from: ({ state }) => state === void 0 ? void 0 : states.includes(state),
	into(row, value) {
		row.state = value ? states[0] : idle;
		row.is_on = true;
	}
});
/** One that does neither is only idle. */
const isCooling = {
	...does(["cooling"], "idle"),
	into(row, value) {
		if (value) row.state = "cooling";
	}
};
const power = property({
	from: ({ details }) => details.power === void 0 ? void 0 : watts(details.power),
	into(row, value) {
		row.details.power = value.watts;
	}
});
const battery = property({
	from: ({ details }) => details.battery === void 0 ? void 0 : percent(details.battery),
	into(row, value) {
		row.details.battery = value.value;
	}
});
const whiteness = property({
	from: ({ details }) => details.warmth === void 0 ? void 0 : kelvin(details.warmth),
	into(row, value) {
		row.details.warmth = value.kelvin;
	},
	order: (value) => ({
		do: "warmth",
		to: value.kelvin
	}),
	can: ["warmth"],
	take: ({ do: name, to: value }) => name === "warmth" ? kelvin(Number(value)) : void 0
});
const colorOf = property({
	from: ({ details }) => details.color === void 0 ? void 0 : color(details.color),
	into(row, value) {
		row.details.color = value.hex;
	},
	order: (value) => ({
		do: "color",
		to: value.hex
	}),
	can: ["color"],
	take: ({ do: name, to: value }) => name === "color" ? color(String(value)) : void 0
});
const mode = property({
	from: ({ mode }) => mode,
	into(row, value) {
		row.mode = value;
	},
	order: (value) => ({
		do: "mode",
		to: value
	}),
	can: ["mode"],
	take: ({ do: name, to: value }) => name === "mode" ? String(value) : void 0
});
/** A TV that is on says more than that about itself, such as that it plays. */
const isTurnedOn = {
	...isOn,
	into(row, value) {
		row.is_on = value;
		if (!value) row.state = "off";
	}
};
const isMuted = property({
	from: ({ details }) => details.is_muted,
	into(row, value) {
		row.details.is_muted = value;
	},
	order: (value) => ({
		do: "mute",
		to: value
	}),
	can: ["mute"],
	take: ({ do: name, to: value }) => name === "mute" ? value === true : void 0
});
const app = property({
	from: ({ details }) => details.app,
	into(row, value) {
		row.details.app = value;
	},
	order: (value) => ({
		do: "app",
		to: value
	}),
	can: ["app"],
	take: ({ do: name, to: value }) => name === "app" ? String(value) : void 0
});
const amount = (of, unit) => ({
	from: ({ value }) => value === void 0 ? void 0 : of(value),
	into(row, value) {
		row.value = Number(value);
		row.unit = unit;
	}
});
const number = property({
	from: ({ value }) => value,
	into(row, value) {
		row.value = value;
	}
});
const sensor = (kind, whats, properties) => ({
	kind,
	fits: (row) => row.kind === "sensor" && whats.includes(row.what ?? ""),
	as: {
		kind: "sensor",
		what: whats[0]
	},
	properties
});
const is = (kind, ...can) => (row) => row.kind === kind && can.every((name) => row.can.includes(name));
function make() {
	const sensors = [
		sensor(TemperatureSensor, ["temperature"], { temperature }),
		sensor(HumiditySensor, ["humidity"], { humidity: amount(percent, "%") }),
		sensor(MotionSensor, [
			"motion",
			"occupancy",
			"presence"
		], { hasMotion: {
			...yesOrNo("detected", "clear"),
			shows: "motion"
		} }),
		sensor(ContactSensor, [
			"door",
			"window",
			"opening",
			"garage_door"
		], { isOpen: {
			...yesOrNo("open", "closed"),
			shows: "change"
		} }),
		sensor(WaterSensor, ["moisture"], { isWet: yesOrNo("wet", "dry") }),
		sensor(SmokeAlarm, ["smoke"], { hasSmoke: yesOrNo("detected", "clear") }),
		sensor(RainSensor, ["precipitation"], { isRaining: yesOrNo("raining", "dry") }),
		sensor(LightSensor, ["illuminance"], { illuminance: amount(lux, "lx") })
	];
	const isKnown = (row) => sensors.some((spec) => spec.fits(row));
	const switches = [
		"light",
		"switch",
		"fan"
	];
	return [
		{
			kind: ColorLight,
			fits: is("light", "level", "color"),
			as: { kind: "light" },
			properties: {
				isOn,
				level,
				color: colorOf
			}
		},
		{
			kind: WhiteLight,
			fits: is("light", "level", "warmth"),
			as: { kind: "light" },
			properties: {
				isOn,
				level,
				whiteness
			}
		},
		{
			kind: DimmableLight,
			fits: is("light", "level"),
			as: { kind: "light" },
			properties: {
				isOn,
				level
			}
		},
		{
			kind: Light,
			fits: is("light", "on"),
			as: { kind: "light" },
			properties: { isOn }
		},
		{
			kind: Fan,
			fits: is("fan", "on", "level"),
			as: { kind: "fan" },
			properties: {
				isOn,
				speed: level
			}
		},
		{
			kind: Plug,
			fits: (row) => is("switch", "on")(row) && ["outlet", "plug"].includes(row.what ?? ""),
			as: {
				kind: "switch",
				what: "outlet"
			},
			properties: { isOn }
		},
		{
			kind: Heater,
			fits: (row) => is("switch", "on")(row) && row.what === "heater",
			as: {
				kind: "switch",
				what: "heater"
			},
			properties: { isOn }
		},
		{
			kind: Switch,
			fits: (row) => switches.includes(row.kind) && row.can.includes("on"),
			as: { kind: "switch" },
			properties: { isOn }
		},
		{
			kind: PowerMeter,
			fits: (row) => row.hasPower,
			properties: { power }
		},
		{
			kind: Thermostat,
			fits: is("climate", "target"),
			as: { kind: "climate" },
			properties: {
				temperature,
				targetTemperature,
				isHeating: does(["heating"], "idle"),
				isCooling,
				heatingWith: through,
				coolingWith: through
			}
		},
		{
			kind: MultiMode,
			fits: (row) => row.can.includes("mode"),
			as: { kind: "setting" },
			properties: { mode }
		},
		{
			kind: AdjustableBlind,
			fits: (row) => is("cover", "open", "level")(row) && !row.careful.includes("open"),
			as: {
				kind: "cover",
				what: "blind"
			},
			properties: {
				isOpen: yesOrNo("open", "closed"),
				position: level
			},
			acts: {
				open: "open",
				close: "close",
				stop: "stop"
			}
		},
		{
			kind: Blind,
			fits: (row) => is("cover", "open")(row) && !row.careful.includes("open"),
			as: {
				kind: "cover",
				what: "blind"
			},
			properties: { isOpen: yesOrNo("open", "closed") },
			acts: {
				open: "open",
				close: "close",
				stop: "stop"
			}
		},
		{
			kind: Gate,
			fits: (row) => row.kind === "cover" && row.careful.includes("open"),
			as: {
				kind: "cover",
				what: "gate"
			},
			properties: { isOpen: yesOrNo("open", "closed") },
			acts: {
				close: "close",
				stop: "stop"
			}
		},
		{
			kind: Lock,
			fits: is("lock", "lock"),
			as: { kind: "lock" },
			properties: { isLocked: yesOrNo("locked", "unlocked", true) },
			acts: { lock: "lock" }
		},
		{
			kind: Valve,
			fits: is("valve", "open"),
			as: { kind: "valve" },
			properties: { isOpen: yesOrNo("open", "closed") },
			acts: {
				open: "open",
				close: "close"
			}
		},
		{
			kind: Television,
			fits: is("media", "on", "off", "play", "pause", "level", "press"),
			as: {
				kind: "media",
				what: "tv"
			},
			properties: {
				isPlaying: does(["playing"], "on"),
				isOn: isTurnedOn,
				volume: level,
				isMuted,
				app
			},
			acts: {
				play: "play",
				pause: "pause",
				press: {
					do: "press",
					takes: true
				}
			}
		},
		{
			kind: Speaker,
			fits: is("media", "play", "pause", "level"),
			as: { kind: "media" },
			properties: {
				isPlaying: does(["playing"], "paused"),
				volume: level
			},
			acts: {
				play: "play",
				pause: "pause"
			}
		},
		{
			kind: MediaPlayer,
			fits: is("media", "play", "pause"),
			as: { kind: "media" },
			properties: { isPlaying: does(["playing"], "paused") },
			acts: {
				play: "play",
				pause: "pause"
			}
		},
		{
			kind: Vacuum,
			fits: is("vacuum", "start", "dock"),
			as: { kind: "vacuum" },
			properties: { isRunning: yesOrNo("running", "docked") },
			acts: {
				start: "start",
				dock: "dock"
			}
		},
		{
			kind: Scene,
			fits: is("scene"),
			as: { kind: "scene" },
			properties: {},
			acts: { start: "run" }
		},
		{
			kind: Appliance,
			fits: (row) => row.kind === "other" && row.isOnOrOff,
			as: { kind: "other" },
			properties: { isRunning: yesOrNo("running", "stopped") }
		},
		{
			kind: Button,
			fits: (row) => row.what === "button",
			as: {
				kind: "other",
				what: "button"
			},
			properties: {},
			events: [
				"pressed",
				"pressedTwice",
				"heldDown",
				"released"
			]
		},
		...sensors,
		{
			kind: Sensor,
			fits: (row) => row.kind === "sensor" && !isKnown(row) && row.unit !== void 0,
			as: { kind: "sensor" },
			properties: { value: number }
		},
		{
			kind: YesNoSensor,
			fits: (row) => row.kind === "sensor" && !isKnown(row) && row.isOnOrOff,
			as: { kind: "sensor" },
			properties: { isTrue: yesOrNo("yes", "no") }
		},
		{
			kind: BatteryPowered,
			fits: (row) => row.hasBattery,
			properties: { battery }
		}
	];
}
let made;
/** The most exact kinds come first. */
const table = () => made ??= make();
/** Those that say the same as another one, only less exactly. */
function withoutParents(specs) {
	const isParent = (one) => specs.some((other) => other !== one && one.kind.prototype.isPrototypeOf(other.kind.prototype));
	return specs.filter((spec) => !isParent(spec));
}
// src/real.ts
/** Decides what a device is. One with two sockets has two parts, and one that measures two things is both kinds at once. */
function planOf(rows) {
	const found = rows.map((row) => {
		const traits = traitsOf(row);
		return {
			row,
			specs: withoutParents(table().filter((spec) => spec.fits(traits)))
		};
	});
	const main = (specs) => specs.filter((spec) => spec.as);
	const count = (spec) => found.filter((one) => one.specs.includes(spec)).length;
	const whole = {
		specs: [],
		from: /* @__PURE__ */ new Map(),
		rows: []
	};
	const parts = [];
	const numbers = /* @__PURE__ */ new Map();
	for (const { row, specs } of found) {
		const isPart = main(specs).some((spec) => count(spec) > 1);
		let plan = whole;
		if (isPart) {
			const name = main(specs)[0].kind.name;
			const number = (numbers.get(name) ?? 0) + 1;
			numbers.set(name, number);
			plan = {
				part: `${name.charAt(0).toLowerCase()}${name.slice(1)}${number}`,
				specs: [],
				from: /* @__PURE__ */ new Map(),
				rows: []
			};
			parts.push(plan);
		}
		plan.rows.push(row.key);
		for (const spec of specs) {
			const at = spec.kind.name === "BatteryPowered" ? whole : plan;
			if (at.specs.includes(spec)) continue;
			at.specs.push(spec);
			at.from.set(spec, row.key);
		}
	}
	return [whole, ...parts];
}
/** Is the same for as long as {@link planOf} says the same about these rows, and much faster. */
const traitsOfAll = (rows) => rows.map((row) => `${row.key}|${Object.values(traitsOf(row)).join("|")}`).join("\n");
/** The rows of the plugs and bulbs that control this, if it's a lamp or something else that isn't smart itself. */
const madeOf = (rows) => rows.flatMap((row) => row.details.made_of ?? []);
var Real = class {
	id;
	as;
	name = new Source(void 0, void 0);
	#traits;
	/** Says what it is. When that is different, it's another object from then on. */
	#shape = "";
	device;
	/** The device and its parts, each with the rows that its kinds come from. */
	objects = [];
	rows = /* @__PURE__ */ new Map();
	/** What {@link madeOf} says about its rows. */
	madeOf = "";
	#tell = /* @__PURE__ */ new Map();
	#events = /* @__PURE__ */ new Map();
	#isReachable = new Source(false, void 0);
	constructor(told) {
		this.id = told.id;
		this.as = told.as;
		this.device = void 0;
		this.hear(told);
	}
	hear(told) {
		const traits = traitsOfAll(told.rows);
		this.as = told.as;
		this.madeOf = madeOf(told.rows).join();
		this.rows.clear();
		for (const row of told.rows) this.rows.set(row.key, row);
		if (traits !== this.#traits) {
			this.#traits = traits;
			const plans = planOf(told.rows);
			const shape = JSON.stringify(plans.map(({ part, specs, rows }) => [
				part,
				specs.map((spec) => spec.kind.name),
				rows
			]));
			if (shape !== this.#shape) {
				this.#shape = shape;
				this.#build(told, plans);
			}
		}
		this.device.name = told.name;
		this.#isReachable.set(told.rows.some((row) => row.reachable));
		for (const row of told.rows) for (const tell of this.#tell.get(row.key) ?? []) tell(row, told.since?.[row.key]);
	}
	happened(row, event) {
		didSomething(() => this.device);
		this.#events.get(row)?.[event]?.fire();
	}
	#build(told, [whole, ...parts]) {
		this.#tell = /* @__PURE__ */ new Map();
		this.#events = /* @__PURE__ */ new Map();
		this.device = this.#object(told.name, whole);
		this.objects = [{
			device: this.device,
			from: whole.from
		}];
		for (const plan of parts) {
			const row = this.rows.get(plan.rows[0]);
			const device = this.#object(row.name, plan);
			Object.defineProperty(this.device, plan.part, {
				value: device,
				enumerable: true
			});
			this.objects.push({
				device,
				from: plan.from
			});
		}
	}
	#object(name, { specs, from, rows }) {
		const kinds = specs.length ? specs.map((spec) => spec.kind) : [Device];
		const device = Object.create(prototypeOf(kinds));
		setKinds(device, kinds);
		hasKeys(device, rows.length ? rows : [...this.rows.keys()]);
		device["name"] = name;
		device["isReachable"] = computed(accessor(this.#isReachable, readable));
		for (const spec of specs) {
			const key = from.get(spec);
			for (const [property, how] of Object.entries(spec.properties)) device[property] ??= this.#state(key, `${name}: ${wordsOf(property)}`, property, how);
			for (const [method, command] of Object.entries(spec.acts ?? {})) device[method] = (to) => host().order(0, key, typeof command === "string" ? { do: command } : {
				do: command.do,
				to
			}, origin());
			if (spec.events) {
				const events = Object.fromEntries(spec.events.map((event) => [event, new OwnEvent(`${name}: ${wordsOf(event)}`)]));
				for (const [event, own] of Object.entries(events)) happenings.set(own, {
					row: key,
					event
				});
				Object.assign(device, events);
				this.#events.set(key, events);
			}
			if (spec.kind.name === "Sensor") device["unit"] = this.rows.get(key).unit;
		}
		return device;
	}
	#state(key, label, name, property) {
		let state;
		let tell;
		if (property.order) ({state, tell} = realState(key, name, label, (value) => property.order(value, this.rows.get(key))));
		else {
			const source = new Source(unknown, label);
			state = accessor(source, readable);
			tell = (value, at) => source.set(value, at);
		}
		belongsTo(state, key, name);
		hasPast(state, key, property.from);
		const shows = property.shows && witness(`${key} ${name}`, () => this.device, property.shows, isVacuuming);
		const tellers = this.#tell.get(key) ?? [];
		tellers.push((row, since) => {
			const value = row.reachable ? property.from(row) ?? unknown : unknown;
			tell(value, typeof value === "boolean" ? since : void 0);
			shows?.(typeof value === "boolean" ? value : void 0, since ?? Date.now());
		});
		this.#tell.set(key, tellers);
		return state;
	}
	/** It was removed, so nobody knows anything about it any more. */
	leave() {
		this.#isReachable.set(false);
		for (const row of this.rows.values()) for (const tell of this.#tell.get(row.key) ?? []) tell({
			...row,
			reachable: false
		});
	}
};
/** One with the methods of several classes. A class can only have a single parent. */
function prototypeOf(kinds) {
	if (kinds.length === 1) return kinds[0].prototype;
	const key = kinds.map((kind) => kind.name).join();
	let made = prototypes.get(key);
	if (!made) {
		prototypes.set(key, made = Object.create(Device.prototype));
		for (const kind of kinds) for (let one = kind.prototype; one !== Device.prototype; one = Object.getPrototypeOf(one)) {
			const { constructor: _, ...own } = Object.getOwnPropertyDescriptors(one);
			for (const [name, how] of Object.entries(own)) if (!Object.hasOwn(made, name)) Object.defineProperty(made, name, how);
		}
	}
	return made;
}
const prototypes = /* @__PURE__ */ new Map();
/** Where each event of a real device comes from. */
const happenings = /* @__PURE__ */ new WeakMap();
const whereItHappens = (event) => happenings.get(event);
const known = /* @__PURE__ */ new Map();
/** Changes when there is another device, or when one is something else. */
const news = new Source(0, void 0);
const readNews = accessor(news, readable);
/**
* Takes in what the host says about some devices. Returns the names in code that stand for another object from now on, and
* the id for those without a name.
*/
function hear(told) {
	const isNew = [];
	let hasOtherParts = false;
	for (const one of told) {
		let real = known.get(one.id);
		const [before, name, parts] = [
			real?.device,
			real?.as,
			real?.madeOf ?? ""
		];
		if (real) real.hear(one);
		else known.set(one.id, real = new Real(one));
		if (real.device !== before || name !== one.as) isNew.push(one.as || one.id);
		hasOtherParts ||= real.madeOf !== parts;
	}
	if (isNew.length || hasOtherParts) news.set(news.latest + 1);
	return isNew;
}
function gone(ids) {
	for (const id of ids) {
		known.get(id)?.leave();
		known.delete(id);
	}
	news.set(news.latest + 1);
}
/** How a part of a real device is, by its key. */
function rowNow(key) {
	for (const { rows } of known.values()) if (rows.has(key)) return rows.get(key);
}
/** Such as that a button was pressed. */
function happened(id, row, event) {
	known.get(id)?.happened(row, event);
}
const virtual = /* @__PURE__ */ new Set();
const isVirtualDevice = (device) => virtual.has(device);
function addVirtual(device) {
	virtual.add(device);
	news.set(news.latest + 1);
	return () => {
		virtual.delete(device);
		news.set(news.latest + 1);
	};
}
let hearsOfAll = false;
/** From the first time that code looks at all devices, the host tells about each of them. */
function hearOfAll() {
	if (hearsOfAll) return;
	hearsOfAll = true;
	untracked(() => hear(host().all()));
}
/** With a kind, only those that are one. A plug that controls a lamp is no device on its own, but it may still measure. */
function* everything(kind = Device) {
	hearOfAll();
	readNews();
	const all = [...known.values()];
	const parts = new Set(all.flatMap(({ rows }) => madeOf([...rows.values()])));
	for (const { objects } of all) for (const { device, from } of objects) {
		if (!(device instanceof kind)) continue;
		const own = [...from].filter(([, row]) => !parts.has(row)).map(([spec]) => spec.kind);
		if (!from.size || own.some((one) => one === kind || kind.prototype.isPrototypeOf(one.prototype))) yield device;
	}
	for (const device of virtual) if (device instanceof kind) yield device;
}
/** A robot moves as well, and isn't someone. */
const isVacuuming = () => untracked(() => [...everything(Vacuum)].some((one) => one.isRunning.ifUnknown(false)));
/** Those devices for which something is true right now. */
const among = (fits) => {
	const all = (kind) => [...everything(kind)].filter(fits);
	return {
		[Symbol.iterator]: () => all()[Symbol.iterator](),
		of: (kind) => all(kind)
	};
};
const devices = among(() => true);
/** The device with this name in code. One that was removed is there all the same, so that the rest of a file still works. */
function deviceAs(name) {
	for (const real of known.values()) if (real.as === name) return real.device;
	return new Real({
		id: name,
		name: wordsOf(name),
		as: name,
		rows: []
	}).device;
}
/** The device with this id, also if it isn't there yet. */
function deviceWith(id) {
	let real = known.get(id);
	if (!real) known.set(id, real = new Real({
		id,
		name: "",
		as: "",
		rows: []
	}));
	return real.device;
}
/** What others know a device by, a real or a virtual one. */
function idOf(device) {
	for (const real of known.values()) if (real.device === device) return real.id;
	return keysOf(device)[0];
}
/** A name in code for each new device that no other one has. */
function namesFor(names, taken) {
	const all = /* @__PURE__ */ new Set([...taken, ...RESERVED]);
	return names.map((words) => {
		const plain = camelCase(words) || "device";
		const base = /^\p{L}/u.test(plain) ? plain : `device${plain}`;
		let name = base;
		for (let number = 2; all.has(name); number++) name = `${base}${number}`;
		all.add(name);
		return name;
	});
}
const RESERVED = [
	"break",
	"case",
	"catch",
	"class",
	"const",
	"continue",
	"debugger",
	"default",
	"delete",
	"do",
	"else",
	"enum",
	"export",
	"extends",
	"false",
	"finally",
	"for",
	"function",
	"if",
	"import",
	"in",
	"instanceof",
	"new",
	"null",
	"return",
	"super",
	"switch",
	"this",
	"throw",
	"true",
	"try",
	"typeof",
	"var",
	"void",
	"while",
	"with",
	"let",
	"static",
	"yield",
	"await",
	"implements",
	"interface",
	"package",
	"private",
	"protected",
	"public",
	"arguments",
	"eval",
	"undefined"
];
/** How code gets at each part of these devices, such as `powerStrip.plug1`, by the key of the part. */
function calledInCode(all) {
	const parts = all.flatMap(({ as, rows }) => planOf(rows).flatMap(({ part, rows }) => rows.map((key) => [key, part ? `${as}.${part}` : as])));
	return Object.fromEntries(parts);
}
/** What TypeScript has to know about the devices: the module `devices`. */
function describeDevices(all) {
	const kinds = /* @__PURE__ */ new Set();
	const typeOf = ({ specs }) => {
		const names = specs.length ? specs.map((spec) => spec.kind.name) : ["Device"];
		names.forEach((name) => kinds.add(name));
		return names.join(" & ");
	};
	const lines = all.map(({ name, as, rows }) => {
		const [whole, ...parts] = planOf(rows);
		const own = parts.map((part) => `readonly ${part.part}: ${typeOf(part)}`);
		const type = [typeOf(whole), ...own.length ? [`{ ${own.join("; ")} }`] : []].join(" & ");
		return `/** ${name.replaceAll("*/", "* /")} */\nexport declare const ${as}: ${type};`;
	});
	return `import type { ${[...kinds].sort().join(", ")} } from "home";\n\n${lines.join("\n")}\n`;
}
// src/publish.ts
const isValue = (value) => typeof value === "function" && NODE in value;
/** The value of an observable, or undefined while it's unknown or its function fails. */
function now$1(value) {
	try {
		return value.ifUnknown(void 0);
	} catch {
		return;
	}
}
/** In a form that JSON can hold, for the page of the device and the history. */
function plain(value) {
	if (value instanceof Amount) return Number(value);
	if (value instanceof Color) return value.hex;
	if (Array.isArray(value)) return value.length ? value.map(plain).join(", ") : "None";
	return value === void 0 || value === unknown || typeof value === "function" ? null : value;
}
var Publisher = class extends ValueWatcher {
	see(now) {
		if (now instanceof Failure || !Array.isArray(now)) return;
		const [file, rows, values] = now;
		host().publish(file, rows, values);
	}
};
const canWait = (state) => "setAt" in state;
const takers = /* @__PURE__ */ new Map();
/** Somebody wants something from a virtual device or a value, now or later. Says whether it knew what to do, or what went wrong. */
function act(row, command) {
	const taker = takers.get(row);
	if (!taker) return false;
	if (command.do !== LATER) {
		const taken = taker.take(command);
		if (typeof taken === "function") return taken() ?? true;
		taken?.state.set(taken.to);
		return taken !== void 0;
	}
	if (!command.to) {
		for (const state of taker.states) if (canWait(state)) state.cancelPlans();
		return true;
	}
	const { at, cancel, ...then } = command.to;
	const taken = taker.take(then);
	if (!taken || typeof taken === "function" || !canWait(taken.state)) return false;
	if (cancel) laterOf(taken.state[NODE]).cancel(Date.parse(at));
	else taken.state.setAt(new Date(at), taken.to);
	return true;
}
/** Something that is set at a later time. */
const LATER = "later";
/** What comes next by itself, in the coming day, and what people have planned, also for later. */
function comes(state, order) {
	if (!canWait(state)) return [];
	const at = (at, to) => ({
		at: new Date(at).toISOString(),
		...order(to)
	});
	const plans = state.planned();
	const planned = plans.map(({ at: when, value }) => ({
		...at(when.getTime(), value),
		is_planned: true
	}));
	const [next] = state.ahead("24 h").ifUnknown([]);
	if (!next || plans.some(({ at }) => at.getTime() === next.at)) return planned;
	return [at(next.at, next.value), ...planned].sort((one, other) => one.at.localeCompare(other.at));
}
function show(file, keys, see) {
	const publisher = new Publisher(new Derived(() => [file, ...see()], void 0));
	publisher.look();
	return () => {
		publisher.stop();
		for (const key of keys) takers.delete(key);
		host().withdraw(file, [...keys]);
	};
}
const empty = (key, name, kind, what) => ({
	key,
	name,
	kind,
	...what && { what },
	details: {},
	can: [],
	careful: [],
	reachable: true
});
/** One row for each kind that a virtual device is. What only adds something, such as the power, goes with the first one. */
function publish(file, key, device) {
	const kinds = kindsOf(device);
	const specs = withoutParents(table().filter((spec) => kinds.includes(spec.kind)));
	const isAlone = (spec) => spec.as && (spec.kind !== MultiMode || specs.filter((one) => one.as).length === 1);
	const main = specs.filter(isAlone);
	const aside = specs.filter((spec) => !isAlone(spec));
	const all = device;
	const rowKey = (index) => `${file}/${key}${index ? `/${index + 1}` : ""}`;
	const keys = (main.length ? main : [void 0]).map((_, index) => rowKey(index));
	hasKeys(device, keys);
	const fill = (row, { properties, acts }) => {
		for (const [name, property] of Object.entries(properties)) {
			const value = all[name];
			if (!isValue(value)) continue;
			const is = now$1(value);
			const isMeasured = row.value !== void 0;
			if (is !== void 0) property.into(row, is);
			if (!row.details.graph || !isMeasured && row.value !== void 0) row.details.graph = name;
			if ("set" in value) row.can.push(...property.can ?? []);
			if ("modes" in value) row.details.modes = [...value.modes];
		}
		for (const [method, command] of Object.entries(acts ?? {})) if (typeof all[method] === "function") row.can.push(nameOf(command));
	};
	const offerAll = (row, { properties }) => {
		for (const [name, { order }] of Object.entries(properties)) {
			const state = all[name];
			if (order && isValue(state) && "set" in state) offer(state, {
				file,
				row,
				state: name,
				order: (value) => order(value, { unit: "°C" })
			});
		}
	};
	main.forEach((spec, index) => offerAll(rowKey(index), spec));
	if (main.length) aside.forEach((spec) => offerAll(rowKey(0), spec));
	const values = Object.entries(all).filter((entry) => isValue(entry[1]));
	/** What can be set in this row, with what turns a value into the command for it. */
	const settable = (index) => (index ? [main[index]] : [...main.slice(0, 1), ...aside]).flatMap(({ properties }) => Object.entries(properties).map(([name, property]) => ({
		property,
		state: all[name]
	}))).filter(({ state }) => isValue(state) && "set" in state);
	main.forEach((spec, index) => {
		const own = settable(index);
		takers.set(rowKey(index), {
			states: own.map(({ state }) => state),
			take(command) {
				for (const { property, state } of own) {
					const to = property.take?.(command);
					if (to !== void 0) return {
						state,
						to
					};
				}
				const method = Object.entries(spec.acts ?? {}).find(([, act]) => nameOf(act) === command.do)?.[0];
				return method === void 0 ? void 0 : () => startedByHand(device, () => all[method].call(device, command.to));
			}
		});
	});
	const limits = device instanceof Thermostat ? device.limits : void 0;
	const { becauseOfPrice: byPrice } = device;
	const isGone = hasRow(device, rowKey(0));
	const leave = untracked(() => addVirtual(device));
	const stop = show(file, keys, () => {
		const rows = main.map((spec, index) => {
			const row = empty(rowKey(index), device.name, spec.as.kind, spec.as.what);
			if (index) row.name = `${device.name} ${(spec.as.what ?? spec.as.kind).replaceAll("_", " ")}`;
			fill(row, spec);
			if (!index) aside.forEach((spec) => fill(row, spec));
			const later = settable(index).flatMap(({ property: { order }, state }) => order ? comes(state, (value) => order(value, { unit: "°C" })) : []);
			if (settable(index).some(({ property, state }) => property.order && canWait(state))) row.can.push(LATER);
			const [early, pace] = index ? [] : [earlyOf(device)?.next(), earlyOf(device)?.pace()];
			const ready = early && later.find(({ at, do: name }) => name === "target" && Date.parse(at) === early.at);
			if (ready) ready.starts = new Date(early.starts).toISOString();
			if (!index && byPrice && byPrice().valueOf()) row.details.by_price = byPrice().valueOf();
			if (pace) {
				const tenths = (number) => Math.round(number * 10) / 10;
				row.details.pace = {
					work: pace.work,
					per_hour: tenths(pace.perHour),
					...pace.most !== void 0 && { most: tenths(pace.most) },
					...pace.isLearned && { is_learned: true }
				};
			}
			if (later.length) row.details.later = later.sort((one, other) => one.at.localeCompare(other.at));
			if (limits && row.target !== void 0) Object.assign(row.details, {
				least: limits[0].celsius,
				most: limits[1].celsius,
				step: .5
			});
			row.reachable = device.isReachable.ifUnknown(false);
			return row;
		});
		if (!rows.length) rows.push(empty(rowKey(0), device.name, "other"));
		const room = saidRoom(device);
		if (room) for (const row of rows) row.room_id = room;
		return [rows, values.filter(([name]) => name !== "isReachable").map(([name, value]) => {
			const is = now$1(value);
			return {
				key: name,
				name: wordsOf(name),
				value: plain(is),
				...unitOf(is) && { unit: unitOf(is) }
			};
		})];
	});
	return () => {
		stop();
		leave();
		isGone();
	};
}
/** How far one press of plus or minus goes, and how far they go altogether. */
function steps$1(value) {
	if (value instanceof Temperature) return { step: .5 };
	if (value instanceof Percent) return {
		step: 5,
		least: 0,
		most: 100
	};
	const size = 10 ** (Math.floor(Math.log10(Math.abs(value) || 1)) - 1);
	return { step: Number.isInteger(value) ? Math.max(1, size) : size };
}
/** How people and other files set a value of the home's own. */
const orderOf = (options) => (next) => options ? {
	do: "mode",
	to: next
} : typeof next === "boolean" ? { do: next ? "on" : "off" } : {
	do: "target",
	to: Number(next)
};
/** Shows a value of the home's own: a switch for yes or no, and otherwise something to choose or to set. */
function publishValue(file, key, value, options) {
	const row = `${file}/${key}`;
	const name = value.label ?? wordsOf(key);
	const order = orderOf(options);
	offer(value, {
		file,
		row,
		state: options ? "mode" : "value",
		order
	});
	const state = value;
	const to = ({ do: name, to: given }) => {
		const before = untracked(() => now$1(value));
		if (options) return name === "mode" && options.includes(String(given)) ? String(given) : void 0;
		if (name === "on" || name === "off") return name === "on";
		if (name !== "target") return void 0;
		const number = Number(given);
		return before instanceof Temperature ? celsius(number) : before instanceof Percent ? percent(number) : number;
	};
	takers.set(row, {
		states: [state],
		take(command) {
			const wanted = to(command);
			return wanted === void 0 ? void 0 : {
				state,
				to: wanted
			};
		}
	});
	const more = () => {
		const later = comes(state, order);
		return later.length ? { later } : {};
	};
	return show(file, [row], () => {
		const is = now$1(value);
		const shown = {
			key,
			name,
			value: plain(is),
			...unitOf(is) && { unit: unitOf(is) }
		};
		if (options) return [[{
			...empty(row, name, "setting", "mode"),
			details: {
				modes: [...options],
				graph: key,
				...more()
			},
			can: ["mode", LATER],
			...is !== void 0 && { mode: String(is) }
		}], [shown]];
		if (typeof is === "boolean") return [[{
			...empty(row, name, "switch", "value"),
			details: {
				graph: key,
				...more()
			},
			is_on: is,
			state: is ? "on" : "off",
			can: [
				"on",
				"off",
				LATER
			]
		}], [shown]];
		if (!(typeof is === "number" || is instanceof Temperature || is instanceof Percent)) return [[], []];
		const unit = unitOf(is);
		return [[{
			...empty(row, name, "setting", "value"),
			details: {
				graph: key,
				...steps$1(is),
				...more()
			},
			target: Number(is),
			...unit && { unit },
			can: ["target", LATER]
		}], [shown]];
	});
}
// src/when.ts
/**
* Runs the function each time that an event happens or a condition becomes true. A condition needs a label, which people
* read in the app:
*
*     whenever(door.opened, () => light.turnOn());
*     whenever(() => outside.temperature() < celsius(-10), () => tell("everyone", "It's very cold"), { label: "Very cold" });
*
* If the condition is true already, the function runs right away. `isCold.becameTrue` is an event and only happens later.
*/
function whenever(what, action, ...[options]) {
	return whenever$1(what, action, options);
}
/** Like `whenever`, but only a single time. */
function once(what, action, ...[options]) {
	return once$1(what, action, options);
}
// src/kinds.ts
/** What the real devices are. A device can be several things, and a class has only one parent. */
const real = /* @__PURE__ */ new WeakMap();
/** What a class is, too, besides what it extends: `class HeatPump extends Thermostat implements PowerMeter`. */
const also = /* @__PURE__ */ new WeakMap();
const setKinds = (device, kinds) => void real.set(device, kinds);
/** The hub adds this to a class that `implements` something. What is only an interface isn't there when this runs. */
const implement = (made, kinds) => void also.set(made, kinds);
/** All classes that a device is of, the most exact ones first. */
function kindsOf(device) {
	const kinds = [];
	const add = (kind) => {
		for (let one = kind; typeof one === "function" && one !== Function.prototype; one = Object.getPrototypeOf(one)) {
			if (kinds.includes(one)) continue;
			kinds.push(one);
			also.get(one)?.().forEach((other) => typeof other === "function" && add(other));
		}
	};
	const known = real.get(device);
	if (known) known.forEach(add);
	else add(device.constructor);
	return kinds;
}
let partsOf;
/**
* Somebody has a virtual device do something. It belongs to the file that has made it, and so do its mistakes. Gives back
* what went wrong, as far as that is known right away.
*/
function startedByHand(device, work) {
	const run = () => {
		try {
			const done = work();
			if (done instanceof Promise) done.catch(report);
		} catch (error) {
			report(error);
			return error instanceof Error ? error.message : String(error);
		}
	};
	const parts = partsOf(device);
	return parts ? parts.scope.run(run) : run();
}
/** A device at home. All kinds of devices have what is in here. */
var Device = class {
	static [Symbol.hasInstance](it) {
		return typeof it === "object" && it !== null && kindsOf(it).includes(this);
	}
	name;
	/** Whether it answers. While it doesn't, its values are unknown. */
	isReachable = computed(() => true);
	#parts;
	static {
		partsOf = (device) => #parts in device ? device.#parts : void 0;
	}
	/** Makes a virtual device, which shows up in the app like any other, and there in this room. */
	constructor(name, room) {
		this.name = name;
		if (room) belongsIn(this, room);
		this.#parts = new Virtual(this);
	}
	/** The room that it's in, if somebody has said so. */
	get room() {
		return roomOf(this);
	}
	/** Like `whenever`, but ends with this device. */
	whenever = (what, action, ...options) => this.#parts.scope.run(() => whenever(what, action, ...options));
	/** Like `once`, but ends with this device. */
	once = (what, action, ...options) => this.#parts.scope.run(() => once(what, action, ...options));
	/** Like `keep`, but ends with this device. */
	keep = (state, wanted, options) => this.#parts.scope.run(() => keep(state, wanted, options));
	/** Removes a virtual device and ends everything that it does. The hub does this too when nothing has it any more. */
	dispose() {
		this.#parts.dispose();
	}
	[Symbol.dispose]() {
		this.dispose();
	}
};
/** What belongs to a virtual device. */
var Virtual = class {
	file = currentFile();
	scope;
	#device;
	#stop = void 0;
	#leaveRun;
	#isOver = false;
	constructor(device) {
		this.#device = device;
		this.scope = scope(() => {});
		register(device, this);
		this.file?.add(this);
		const run = currentRun();
		const part = { cancel: () => within$1(run, () => this.end()) };
		run?.add(part);
		this.#leaveRun = () => run?.remove(part);
	}
	get ownKey() {
		return this.#device.name;
	}
	moveIn(key) {
		if (this.file) this.#stop = publish(this.file.name, key, this.#device);
	}
	parts() {
		return Object.entries(this.#device);
	}
	leave() {
		this.#stop?.();
		this.#stop = void 0;
	}
	/** What has made it ends. The class can have more to do then, in a `dispose` of its own. */
	end() {
		if (this.#isOver) return;
		try {
			this.#device.dispose();
		} catch (error) {
			report(error);
		}
		this.dispose();
	}
	dispose() {
		this.#isOver = true;
		this.#leaveRun();
		this.scope.cancel();
		this.leave();
		this.file?.remove(this);
	}
};
/** Something that can be turned on and off: a light, a plug, a fan or a pump. */
var Switch = class extends Device {
	turnOn() {
		this.isOn.set(true);
	}
	turnOff() {
		this.isOn.set(false);
	}
	toggle() {
		this.isOn.toggle();
	}
	/** Goes on when it is on, and throws if it doesn't answer. */
	turnOnAsync() {
		return this.isOn.setAsync(true);
	}
	/** Goes on when it is off, and throws if it doesn't answer. */
	turnOffAsync() {
		return this.isOn.setAsync(false);
	}
};
/** Makes one button work for several: turns all of them off if one is on, and otherwise all of them on. */
function toggleAll(switches) {
	const all = [...switches];
	const isOn = untracked(() => all.some((one) => one.isOn.isKnown() && one.isOn.expected()));
	for (const one of all) one.isOn.set(!isOn);
}
var Light = class extends Switch {};
var DimmableLight = class extends Light {
	/** Turns it on with this brightness. */
	dimTo(level) {
		this.level.set(level);
		this.turnOn();
	}
};
/** A light whose white can be warmer or cooler. */
var WhiteLight = class extends DimmableLight {};
var ColorLight = class extends DimmableLight {};
/** A plug that something else is plugged into. */
var Plug = class extends Switch {};
/** A heater that can only be turned on and off. */
var Heater = class extends Switch {};
var Fan = class extends Switch {};
/** Something that measures how much electricity goes through it, such as many plugs. */
var PowerMeter = class extends Device {};
var BatteryPowered = class extends Device {};
/** Something that opens and closes with a motor. */
var Cover = class extends Device {};
/** A blind, curtain, shutter or awning. */
var Blind = class extends Cover {};
/** A blind that can stop anywhere. */
var AdjustableBlind = class extends Blind {};
/** A garage door or a gate. Only people can open one, because somebody could stand there. */
var Gate = class extends Cover {};
/** A door lock. Rules can lock it, and only people can unlock it. */
var Lock = class extends Device {};
/** Something that keeps a temperature. */
var Thermostat = class extends Device {
	/** Whether it cools right now, for one that can. */
	isCooling;
	/** The lowest and the highest target that people can set in the app. */
	limits;
};
/** Something with a few modes to choose from, such as "heat", "cool" and "off". */
var MultiMode = class extends Device {};
var Valve = class extends Device {};
var MediaPlayer = class extends Device {};
/** A loudspeaker, a TV or anything else that plays with a volume. */
var Speaker = class extends MediaPlayer {};
/** A TV that can be turned on and off. Which of its inputs it shows is its `mode`, such as "HDMI". */
var Television = class extends Speaker {
	turnOn() {
		this.isOn.set(true);
	}
	turnOff() {
		this.isOn.set(false);
	}
};
var Vacuum = class extends Device {};
/** A washing machine, dishwasher, oven or anything else that has something to do for a while. */
var Appliance = class extends Device {};
/** Sets several devices at once, such as "Good night". */
var Scene = class extends Device {};
var Button = class extends Device {};
var TemperatureSensor = class extends Device {};
var HumiditySensor = class extends Device {};
var MotionSensor = class extends Device {};
/** A sensor at a door or a window. */
var ContactSensor = class extends Device {
	/** Happens each time that it opens. */
	get opened() {
		return this.isOpen.becameTrue;
	}
	/** Happens each time that it closes. */
	get closed() {
		return this.isOpen.becameFalse;
	}
};
var WaterSensor = class extends Device {};
var SmokeAlarm = class extends Device {};
var RainSensor = class extends Device {};
var LightSensor = class extends Device {};
/** Anything else that measures something. */
var Sensor = class extends Device {};
/** Anything else that says yes or no. */
var YesNoSensor = class extends Device {};
// src/weather.ts
/** What the hub knows about the weather, in the order of the time. */
const hours = observable([]);
const setWeather = (to) => hours.set(to);
/** One alarm for all values, because all of them change at the same time. */
const alarm = new Alarm();
/** Unknown while the hub doesn't know the weather, such as without the address of the home. */
const value = (label, of) => {
	const find = () => {
		const at = now$3();
		const hour = hours().find(({ until }) => at < until);
		if (!hour) return unknown;
		const isNow = hour.from <= at;
		alarm.hasCome(isNow ? hour.until : hour.from);
		return isNow ? of(hour) : unknown;
	};
	return computed(find, { label });
};
/**
* The weather at home. It comes from the forecast that the hub also shows on Home, hour by hour. What it will be is known for
* some days, too:
*
*     const staysDry = computed(() => !weather.isWet() && weather.isWet.ahead("3 h")().length === 0);
*/
const weather = {
	temperature: value("Temperature outside", ({ temperature }) => celsius(temperature)),
	/** Whether it rains or snows. */
	isWet: value("Rain or snow", ({ precipitation }) => precipitation > 0),
	/** How much rain or snow falls in an hour. */
	precipitation: value("Rain or snow in an hour", ({ precipitation }) => millimeters(precipitation)),
	wind: value("Wind", ({ wind }) => metersPerSecond(wind)),
	/** The strongest wind in between. */
	gusts: value("Gusts", ({ wind, gusts }) => metersPerSecond(gusts ?? wind)),
	/** How much of the sky is covered. */
	clouds: value("Clouds", ({ clouds }) => percent(clouds))
};
// src/tests.ts
/**
* Says what this file should do, as a sentence that people read in the app, and tries it out. The hub runs it before each
* change is saved, in a home where nothing is real:
*
*     test("When someone comes home in the dark, the hall lamp turns on", async (home) => {
*       await home.waitUntilAsync("21:00");
*       await home.setAsync(frontDoor.isOpen, true);
*       expect(hallLamp.isOn());
*     });
*/
function test(words, run, { on } = {}) {
	if (!words.trim()) throw new TypeError("A test needs a sentence that says what should happen.");
	if (on !== void 0 && !/^\d{4}-\d\d-\d\d$/.test(on)) throw new TypeError(`${JSON.stringify(on)} isn't a day. Write it like "2026-12-24".`);
	addTest({
		words,
		run,
		on,
		at: fileAt((/* @__PURE__ */ new Error()).stack)
	});
}
let running;
let steps = 0;
function now() {
	if (!running) throw new Error("This only works while a test runs.");
	if (running.step) throw new Error("The step before this needs an `await`.");
	return running;
}
/** Says what has to be true at this moment of a test: `expect(!hallLamp.isOn())`. */
function expect(condition) {
	now().checks++;
	if (condition !== true) throw new Error("This isn't true");
}
/** Has the host do something with the home. It answers with {@link stepped}. */
function stepAsync(what, words = "") {
	const test = now();
	return new Promise((done) => {
		test.step = {
			id: ++steps,
			done
		};
		host().step(test.step.id, what, words);
	});
}
/** Everything that follows from a step has happened. */
function stepped(id) {
	const step = running?.step;
	if (step?.id !== id) return;
	running.step = void 0;
	step.done();
}
function inWords(value) {
	if (typeof value === "boolean") return value ? "yes" : "no";
	const unit = unitOf(value);
	return `${plain(value)}${unit ? unit === "%" ? unit : ` ${unit}` : ""}`;
}
/** How a device says a value of it. */
function propertyOf(row, name) {
	const known = rowNow(row);
	return (known ? table().filter((spec) => spec.fits(traitsOf(known))) : []).map((spec) => spec.properties[name]).find(Boolean);
}
const home = {
	waitAsync: (time) => stepAsync({ until: Date.now() + milliseconds(time) }),
	waitUntilAsync: (time) => stepAsync({ until: nextTime(time) }),
	setAsync(what, to) {
		const state = what;
		const words = `${state[NODE]?.label ?? "A value"} = ${inWords(to)}`;
		const command = claimOf(state, void 0)?.order(to);
		const of = rowOf(state) ?? offeredAs(state);
		const property = of && propertyOf(of.row, of.state);
		if (property) {
			const row = JSON.parse(JSON.stringify(rowNow(of.row)));
			property.into(row, to);
			return stepAsync({
				row,
				...command && { command }
			}, words);
		}
		if (of && command) return stepAsync({
			of: of.row,
			command
		}, words);
		if (!("set" in state)) throw new TypeError("This follows from something else, so set that instead.");
		now();
		untracked(() => state.set(to));
		return stepAsync({}, words);
	},
	happensAsync(event) {
		const words = event.label ?? "";
		const where = whereItHappens(event);
		if (where) return stepAsync({
			of: where.row,
			event: where.event
		}, words);
		if (!("fire" in event)) throw new TypeError("This happens when something else does. Set that, or wait until then.");
		now();
		event.fire();
		return stepAsync({}, words);
	},
	disconnectAsync: (device) => connectedAsync(device, false),
	reconnectAsync: (device) => connectedAsync(device, true),
	setWeatherAsync(...weather) {
		now();
		setWeather(oneAfterTheOther(weather).map(({ one, ...span }) => ({
			...MILD,
			...inNumbers(one),
			...span
		})));
		return stepAsync({}, weather.map(inShort).join(", then "));
	},
	setPricesAsync(...prices) {
		now();
		const coming = oneAfterTheOther(prices).map(({ one, ...span }) => ({
			...span,
			price: one.price.perKilowattHour
		}));
		setElectricity({ prices: [...pricesUntil(Date.now()), ...coming] });
		return stepAsync({}, `Electricity: ${prices.map(({ for: time, price }) => `${price}${time === void 0 ? "" : ` for ${time}`}`).join(", then ")}`);
	},
	get messages() {
		return now().messages;
	}
};
/** From when until when each of them holds. */
function oneAfterTheOther(all) {
	let from = Date.now();
	return all.map((one, index) => {
		if (one.for === void 0 && index < all.length - 1) throw new TypeError("Only the last one can stay until the end. Say how long with `for`.");
		const span = {
			one,
			from,
			until: from + (one.for === void 0 ? FOREVER : milliseconds(one.for))
		};
		from = span.until;
		return span;
	});
}
/** Longer than any test. */
const FOREVER = milliseconds("30 days");
/** How the weather is in every test until it says something else. The host begins with the same. */
const MILD = {
	temperature: 10,
	precipitation: 0,
	wind: 2,
	clouds: 50
};
const inNumbers = ({ temperature, precipitation, wind, gusts, clouds }) => ({
	...temperature && { temperature: temperature.celsius },
	...precipitation && { precipitation: precipitation.millimeters },
	...wind && { wind: wind.metersPerSecond },
	...gusts && { gusts: gusts.metersPerSecond },
	...clouds && { clouds: clouds.value }
});
const inShort = ({ for: time, ...weather }) => {
	return `Weather: ${Object.entries(weather).map(([name, value]) => `${name} ${inWords(value)}`).join(", ") || "mild and dry"}${time === void 0 ? "" : ` for ${time}`}`;
};
function connectedAsync(device, isConnected) {
	if (isVirtualDevice(device)) throw new TypeError("This device is virtual, so it can't lose its connection.");
	return stepAsync({
		rows: keysOf(device),
		connected: isConnected
	}, `${device.name}: ${isConnected ? "connected" : "offline"}`);
}
/** Keeps a message that would be sent now. */
const noteMessage = (to, words) => void running?.messages.push({
	to,
	words
});
/** The tests of a file, in the order in which they are in it. None if it doesn't run. */
function testsOf(name) {
	return [...files()].find((file) => file.name === name)?.tests.map(({ words, on, at }) => ({
		words,
		on,
		at
	}));
}
/** Runs one of them. How it went goes to the host. */
function tryTest(name, index) {
	const test = [...files()].find((file) => file.name === name)?.tests[index];
	if (!test) return host().tested({ words: "This test isn't there any more" });
	const now = running = {
		checks: 0,
		step: void 0,
		messages: []
	};
	const end = (problem, at = test.at) => {
		running = void 0;
		host().tested(problem === void 0 ? void 0 : {
			words: problem,
			...at && { at }
		});
	};
	const wentWell = () => end(now.step ? "The last step needs an `await`." : now.checks ? void 0 : "This test has no `expect`, so it checks nothing.");
	const failed = (error) => end(String(error?.message ?? error), fileAt(error?.stack) ?? test.at);
	Promise.resolve().then(() => test.run(home)).then(wentWell, failed);
}
export { plain as $, batch as $n, Temperature as $t, PowerMeter as A, within$1 as An, time as At, Vacuum as B, event as Bn, currentFile as Bt, Light as C, onActivity as Cn, looksAhead as Ct, MotionSensor as D, Wait as Dn, nextTime as Dt, MediaPlayer as E, Run as En, at as Et, Speaker as F, readable as Fn, offeredAs as Ft, implement as G, milliseconds as Gn, Energy as Gt, WaterSensor as H, listen as Hn, files as Ht, Switch as I, Happening as In, realState as It, whenever as J, NODE as Jn, Percent as Jt, toggleAll as K, Derived as Kn, Illuminance as Kt, Television as L, OwnEvent as Ln, rowOf as Lt, Scene as M, clock as Mn, recalled as Mt, Sensor as N, computed as Nn, answered as Nt, MultiMode as O, currentRun as On, place as Ot, SmokeAlarm as P, observable as Pn, belongsTo as Pt, orderOf as Q, Watcher$1 as Qn, Speed as Qt, TemperatureSensor as R, anyOf as Rn, File as Rt, HumiditySensor as S, remember as Sn, laterOf as St, Lock as T, DISPOSE as Tn, setElectricity as Tt, WhiteLight as U, Alarm as Un, register as Ut, Valve as V, every as Vn, fileAt as Vt, YesNoSensor as W, Timer as Wn, Color as Wt, isValue as X, UnknownValueError as Xn, Precipitation as Xt, act as Y, Source as Yn, Power as Yt, now$1 as Z, Value as Zn, Price as Zt, Device as _, unpack as _n, setByHand as _t, testsOf as a, fahrenheit as an, settle as ar, devices as at, Gate as b, host as bn, keep as bt, weather as c, kilowattHours as cn, valueOf as cr, hear as ct, BatteryPowered as d, metersPerSecond as dn, isCancelled as dr, arrange as dt, TemperatureDifference as en, depends as er, publishValue as et, Blind as f, millimeters as fn, report as fr, floorAs as ft, Cover as g, unitOf as gn, learned as gt, ContactSensor as h, percent as hn, EarlyStart as ht, test as i, degreesFahrenheit as in, refuseInComputed as ir, deviceWith as it, RainSensor as j, accessor as jn, ago as jt, Plug as k, scope as kn, sun as kt, AdjustableBlind as l, kilowatts as ln, freeze as lr, idOf as lt, ColorLight as m, perKilowattHour as mn, presence as mt, noteMessage as n, color as nn, isWatched as nr, describeDevices as nt, tryTest as o, kelvin as on, unknown as or, gone as ot, Button as p, pack as pn, roomAs as pt, once as q, Failure as qn, LightTemperature as qt, stepped as r, degrees as rn, look as rr, deviceAs as rt, setWeather as s, kilometersPerHour as sn, untracked as sr, happened as st, expect as t, celsius as tn, enqueue as tr, calledInCode as tt, Appliance as u, lux as un, same as ur, namesFor as ut, DimmableLight as v, watts as vn, startsEarly as vt, LightSensor as w, onError as wn, electricity as wt, Heater as x, OwnReaction as xn, goOn as xt, Fan as y, connect as yn, OwnKeep as yt, Thermostat as z, becameTrue as zn, RULES as zt };
