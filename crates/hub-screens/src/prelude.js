// What the program of a screen can use. `open_screen` explains it to the AI, see guide.md.
(() => {
    const call = __call;
    delete globalThis.__call;

    const query = place => (strings, ...values) =>
        JSON.parse(call(place, JSON.stringify({ strings: Array.isArray(strings) ? strings : [String(strings)], values })));

    const isPlain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
    const tidy = parts => [parts].flat(Infinity)
        // `things.length && list(things)` leaves a 0 when there are none.
        .filter(part => part && part !== true)
        .map(part => isPlain(part) ? part : { part: 'text', text: part });
    const press = act => typeof act === 'string' ? act_(act) : act;
    const act_ = (action, input = {}, more = {}) => ({ run: { action, with: input, ...more } });
    const with_press = (thing, ...names) => {
        const made = { ...thing };
        for (const name of names) if (made[name] !== undefined && made[name] !== null) made[name] = press(made[name]);
        return made;
    };
    const item = thing => {
        if (!isPlain(thing)) return { title: thing };
        const made = with_press(thing, 'press', 'check');
        if (made.tags) made.tags = made.tags.filter(Boolean).map(tag => isPlain(tag) ? tag : { text: tag });
        if (made.buttons) made.buttons = made.buttons.filter(Boolean);
        return made;
    };
    const items = list => (list ?? []).flat(Infinity).filter(Boolean).map(item);
    const form = (fields, done, more = {}) =>
        ({ ...more, fields: fields.filter(Boolean).map(f => isPlain(f) ? f : field(f)), done: press(done) });
    const field = (name, label = '', more = {}) => ({ name, label, ...more });

    // Dates are texts such as 2026-12-24. The time of day of a longer one does not matter here.
    const date = text => new Date(`${String(text).slice(0, 10)}T00:00:00Z`);
    const DAY = 24 * 60 * 60 * 1000;
    const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
    const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

    Object.assign(globalThis, {
        sql: query('own'),
        family_sql: query('family'),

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
        tabs: (name, options) => {
            const first = options[0];
            return { part: 'tabs', name, options, value: state()[name] ?? (isPlain(first) ? first.value : first) };
        },
        search: (name, placeholder) => ({ part: 'search', name, placeholder, value: state()[name] ?? '' }),
        empty: (title, more = {}) => ({ part: 'empty', title, ...more }),
        divider: () => ({ part: 'divider' }),

        field,
        act: act_,
        set: changes => ({ set: changes }),
        dialog: (fields, done, more) => ({ form: form(fields, done, more) }),
        ask: text => ({ ask: text }),
        screen: name => ({ screen: name }),

        days_until: text => Math.round((date(text) - date(today)) / DAY),
        add_days: (text, days) => new Date(date(text).getTime() + days * DAY).toISOString().slice(0, 10),
        day: text => {
            if (!text) return '';
            const away = days_until(text), then = date(text);
            if (away >= -1 && away <= 1) return ['Yesterday', 'Today', 'Tomorrow'][away + 1];
            if (away > 1 && away < 7) return WEEKDAYS[then.getUTCDay()];
            const year = then.getUTCFullYear() === date(today).getUTCFullYear() ? '' : ` ${then.getUTCFullYear()}`;
            return `${then.getUTCDate()} ${MONTHS[then.getUTCMonth()]}${year}`;
        },
    });

    let remembered = {};
    const state = () => remembered;
    const nothing = value => value === undefined ? null : value;

    globalThis.__hub = {
        begin(about) {
            remembered = about.state ?? {};
            Object.assign(globalThis, { me: about.me, today: about.today, now: about.now });
        },
        act({ action, with: given, values }, actions) {
            if (typeof actions?.[action] !== 'function') throw new Error(`There is no action called ${action}`);
            const said = actions[action]({ ...given, ...values }, remembered);
            return typeof said === 'string' ? said : null;
        },
        view: view => JSON.stringify({ parts: tidy(view(remembered)), state: remembered }),
        glance(glance) {
            const seen = glance();
            return JSON.stringify(nothing(isPlain(seen) || !seen ? seen || null : { big: seen }));
        },
    };
})();
