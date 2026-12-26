// What a program uses to design something of its own: html`…` and what goes into it. `designing.md` explains it to the AI.
//
// The template is taken apart here, and hub-design turns the result into what the apps draw. A value that is filled in
// stays a value. It is never read as HTML, whatever is in it.
(() => {
    const hub = globalThis.__hub;
    const HOLE = '\ue000';
    // These have nothing in them, so nobody has to close them.
    const EMPTY = new Set(['br', 'hr', 'img', 'icon', 'photo', 'input', 'link', 'meta', 'wbr', 'source', 'col']);
    // The next one of them, or the end of what is around them, closes these.
    const LOOSE = new Set(['p', 'li', 'td', 'th', 'tr', 'dt', 'dd', 'option', 'tbody', 'thead']);
    const LETTERS = {
        amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: '\u00a0', middot: '·', bull: '•', times: '×', deg: '°',
        ndash: '–', mdash: '—', hellip: '…', rarr: '→', larr: '←', uarr: '↑', darr: '↓', copy: '©', euro: '€', thinsp: '\u2009',
        frac12: '½', plusmn: '±', check: '✓', star: '☆', starf: '★', hearts: '♥', laquo: '«', raquo: '»',
    };
    const readable = text => text.replace(/&(#x?[\da-f]+|\w+);/gi, (whole, name) => {
        if (name[0] !== '#') return LETTERS[name] ?? whole;
        const number = name[1].toLowerCase() === 'x' ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10);
        return number > 0 && number < 0x110000 ? String.fromCodePoint(number) : whole;
    });

    /// The template as a tree. Where a value goes, there is its number.
    const parse = strings => {
        const text = strings.map(part => part.replaceAll(HOLE, '')).join(HOLE);
        const root = { tag: '', inside: [] };
        const open = [root];
        let at = 0, hole = 0;
        const pieces = part => part.split(HOLE).flatMap((words, index) => {
            const number = index ? [hole++] : [];
            return words ? [...number, readable(words)] : number;
        });
        const match = pattern => {
            pattern.lastIndex = at;
            const found = pattern.exec(text);
            if (found) at = pattern.lastIndex;
            return found;
        };
        const close = () => {
            const done = open.pop();
            if (!LOOSE.has(done.tag)) throw new Error(`html: <${done.tag}> is not closed`);
        };
        while (at < text.length) {
            const next = text.indexOf('<', at);
            const until = next < 0 ? text.length : next;
            const here = open[open.length - 1].inside;
            here.push(...pieces(text.slice(at, until)));
            at = until;
            if (next < 0) break;
            const comment = match(/<!--[^]*?-->|<![^>]*>/y);
            if (comment) {
                hole += comment[0].split(HOLE).length - 1;
                continue;
            }
            const end = match(/<\/\s*([\w:-]+)\s*>/y);
            if (end) {
                const tag = end[1];
                if (EMPTY.has(tag)) continue;
                if (!open.some(one => one.tag === tag)) throw new Error(`html: </${tag}> closes nothing`);
                while (open[open.length - 1].tag !== tag) close();
                open.pop();
                continue;
            }
            const start = match(/<([a-z][\w:-]*)/iy);
            if (!start) {
                here.push('<');
                at += 1;
                continue;
            }
            const element = { tag: start[1], attrs: [], inside: [] };
            for (;;) {
                match(/\s+/y);
                if (match(/\/?>/y)) break;
                const spread = match(new RegExp(`\\.\\.\\.${HOLE}`, 'y'));
                if (spread) {
                    element.attrs.push(['...', [hole++]]);
                    continue;
                }
                const name = match(new RegExp(`[^\\s=>/"'${HOLE}]+`, 'y'));
                if (!name) throw new Error(`html: <${element.tag}> has something in it that is no attribute, near “${text.slice(at, at + 20).replaceAll(HOLE, '${…}')}”`);
                const given = match(/\s*=\s*(?:"([^"]*)"|'([^']*)'|((?:[^\s>/]|\/(?!>))+))/y);
                element.attrs.push([name[0], given ? pieces(given[1] ?? given[2] ?? given[3]) : [true]]);
            }
            const closed = text[at - 2] === '/';
            if (LOOSE.has(element.tag)) {
                const last = open[open.length - 1];
                const pairs = { dt: 'dd', dd: 'dt', td: 'th', th: 'td' };
                if (last.tag === element.tag || pairs[element.tag] === last.tag) open.pop();
            }
            open[open.length - 1].inside.push(element);
            if (closed || EMPTY.has(element.tag)) continue;
            if (/^(style|script)$/i.test(element.tag)) {
                const rest = text.toLowerCase().indexOf(`</${element.tag.toLowerCase()}`, at);
                const skipped = text.slice(at, rest < 0 ? text.length : rest);
                hole += skipped.split(HOLE).length - 1;
                at += skipped.length;
            }
            open.push(element);
        }
        while (open.length > 1) close();
        return root.inside;
    };

    const isObject = value => value !== null && typeof value === 'object';
    /// A number that changes with the time, written into an attribute or a style.
    class During {
        constructor(...given) {
            this.given = given;
        }
        toString() {
            return `during(${this.given.join(',')})`;
        }
    }
    const moment = value => {
        const text = value instanceof Date ? value.toISOString() : String(value ?? '');
        if (!/^[\w:.+ -]+$/.test(text)) throw new Error(`“${text}” is no moment. Write 2026-12-24T18:00 or an exact time`);
        return text;
    };

    // Designs that came from html`…`. Something out of a database can look like one, but is only data.
    const designs = new WeakSet();
    const design = inside => {
        const made = { part: 'html', inside };
        designs.add(made);
        return made;
    };
    /// What a value in the middle of a template is.
    const content = value => {
        if (value === null || value === undefined || typeof value === 'boolean') return [];
        if (Array.isArray(value)) return value.flatMap(content);
        if (!isObject(value)) return [String(value)];
        if (designs.has(value)) return value.inside;
        if (value.part && value.part !== 'html' || value.live) return [value];
        throw new Error(`html\`…\` cannot show ${JSON.stringify(value).slice(0, 80)}. Say which text of it is meant`);
    };
    const styled = style => Object.entries(style)
        .filter(([, value]) => value !== null && value !== undefined && value !== false)
        .map(([name, value]) => `${name.replace(/[A-Z]/g, letter => `-${letter.toLowerCase()}`)}: ${value}`)
        .join('; ');
    /// What a value in an attribute is, as text.
    const written = (value, name) => {
        if (value === null || value === undefined || value === false) return '';
        if (Array.isArray(value)) return value.filter(Boolean).map(one => written(one, name)).join(' ');
        if (isObject(value) && !(value instanceof During)) {
            if (value.live) throw new Error(`${name}: countdown, ago and clock are words. Use during(from, until, first, last) here`);
            return name === 'style' ? styled(value) : JSON.stringify(value);
        }
        return String(value);
    };
    const PRESS = /^(press|undo|on-?click)$/i;
    const attribute = (tag, name, parts, values) => {
        const isOwn = tag.includes('-');
        if (parts.length > 1 || typeof parts[0] === 'string') {
            if (PRESS.test(name)) {
                if (parts.length > 1) throw new Error(`${name} on <${tag}>: write ${name}=\${act("name", { … })}`);
                return hub.press(parts[0]);
            }
            return parts.map(part => typeof part === 'number' ? written(values[part], name) : part).join('');
        }
        if (!parts.length) return '';
        if (parts[0] === true) return true;
        const value = values[parts[0]];
        if (value === null || value === undefined || value === false) return undefined;
        if (PRESS.test(name)) return hub.press(value);
        return isOwn && !(value instanceof During) ? value : written(value, name);
    };
    const fill = (nodes, values) => nodes.flatMap(node => {
        if (typeof node === 'string') return [node];
        if (typeof node === 'number') return content(values[node]);
        const attrs = {};
        for (const [name, parts] of node.attrs) {
            if (name === '...') {
                Object.assign(attrs, values[parts[0]]);
                continue;
            }
            const value = attribute(node.tag, name, parts, values);
            if (value !== undefined) attrs[name] = value === true && !node.tag.includes('-') ? 'true' : value;
        }
        return [{ tag: node.tag, attrs, inside: fill(node.inside, values) }];
    });

    // The same place in a program always has the same template, so a long list is read only once.
    const known = new WeakMap();
    Object.assign(globalThis, {
        html: (strings, ...values) => {
            if (!Array.isArray(strings)) throw new Error('html is written before a text in ``, such as html`<p>Hello</p>`');
            if (!known.has(strings)) known.set(strings, parse(strings));
            return design(fill(known.get(strings), values));
        },
        element: (name, given = {}) => {
            const attrs = { ...given };
            if (attrs.press) attrs.press = hub.press(attrs.press);
            return design([{ tag: String(name), attrs, inside: [] }]);
        },
        during: (from, until, first = 0, last = 1) => new During(moment(from), moment(until), Number(first) || 0, Number(last) || 0),
        countdown: (until, part = null) => ({ live: { until: moment(until), part } }),
        ago: since => ({ live: { since: moment(since) } }),
        clock: (zone = null, { seconds = false } = {}) => ({ live: { clock: zone, seconds } }),
    });

    hub.is_design = value => designs.has(value);

    /// Draws a saved element with what it is given.
    hub.draw = (draw, given, inside, state) => {
        hub.remember(state);
        // A design that was handed over is still one.
        const again = value => {
            if (Array.isArray(value)) return value.map(again);
            if (!isObject(value)) return value;
            if (value.part === 'html') return design(value.inside);
            return Object.fromEntries(Object.entries(value).map(([name, one]) => [name, again(one)]));
        };
        const props = { ...again(given), children: inside?.length ? design(inside) : null };
        return JSON.stringify(content(draw(props, state ?? {})), (_, value) => typeof value === 'string' ? value.toWellFormed() : value);
    };
})();
