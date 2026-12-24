// What the program of a plugin can use. `look_at_plugins` explains it to the AI, see guide.md.
(() => {
    const call = __call;
    delete globalThis.__call;

    const whole = (_, value) => typeof value === 'string' ? value.toWellFormed() : value;
    const json = value => JSON.stringify(value === undefined ? null : value, whole);

    // The other side did not answer, or not as it should. Nobody has to repair the program for that.
    class OutsideError extends Error {}
    // Somebody has to enter something more.
    class Asks extends Error {}

    const hub = (what, input) => {
        const { good, bad, outside } = JSON.parse(call(what, json(input)));
        if (outside !== undefined) throw new OutsideError(outside);
        if (bad !== undefined) throw new TypeError(bad);
        return good;
    };

    const request = (address, { method = 'GET', headers = {}, query, json: value, form, body, user, seconds } = {}) => {
        const answer = hub('request', { address, method, headers, query, json: value, form, body, user, seconds });
        answer.ok = answer.status >= 200 && answer.status < 300;
        answer.json = () => {
            try {
                return JSON.parse(answer.text);
            } catch {
                throw new OutsideError('The answer cannot be understood');
            }
        };
        return answer;
    };
    const good = answer => {
        if (answer.ok) return answer.text.trim() ? answer.json() : null;
        const known = { 401: 'The sign-in is not accepted', 403: 'This is not allowed there', 404: 'It is not there' };
        throw new OutsideError(known[answer.status] ?? `It answered with an error (${answer.status})`);
    };

    const rows = list => [list].flat(Infinity).filter(Boolean);

    Object.assign(globalThis, {
        OutsideError,
        request,
        get: (address, more) => good(request(address, more)),
        post: (address, value, more) => good(request(address, { method: 'POST', json: value, ...more })),
        socket: (address, { headers = {} } = {}) => {
            const line = hub('connect', { address, headers });
            return {
                send: value => hub('send', typeof value === 'string' ? { line, text: value } : { line, json: value }),
                receive: (seconds = 60) => {
                    const text = hub('receive', { line, seconds });
                    if (text === null) return null;
                    try {
                        return JSON.parse(text);
                    } catch {
                        return text;
                    }
                },
                close: () => hub('close', { line }),
            };
        },

        save: (table, list) => hub('save', { table, rows: rows(list) }),
        replace: (table, list) => hub('replace', { table, rows: rows(list) }),
        remove: (table, keys) => hub('remove', { table, keys: rows(keys) }),
        rows: table => hub('rows', { table }),

        // From now on the setting has the new value, and the program sees only its mark.
        keep: (name, value) => { settings[name] = hub('keep', { name, value: value ?? null }); },
        ask_for: (setting, why) => { throw Object.assign(new Asks(why), { setting }); },
        wait: seconds => hub('wait', { seconds }),
        today: () => hub('today', null),
        log: (...words) => hub('log', words.map(word => typeof word === 'string' ? word : json(word)).join(' ')),
    });
    globalThis.console = { log, info: log, warn: log, error: log, debug: log };

    globalThis.field = (name, label = '', more = {}) => ({ name, label, ...more });

    globalThis.__hub = {
        about: (plugin, has) => json({ ...plugin, has }),
        run(does) {
            try {
                const done = does();
                if (done instanceof Promise) throw new TypeError('Leave out async and await: everything here waits by itself');
                return json({ done });
            } catch (error) {
                if (error instanceof Asks) return json({ asks: { setting: error.setting, why: error.message } });
                // `throw new Error("The door is blocked")` is for people. Everything else is a mistake.
                const plain = error instanceof OutsideError || Object.getPrototypeOf(error ?? 0) === Error.prototype;
                if (plain && error.message) return json({ refused: error.message });
                throw error;
            }
        },
    };
})();
