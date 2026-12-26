// Notes what somebody does on a page to sign in, and finds the same places again the next time. Of what they type for a
// password or a code it only says that they did. Runs in the same world as page.js, and after it.
(() => {
    const hub = globalThis.__hub;
    if (hub.way) return;
    const { clean, find, is_secret, is_seen, kind, label, number, short } = hub.parts;

    // Browsers know what a password is. Many other secrets only say it to people, in a few languages.
    const CODE = /passw|passor|lösen|kennwort|contrase|mot de passe|wachtwoord|kode|code|kod\b|código|codice|\b(pin|otp|tan|token|secret)\b/i;
    // A page can show what is in one, and it is still a secret.
    const secrets = new WeakSet();
    const is_theirs = element => {
        // A field for a single sign is one of several for a code.
        if (is_secret(element) || element.maxLength === 1) secrets.add(element);
        const names = ['name', 'id', 'placeholder', 'aria-label'].map(name => element.getAttribute?.(name));
        return secrets.has(element) || CODE.test([...names, ...[...element.labels ?? []].map(label => label.innerText)].join(' '));
    };

    const has_room = element => { const { width, height } = element.getBoundingClientRect(); return width > 1 && height > 1; };
    const is_there = element => [element, ...element.labels ?? [], ...element.children].some(e => has_room(e) && is_seen(e));
    const is_off = element => element.disabled || element.getAttribute('aria-disabled') === 'true';
    const what = element => kind(element) ?? '';
    const name = element => short(label(element), 120);
    // What the people who made the page call it. Some are made up anew each time.
    const mark = element => {
        const mark = element.getAttribute('data-testid') || element.id || element.getAttribute('name') || '';
        return mark.length > 60 || /\d{3,}|:/.test(mark) ? '' : mark;
    };

    function* all(root = document) {
        for (const element of root.querySelectorAll('*')) {
            yield element;
            if (element.shadowRoot) yield* all(element.shadowRoot);
            if (element.tagName === 'IFRAME') {
                let inner = null;
                try { inner = element.contentDocument; } catch {}
                if (inner) yield* all(inner);
            }
        }
    }

    // Everything that can be used now, and what it is called.
    const things = () => [...all()].filter(element => kind(element) && is_there(element));

    // Numbers change, such as how many messages there are.
    const same_name = (one, other) => one === other || one.replace(/\d+/g, '0') === other.replace(/\d+/g, '0');

    const places = (step, there) => {
        if (!step.kind) {
            const words = [...all()].filter(e => e.childElementCount === 0 && clean(e.textContent) === step.name);
            return words.filter(is_there);
        }
        const its = there.filter(element => what(element) === step.kind);
        const named = step.name ? its.filter(element => same_name(name(element), step.name)) : [];
        return named.length ? named : step.mark ? its.filter(element => mark(element) === step.mark) : [];
    };

    const value = element => element.tagName === 'SELECT'
        ? clean(element.selectedOptions[0]?.label) : element.value ?? clean(element.innerText);

    const record = tell => {
        let page = null;
        const fresh = () => { page = null; };
        const say = (does, element, extra) => {
            const it = { kind: what(element), name: name(element), mark: mark(element) };
            if (!it.kind) it.name = short(clean(element.innerText), 120);
            const same = places(it, things());
            const address = location.host + location.pathname;
            const step = { host: location.hostname, ...it, nth: Math.max(0, same.indexOf(element)), does, ...extra };
            // Whoever is back on a page where they have been before begins there anew.
            const news = page === address ? null : things().slice(0, 300).map(element => [what(element), name(element)]);
            page = address;
            tell(JSON.stringify({ step, address, things: news }));
        };

        const typed = new Map();
        const flush = () => {
            for (const [element, before] of typed) {
                if (is_theirs(element)) say('theirs', element);
                else if (value(element) !== before) say('fill', element, { value: value(element) });
            }
            typed.clear();
        };
        const first = event => event.composedPath()[0];
        const field = event => {
            const element = event.composedPath().find(e => e instanceof Element && ['field', 'choice'].includes(what(e)));
            return element && is_there(element) ? element : null;
        };

        // While it is still a password, before somebody lets the page show it.
        addEventListener('focusin', event => { const element = field(event); if (element) is_theirs(element); }, true);
        const before = new WeakMap();
        addEventListener('beforeinput', event => {
            const element = field(event);
            if (element && !typed.has(element)) before.set(element, value(element));
        }, true);
        addEventListener('input', event => {
            const element = field(event);
            if (element && what(element) === 'field' && !typed.has(element) && event.isTrusted) {
                is_theirs(element);
                typed.set(element, before.get(element) ?? null);
            }
        }, true);
        addEventListener('change', event => {
            const element = field(event);
            if (!element) return;
            if (element.tagName === 'SELECT') say('choose', element, { value: value(element) });
            // These take a day or a time all at once.
            else if (!event.isTrusted && /^(date|time|datetime-local|month|week|color|range)$/.test(element.type)) typed.set(element, null);
            flush();
        }, true);

        let entered = -Infinity;
        addEventListener('keydown', event => {
            const element = field(event);
            if (!event.isTrusted || event.key !== 'Enter' || !element || element.tagName === 'TEXTAREA') return;
            flush();
            entered = event.timeStamp;
            say('enter', element);
        }, true);
        addEventListener('click', event => {
            if (!event.isTrusted) return;
            // The browser presses the button of a form after Enter.
            if (event.detail === 0 && event.timeStamp - entered < 200) return;
            const path = event.composedPath().filter(e => e instanceof Element);
            // Whatever a label belongs to is pressed right after it.
            const target = path.find(e => kind(e)) ?? (path.some(e => e.tagName === 'LABEL' && e.control) ? null : first(event));
            if (!target || ['field', 'choice', 'file'].includes(what(target))) return;
            const words = clean(target.innerText);
            if (!kind(target) && (!words || words.length > 80 || target.childElementCount)) return;
            flush();
            say('press', target);
        }, true);
        addEventListener('pagehide', flush, true);
        addEventListener('pageshow', event => { if (event.persisted) fresh(); }, true);
    };

    hub.way = {
        record,

        focus: n => { find(n).focus(); return true; },

        // Which of these steps can be done here now, and whether the page waits for something that only the person knows.
        look(steps) {
            const there = things();
            const found = steps.map(step => {
                if (step.host !== location.hostname) return null;
                const element = places(step, there)[step.nth] ?? null;
                if (!element) return null;
                const is_done = (step.does === 'fill' || step.does === 'choose') && value(element) === step.value;
                return { number: number(element), is_off: is_off(element), is_done };
            });
            const fields = there.filter(element => what(element) === 'field' && !is_off(element));
            return {
                address: location.href, found,
                asks: fields.some(is_theirs), wants_password: fields.some(element => element.type === 'password'),
                rests: document.readyState === 'loading' ? 0 : hub.rests(),
            };
        },
    };
})();
