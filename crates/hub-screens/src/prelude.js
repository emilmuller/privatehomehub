// What the program of a screen can use. `open_screen` explains it to the AI, see guide.md.
(() => {
    const call = __call;
    delete globalThis.__call;

    // A program can cut a text in the middle of an emoji, and the hub cannot read half of one.
    const whole = (_, value) => typeof value === 'string' ? value.toWellFormed() : value;
    const json = value => JSON.stringify(value, whole);

    // So that a problem with the database is never mistaken for something the program says on purpose.
    class DataError extends Error {}
    const call_hub = (place, input) => {
        let answer;
        try {
            answer = call(place, json(input));
        } catch (error) {
            throw new DataError(error.message);
        }
        return JSON.parse(answer);
    };
    const query = place => (strings, ...values) =>
        call_hub(place, { strings: Array.isArray(strings) ? strings : [String(strings)], values });

    // QuickJS knows no countries. Spaces between thousands are understood in all of them.
    Number.prototype.toLocaleString = function (_, { minimumFractionDigits: least = 0, maximumFractionDigits: most } = {}) {
        const digits = Math.max(least, Math.min(most ?? Math.max(least, 2), 20));
        const [whole, rest = ''] = Math.abs(this).toFixed(digits).split('.');
        const kept = rest.replace(/0+$/, '').padEnd(least, '0');
        const grouped = whole.replace(/\B(?=(\d{3})+$)/g, '\u00a0');
        return `${this < 0 ? '\u2212' : ''}${grouped}${kept && `.${kept}`}`;
    };

    const isPlain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
    const tidy = parts => [parts].flat(Infinity)
        // `things.length && list(things)` leaves a 0 when there are none.
        .filter(part => part && part !== true)
        // Data can look like a design, but only html`…` makes one.
        .filter(part => part.part !== 'html' || __hub.is_design(part))
        .map(part => isPlain(part) ? made(part) : { part: 'text', text: part });
    // Whoever writes data instead of parts has to hear what a part is, and not only that this is none.
    const made = part => {
        if (part.part) return part;
        const names = Object.keys(part).slice(0, 4).join(', ');
        throw new TypeError(`{ ${names} } is data and not a part. Functions make parts from it, such as card("Clothes", [list([{ title: "Hat", text: "The warm one" }])])`);
    };
    // What a small program ends with, when it does not return anything.
    const last = program => {
        if (!program) return [];
        globalThis.state = remembered;
        try {
            return (0, eval)(program);
        } catch (error) {
            // It does return something in some cases, and this is another one.
            if (error instanceof SyntaxError) return [];
            throw error;
        } finally {
            delete globalThis.state;
        }
    };
    // A press gets to the app as data. A function would get lost on the way, and nobody could tell where.
    const press = act => {
        if (isPlain(act)) return act;
        if (typeof act === 'string' && act) return act_(act);
        const is = typeof act === 'function' ? 'a function' : act ? json(act) : 'nothing';
        throw new TypeError(`A press takes an action, such as act("add", { id: 1 }) or set({ open: true }), and this is ${is}`);
    };
    const act_ = (action, input = {}, more = {}) => ({ run: { action, with: input, ...more } });
    const with_press = (thing, ...names) => {
        const made = { ...thing };
        // `press: can_add && act("add")` leaves a false when it cannot.
        for (const name of names) if (made[name]) made[name] = press(made[name]); else delete made[name];
        return made;
    };
    const item = thing => {
        if (!isPlain(thing)) return { title: thing };
        const made = with_press(thing, 'press', 'check', 'uncheck');
        if (made.tags) made.tags = made.tags.filter(Boolean).map(tag => isPlain(tag) ? with_press(tag, 'press') : { text: tag });
        if (made.buttons) made.buttons = made.buttons.filter(Boolean);
        return made;
    };
    const items = list => (list ?? []).flat(Infinity).filter(Boolean).map(item);
    const form = (fields, done, more = {}) =>
        ({ ...more, fields: fields.filter(Boolean).map(f => isPlain(f) ? f : field(f)), done: press(done) });
    const field = (name, label = '', more = {}) => ({ name, label, ...more });

    /// The page of a program that runs on a device. A function goes there as it is written, so nothing around it exists
    /// there.
    const page_of = (what, { html = '', css = '' }) => {
        if (typeof what !== 'function') return String(what ?? '');
        const code = Function.prototype.toString.call(what).replace(/<\/(script)/gi, '<\\/$1').replaceAll('<!--', '<\\!--');
        // Runs once the page is there, wherever it is. Here, the lines of a mistake are those of the function.
        return `<script type="module">await (${code})(hub);</script>${css && `<style>${css}</style>`}${html}`;
    };
    const on_device = (what, { data = null, files = [], acts = {}, html, css, ratio, height, about = '', key = '' } = {}) => {
        const given = [files].flat().filter(Boolean);
        return {
            part: 'on_device',
            id: String(key),
            page: page_of(what, { html, css }),
            about,
            data: json(data ?? null),
            ...(given.length && { files: given }),
            acts: Object.entries(acts).filter(([, act]) => act).map(([name, act]) => ({ name, act: press(act) })),
            ratio: ratio ?? (height ? null : 16 / 10),
            height: height === 'auto' ? null : height,
        };
    };

    /// The same for the same text, and short.
    const mark_of = text => [...text].reduce((sum, letter) => (sum * 31 + letter.codePointAt(0)) >>> 0, 7).toString(36);
    /// A text for somebody, whoever it is, which people can change before it goes out. If what it is made of changes, it
    /// says something else, so what they had written into the old text stays with that one.
    const message_to = (who, text, { phone, email, subject, send } = {}) => {
        text = String(text ?? '');
        const name = `to ${who} ${mark_of(text)}`;
        const says = String(state()[name] ?? text);
        const with_text = Object.entries({ subject: email && subject, body: says }).filter(([, value]) => value);
        const more = `?${with_text.map(([key, value]) => `${key}=${encodeURIComponent(value.toWellFormed())}`).join('&')}`;
        const ways = [
            send && ['Send', send(says), 'send'],
            email && ['Email', { link: `mailto:${encodeURIComponent(email).replaceAll('%40', '@')}${more}` }, 'mail'],
            // Without a number they choose there who gets it.
            (phone || !(send || email)) && ['Text message', { link: `sms:${String(phone ?? '').replace(/[^+\d]/g, '')}${more}` }, 'messages'],
            ['Copy', { copy: says }, 'copy'],
        ];
        const buttons = ways.filter(Boolean).map(([label, act, icon], at) => ({ part: 'button', label, press: press(act), icon, primary: !at }));
        const written = { ...form([field(name, '', { kind: 'long', value: says })], { set: { to: {}, forget: [] } }), part: 'form', live: true };
        return { part: 'card', title: `To ${who}`, parts: [written, { part: 'row', parts: buttons }] };
    };

    const found = which => Array.isArray(which) ? { ids: which } : { search: which };

    // Dates are texts such as 2026-12-24. The time of day of a longer one does not matter here.
    const date = text => new Date(`${String(text).slice(0, 10)}T00:00:00Z`);
    const DAY = 24 * 60 * 60 * 1000;
    const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
    const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

    /// Whether somebody has pressed something, and the action of it runs.
    let acts = false;
    /// Looks something up in the app, or does something with it. While a page is drawn, that is what a press will do.
    const use = (name, input = {}, more = {}) => {
        const title = typeof more === 'string' ? more : more.title;
        const said = call_hub('use', { now: acts, name, input, title });
        if ('answer' in said) return said.answer;
        return acts ? undefined : { run: { action: 'hub.use', with: { name, input, title }, confirm: more.confirm } };
    };

    let zone = 'UTC';
    const dates = (repeat, first, more) => call_hub('dates', { repeat, first, zone, ...more });

    Object.assign(globalThis, {
        sql: query('own'),
        family_sql: query('family'),
        use,
        use_device: (id, command, to = null) => call_hub('device', { id, do: command, to }),

        text: (text, more = {}) => ({ part: 'text', text, ...more }),
        heading: text => ({ part: 'text', text, size: 'heading' }),
        markdown: text => ({ part: 'markdown', text }),
        row: (...parts) => ({ part: 'row', parts: tidy(parts) }),
        grid: (parts, more = {}) => ({ part: 'grid', parts: tidy(parts), ...more }),
        card: (title, parts, more = {}) => with_press({ part: 'card', title, parts: tidy(parts), ...more }, 'press'),
        list: (things, more = {}) => ({ part: 'list', items: items(things), ...more }),
        board: columns => ({
            part: 'board',
            columns: columns.filter(Boolean).map(column => ({ ...with_press(column, 'drop'), items: items(column.items) })),
        }),
        table: (columns, rows) => ({
            part: 'table',
            columns: columns.map(column => isPlain(column) ? column : { title: column }),
            rows: rows.map(row => Array.isArray(row) ? { cells: row } : with_press(row, 'press')),
        }),
        stat: (label, value, more = {}) => ({ part: 'stat', label, value, ...more }),
        progress: (value, more = {}) => ({ part: 'progress', value: Number(value) || 0, ...more }),
        chart: (kind, labels, series, more = {}) => ({
            part: 'chart',
            kind,
            labels,
            series: series.every(isPlain) ? series : [{ values: series }],
            ...more,
        }),
        button: (label, act, more = {}) => ({ part: 'button', label, press: press(act), ...more }),
        form: (fields, done, more) => ({ part: 'form', ...form(fields, done, more) }),
        fields: (fields, done, more) => ({ part: 'form', ...form(fields, done, more), live: true }),
        tabs: (name, options) => {
            const first = options[0];
            return { part: 'tabs', name, options, value: state()[name] ?? (isPlain(first) ? first.value : first) };
        },
        slider: (name, { least = 0, most = 100, value = least, ...more } = {}) =>
            ({ part: 'slider', name, least, most, ...more, value: Number(state()[name] ?? value) || 0 }),
        search: (name, placeholder) => ({ part: 'search', name, placeholder, value: state()[name] ?? '' }),
        empty: (title, more = {}) => ({ part: 'empty', title, ...more }),
        message_to,
        divider: () => ({ part: 'divider' }),
        event: (id, more = {}) => ({ part: 'event', id, ...more }),
        agenda: (from, until, more = {}) => ({ part: 'agenda', from, until, ...more }),
        photos: (which, more) => ({ part: 'photos', ...found(which), ...more }),
        files: (which, more) => ({ part: 'files', ...found(which), ...more }),
        attachments: (id, more = {}) => ({ part: 'attachments', id, ...more }),
        devices: (which = {}, more) => ({ part: 'devices', ...(Array.isArray(which) ? { ids: which } : which), ...more }),
        automation: (id, more = {}) => ({ part: 'automation', id, ...more }),
        drawing: (svg, about = '') => ({ part: 'drawing', svg, about }),
        on_device,

        field,
        act: act_,
        set: changes => ({ set: { to: changes, forget: Object.keys(changes).filter(name => changes[name] === undefined) } }),
        dialog: (fields, done, more) => ({ form: form(fields, done, more) }),
        ask: text => ({ ask: text }),
        screen: name => ({ screen: name }),
        link: address => ({ link: address }),
        copy: text => ({ copy: String(text) }),
        open_thing: (kind, id) => ({ open: { kind, id: String(id) } }),
        share: (id, name) => ({ share: { id, name } }),

        days_until: text => Math.round((date(text) - date(today)) / DAY),
        add_days: (text, days) => new Date(date(text).getTime() + days * DAY).toISOString().slice(0, 10),
        day: text => {
            if (!text) return '';
            const away = days_until(text), then = date(text);
            if (away >= -1 && away <= 1) return ['Yesterday', 'Today', 'Tomorrow'][away + 1];
            if (away > 1 && away < 7) return WEEKDAYS[then.getUTCDay()];
            // Nobody needs the year for a day in January when it is December.
            const is_clear = then.getUTCFullYear() === date(today).getUTCFullYear() || Math.abs(away) < 180, year = is_clear ? '' : ` ${then.getUTCFullYear()}`;
            return `${then.getUTCDate()} ${MONTHS[then.getUTCMonth()]}${year}`;
        },
        next_day: (repeat, first, after = null) => dates(repeat, first, { ask: 'next', after }),
        repeat_days: (repeat, first, from, to) => dates(repeat, first, { ask: 'days', from, to }),
        repeat_text: (repeat, first = today) => dates(repeat, first, { ask: 'text' }),
        /// A question about many things to which only an AI knows the answer, see guide.md. `of` is what it said about one of
        /// them so far, and `ask` says in a rule which ones there are.
        judgment: ({ title, question, answers }) => {
            const possible = Object.keys(answers), known = new Map();
            const asked = [question, ...possible.map(answer => `- ${answer}: ${answers[answer]}`)].join('\n');
            const words = thing => String(thing).trim().slice(0, 300);
            return {
                of(thing, place = everywhere[0]) {
                    if (!known.has(place)) {
                        const all = place.sql`select thing, answer from judgments where question = ${asked} and answer is not null`;
                        known.set(place, new Map(all.map(one => [one.thing, one.answer])));
                    }
                    const answer = known.get(place).get(words(thing));
                    return possible.includes(answer) ? answer : undefined;
                },
                ask(things) {
                    const all = [...new Set(things.map(words))].filter(Boolean);
                    if (all.length) sql`
                        insert into judgments (question, title, answers, thing)
                        select ${asked}, ${title}, ${possible}::text[], unnest(${all}::text[])
                        on conflict (question, thing) do update set wanted_on = current_date where judgments.wanted_on < current_date`;
                },
            };
        },
        /// What most families buy, with the words before it, such as `buy `.
        words_to_buy: () => call_hub('things', { text: null, words: [] }),
        /// Every single thing in a text such as "Buy milk, eggs and bread".
        things_in: (text, words) => call_hub('things', { text: String(text), words }),
    });

    let remembered = {};
    const state = () => remembered;
    const nothing = value => value === undefined ? null : value;

    globalThis.__hub = {
        press,
        begin(about) {
            remembered = about.state ?? {};
            zone = about.zone ?? 'UTC';
            Object.assign(globalThis, { me: about.me, today: about.today, now: about.now, zone, shared: about.shared, audience: about.audience });
            // Its own data comes first, and only a private screen that shows everything has more.
            globalThis.everywhere = [
                { at: null, audience, name: { home: 'Everyone at home', group: 'Everyone in the group', private: 'Private' }[audience], sql },
                ...(about.everywhere ?? []).map(({ place, ...one }) => ({ ...one, sql: query(place) })),
            ];
        },
        remember(state) {
            remembered = state ?? {};
        },
        state: () => json(remembered),
        act({ action, with: given, values }, actions) {
            acts = true;
            try {
                return this.does({ action, given, values }, actions);
            } finally {
                acts = false;
            }
        },
        does({ action, given, values }, actions) {
            if (action === 'hub.use') {
                use(given.name, { ...given.input, ...values }, given.title);
                return json({ said: null });
            }
            if (typeof actions?.[action] !== 'function') throw new Error(`No action named ${action}`);
            try {
                let repeats = action === 'plan' && values?.repeat;
                const input = new Proxy({ ...given, ...values }, {
                    get(all, name) {
                        repeats &&= name !== 'repeat';
                        return all[name];
                    },
                });
                const said = actions[action](input, remembered);
                // Somebody was told that it repeats, so a screen that knows nothing of it must not add it only once.
                if (repeats) throw new Error("This calendar doesn't support repeats");
                return json({ said: typeof said === 'string' ? said : null });
            } catch (error) {
                // `throw new Error("This is already on the list")` is for people. Everything else is a mistake.
                if (Object.getPrototypeOf(error) !== Error.prototype) throw error;
                return json({ refused: error.message });
            }
        },
        peek(change, view) {
            const before = remembered;
            remembered = { ...before, ...change };
            try {
                return this.view(view);
            } finally {
                remembered = before;
            }
        },
        calendar(calendar, from, to) {
            const all = (calendar(from, to) ?? []).flat(Infinity).filter(Boolean);
            return json(all.map(thing => with_press(item(thing), 'move')));
        },
        /// Which widgets there are. Without a list of them there is one.
        widgets(widgets) {
            const all = widgets ? [widgets() ?? []].flat(Infinity).filter(Boolean) : [{}];
            return json(all.map(({ id = '', open = {}, ...one }) => ({ ...one, id: String(id), open: open.set?.to ?? open })));
        },
        widget: (widget, id) => json({ parts: tidy(widget(id, remembered)), state: remembered }),
        notices(notices) {
            const all = (notices() ?? []).flat(Infinity).filter(Boolean);
            return json(all.map(thing => ({
                ...with_press(thing, 'press'),
                buttons: (thing.buttons ?? []).filter(Boolean).map(button => with_press(button, 'press', 'undo')),
            })));
        },
        brings: (has, adds, replaces, rules, example, everything) => json({
            ...has,
            everything,
            element: example ? { example } : null,
            adds: Object.keys(adds ?? {}),
            replaces,
            rules: typeof rules?.run === 'function' ? { when: [rules.when ?? []].flat(), every: rules.every ?? null } : null,
        }),
        add: (adds, spot, thing) => json({ parts: tidy(adds?.[spot]?.(thing, remembered)), state: remembered }),
        rule(rules) {
            const said = rules?.run();
            return json(typeof said === 'string' ? said : null);
        },
        changes: () => call_hub('changes', null),
        /// What an element looks like with its own example.
        sample: (draw, example) => json({
            parts: [{ part: 'html', inside: JSON.parse(__hub.draw(draw, example, [], remembered)) }],
            state: remembered,
        }),
        view: view => json({ parts: tidy(view(remembered) ?? last(view.whole)), state: remembered }),
        glance(glance) {
            const seen = glance();
            return json(nothing(isPlain(seen) || !seen ? seen || null : { big: seen }));
        },
    };
})();
