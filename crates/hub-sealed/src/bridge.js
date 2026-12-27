begin => {
    // What the engine gives a page to talk to the app with. Everything here is only for the convenience of the program:
    // the app believes nothing that it hears.
    const out = globalThis.__say ?? (text => globalThis.chrome?.webview?.postMessage(text));
    const say = what => {
        try {
            out(JSON.stringify(what));
        } catch (error) {
            console.warn(error);
        }
    };

    // Counted from where the program begins, because whoever wrote it knows nothing of the rest. The line that called a
    // library says more than the one inside of it.
    const place = stack => {
        const all = [...stack.matchAll(/(?:program\.invalid\/|<anonymous>|about:srcdoc)([^:\s)]*):(\d+):\d+/g)];
        const own = all.find(([, file, line]) => !file && line > begin.above);
        if (own) return ` (line ${own[2] - begin.above})`;
        return all[0]?.[1] ? ` (in ${all[0][1].replace('library/', '')})` : '';
    };
    const words = value => {
        if (value instanceof Error) {
            return `${value.name}: ${value.message}${place(value.stack ?? '')}`;
        }
        if (typeof value === 'string') return value;
        try {
            return JSON.stringify(value) ?? String(value);
        } catch {
            return String(value);
        }
    };
    let told = 0;
    const broke = problem => {
        // The same mistake in every frame is one mistake.
        if (told++ < 12) say({ say: 'broke', problem: problem.slice(0, 1000) });
    };
    addEventListener('error', event => {
        if (event.error || event.message) return broke(event.error ? words(event.error) : event.message);
        const from = event.target?.src ?? event.target?.href;
        if (from) broke(`Nothing was loaded from ${String(from).slice(0, 200)}. A program can't load anything from the internet`);
    }, true);
    addEventListener('unhandledrejection', event => broke(words(event.reason)));
    addEventListener('securitypolicyviolation', event => {
        broke(`${event.blockedURI || event.effectiveDirective} is not allowed (${event.effectiveDirective})`);
    });
    let lines = 0;
    for (const name of ['error', 'warn', 'log', 'info']) {
        const before = console[name].bind(console);
        console[name] = (...all) => {
            before(...all);
            const text = (name === 'error' ? 'Error: ' : '') + all.map(words).join(' ');
            if (lines++ < 40) say({ say: 'note', text: text.slice(0, 500) });
        };
    }

    let { data, files, kept, theme } = begin;
    const listeners = { data: [], theme: [] };
    const tell = (name, value) => {
        for (const listener of listeners[name]) {
            try {
                listener(value);
            } catch (error) {
                broke(words(error));
            }
        }
    };
    const waiting = new Map();
    let number = 0;
    const act = {};
    for (const name of begin.acts) {
        act[name] = (values = {}) => new Promise(done => {
            number += 1;
            waiting.set(number, done);
            say({ say: 'act', number, name, values });
        });
    }

    let keeps;
    globalThis.hub = Object.freeze({
        /// What the program was given. It can change while the program runs.
        get data() { return data; },
        /// The addresses of the photos and files that the program was given, in the same order.
        get files() { return files; },
        /// Calls this now, and again whenever the data or the files are different.
        on_data(listener) {
            listeners.data.push(listener);
            listener(data);
        },
        /// `hub.act.save({ score })` does what the program was given under this name. Gives back `{ ok, said }`.
        act: Object.freeze(act),
        /// What `keep` got the last time, on any device.
        get kept() { return kept; },
        /// Remembers this for the next time.
        keep(value) {
            kept = value ?? null;
            keeps ??= setTimeout(() => {
                keeps = undefined;
                say({ say: 'keep', value: kept });
            }, 400);
        },
        get theme() { return theme; },
        on_theme(listener) {
            listeners.theme.push(listener);
            listener(theme);
        },
        /// Whether whoever looks wants no animations.
        get still() { return theme.still; },
        /// Fills all of the place that the program has.
        get box() {
            let box = document.getElementById('box');
            if (!box) {
                box = document.createElement('div');
                box.id = 'box';
                document.body.append(box);
            }
            return box;
        },
    });

    Object.defineProperty(globalThis, '__hear', {
        value(what) {
            if (what.tell === 'data') {
                ({ data, files } = what);
                tell('data', data);
            } else if (what.tell === 'theme') {
                theme = what.theme;
                document.getElementById('__theme').textContent = what.css;
                tell('theme', theme);
            } else if (what.tell === 'done') {
                waiting.get(what.number)?.({ ok: what.ok, said: what.said });
                waiting.delete(what.number);
            } else if (what.tell === 'ask') {
                say({ say: 'here', number: what.number });
            }
        },
    });

    // A page that belongs to no website has nowhere to store something, and even asking is an error. Many programs do it
    // without thinking, so they get a store that lasts as long as they run.
    for (const name of ['localStorage', 'sessionStorage']) {
        const all = new Map();
        const store = {
            getItem: key => all.get(String(key)) ?? null,
            setItem: (key, value) => void all.set(String(key), String(value)),
            removeItem: key => void all.delete(String(key)),
            clear: () => all.clear(),
            key: index => [...all.keys()][index] ?? null,
            get length() { return all.size; },
        };
        Object.defineProperty(globalThis, name, { value: store });
    }
    // Nobody could answer these, and a page that waits for an answer stands still.
    globalThis.alert = globalThis.confirm = globalThis.prompt = () => {
        broke("alert, confirm and prompt don't exist here. Show it in the page");
        return null;
    };

    // The window in which a browser lets people choose a color can't be seen in the app, so the page has its own.
    const choose_color = input => {
        document.getElementById('__colors')?.remove();
        const colors = document.createElement('div');
        colors.id = '__colors';
        colors.popover = 'auto';
        const pen = document.createElement('canvas').getContext('2d');
        for (const light of [92, 76, 60, 44, 28]) {
            for (const hue of [null, 0, 25, 45, 90, 145, 185, 215, 260, 320]) {
                const gray = { 92: 100, 28: 0 }[light] ?? light;
                pen.fillStyle = hue === null ? `hsl(0 0% ${gray}%)` : `hsl(${hue} 85% ${light}%)`;
                const color = pen.fillStyle;
                const button = document.createElement('button');
                button.type = 'button';
                button.style.background = color;
                button.ariaLabel = color;
                button.className = color === input.value ? 'is-now' : '';
                button.onclick = () => {
                    colors.hidePopover();
                    if (color === input.value) return;
                    input.value = color;
                    for (const kind of ['input', 'change']) input.dispatchEvent(new Event(kind, { bubbles: true }));
                };
                colors.append(button);
            }
        }
        colors.addEventListener('toggle', event => event.newState === 'closed' && colors.remove());
        document.body.append(colors);
        colors.showPopover();
        const from = input.getBoundingClientRect(), { offsetWidth: wide, offsetHeight: tall } = colors;
        const under = from.bottom + tall + 8 <= innerHeight ? from.bottom : from.top - tall - 8;
        colors.style.left = `${Math.max(4, Math.min(from.left, innerWidth - wide - 4))}px`;
        colors.style.top = `${Math.max(0, under)}px`;
    };
    addEventListener('click', event => {
        const input = event.target;
        if (!(input instanceof HTMLInputElement) || !['color', 'file'].includes(input.type)) return;
        event.preventDefault();
        if (input.type === 'color') choose_color(input);
        else broke("A program can't open files of the device. Give it photos and files with `files`");
    });

    // The app draws the pointer and scrolls what is around the page, so it has to know what the pointer is over.
    const wheels = new WeakSet();
    const listen = EventTarget.prototype.addEventListener;
    EventTarget.prototype.addEventListener = function (kind, ...rest) {
        if (kind === 'wheel' || kind === 'mousewheel') wheels.add(this ?? globalThis);
        return listen.call(this ?? globalThis, kind, ...rest);
    };
    let under = '';
    const look = target => {
        const found = { cursor: 'auto', up: false, down: false, turns: wheels.has(globalThis) || wheels.has(document) };
        if (target instanceof Element) {
            found.cursor = getComputedStyle(target).cursor;
            if (found.cursor === 'auto' && target.closest('input:not([type=range],[type=checkbox],[type=radio],[type=button]),textarea')) {
                found.cursor = 'text';
            }
        }
        for (let at = target; at instanceof Element; at = at.parentElement) {
            if (wheels.has(at) || at.onwheel) found.turns = true;
            if (at.scrollHeight > at.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(at).overflowY)) {
                found.up ||= at.scrollTop > 0;
                found.down ||= at.scrollTop + at.clientHeight < at.scrollHeight - 1;
            }
        }
        const now = JSON.stringify(found);
        if (now !== under) say({ say: 'under', ...found });
        under = now;
    };
    let at;
    addEventListener('pointermove', event => look(at = event.target), { capture: true, passive: true });
    addEventListener('scroll', () => look(at), { capture: true, passive: true });

    addEventListener('DOMContentLoaded', () => {
        const root = document.documentElement;
        const measure = () => {
            if (root.classList.contains('as-tall-as-needed')) say({ say: 'tall', height: document.body.offsetHeight });
        };
        // On a slow computer, the first change of size comes long after this.
        measure();
        say({ say: 'ready' });
        new ResizeObserver(measure).observe(document.body);
    });
}
