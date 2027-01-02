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

    const request = (address, { method = 'GET', headers = {}, json: value, ...more } = {}) => {
        const answer = hub('request', { address, method, headers, json: value, ...more });
        answer.ok = answer.status >= 200 && answer.status < 300;
        answer.json = () => {
            try {
                return JSON.parse(answer.text);
            } catch {
                throw new OutsideError('The response is invalid JSON');
            }
        };
        return answer;
    };
    const good = answer => {
        if (answer.ok) return answer.text.trim() ? answer.json() : null;
        const known = { 401: 'The sign-in was rejected', 403: 'Access denied', 404: 'Not found' };
        throw new OutsideError(known[answer.status] ?? `The service returned an error (${answer.status})`);
    };

    // Like a browser that nobody has used yet. It keeps cookies, and goes on until there is a page or an address that only an
    // app understands.
    const browser = () => {
        const jar = new Map();
        const host_of = address => address.match(/^https?:\/\/([^/?#:]+)/)?.[1].toLowerCase();
        const take = (host, cookie) => {
            const [pair, ...rules] = cookie.split(';').map(part => part.trim());
            const [name] = pair.split('=', 1);
            const rule = wanted => rules.find(it => it.toLowerCase().startsWith(`${wanted}=`))?.slice(wanted.length + 1);
            const domain = rule('domain')?.replace(/^\./, '').toLowerCase();
            const is_over = rule('max-age') <= 0 || Date.parse(rule('expires')) < Date.now();
            const place = domain && `.${host}`.endsWith(`.${domain}`) ? domain : host;
            if (is_over) jar.delete(`${place} ${name}`);
            else jar.set(`${place} ${name}`, { pair, fits: at => at === host || !!domain && `.${at}`.endsWith(`.${place}`) });
        };
        return {
            open(address, more = {}) {
                for (let step = 0; step < 20; step++) {
                    const host = host_of(address);
                    if (!host) return { status: 200, ok: true, address, text: '' };
                    const cookie = [...jar.values()].filter(it => it.fits(host)).map(it => it.pair).join('; ');
                    const headers = { ...more.headers, ...(cookie && { cookie }) };
                    const answer = request(address, { ...more, headers, one_step: true });
                    answer.cookies.forEach(cookie => take(host, cookie));
                    if (!answer.next) return answer;
                    // What was sent there isn't for the next one.
                    [address, more] = [answer.next, {}];
                }
                throw new OutsideError('It redirects too many times');
            },
        };
    };

    const rows = list => [list].flat(Infinity).filter(Boolean);

    Object.assign(globalThis, {
        OutsideError,
        request,
        get: (address, more) => good(request(address, more)),
        post: (address, value, more) => good(request(address, { method: 'POST', json: value, ...more })),
        browser,
        proof: () => hub('proof', null),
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
        try_later: (seconds, why) => { throw Object.assign(new OutsideError(why), { again: seconds }); },
        ask_for: (setting, why) => { throw Object.assign(new Asks(why), { setting }); },
        wait: seconds => hub('wait', { seconds }),
        today: () => hub('today', null),
        local_time: at => hub('local_time', new Date(at).toISOString()),
        moment: at => hub('moment', at),
        log: (...words) => hub('log', words.map(word => typeof word === 'string' ? word : json(word)).join(' ')),
    });
    globalThis.console = { log, info: log, warn: log, error: log, debug: log };

    globalThis.field = (name, label = '', more = {}) => ({ name, label, ...more });

    globalThis.__hub = {
        about: (plugin, has) => json({ ...plugin, has }),
        run(does) {
            try {
                const done = does();
                if (done instanceof Promise) throw new TypeError('Leave out async and await: every call here already waits');
                return json({ done });
            } catch (error) {
                if (error instanceof Asks) return json({ asks: { setting: error.setting, why: error.message } });
                // `throw new Error("The door is blocked")` is for people. Everything else is a mistake.
                const plain = error instanceof OutsideError || Object.getPrototypeOf(error ?? 0) === Error.prototype;
                if (plain && error.message) return json({ refused: error.message, again: error.again });
                throw error;
            }
        },
    };
})();
