// Notes what somebody does on a page to sign in, and finds the same places again the next time. Of what they type for a
// password or a code it only says that they did. Runs in the same world as page.js, and after it.
(() => {
    const hub = globalThis.__hub;
    if (hub.way) return;
    const { clean, find, is_secret, is_seen, kind, label, number, short, words_of } = hub.parts;

    // Browsers know what a password is. Some fields only say it to people, in the words of their language.
    const PASSWORD = new RegExp(['passw', 'passor', 'passphrase', 'lösen', 'adgangsk', 'kennwort', 'contrase', 'senha', 'mot de passe',
        'wachtwoord', 'salasana', 'parool', 'parol', 'jelsz', 'heslo', 'hasł', 'geslo', 'lozink', 'slapta', '[şs]ifre', 'парол', 'лозинк',
        'құпия', 'συνθηματ', 'סיסמ', 'كلمة (ال)?(مرور|سر)', 'رمز عبور', 'گذرواژه', 'パスワード', '暗証', '密[码碼]', '口令', '비밀번호', '암호',
        'รหัสผ่าน', 'mật khẩu', 'sandi', 'katalaluan', 'पासवर्ड', 'পাসওয়ার্ড', 'கடவுச்சொல்', 'nenosiri', '\\bpin\\b', '\\bпин\\b'].join('|'), 'i');
    // The same word can also stand for a number that says who somebody is.
    const CODE = new RegExp(['code', 'kode', 'koodi', 'kood\\b', '\\bkod', 'kód', 'código', 'codice', 'код', 'κωδικ', 'קוד', 'رمز', 'کد', 'コード',
        '認証', '验证', '驗證', '코드', '인증', 'รหัส', 'mã', 'कोड', 'কোড', '\\b(otp|tan|token|secret|totp|2fa|mfa)\\b'].join('|'), 'i');
    const NAME = /(^|\s)(username|email)(\s|$)/;
    const names = element => [...['name', 'id', 'placeholder', 'aria-label'].map(name => element.getAttribute?.(name)),
        ...[...element.labels ?? []].map(words_of)].join(' ');
    const is_masked = element => !['none', '', undefined].includes(getComputedStyle(element).webkitTextSecurity);
    const is_name = element => element.type === 'email' || NAME.test(element.autocomplete ?? '');
    // A page can show what is in one, and it is still a secret.
    const secrets = new WeakSet();
    const is_secret_for_sure = element => {
        // A field for a single sign is one of several for a code.
        if (is_secret(element) || element.maxLength === 1 || is_masked(element)) secrets.add(element);
        return secrets.has(element) || PASSWORD.test(names(element));
    };
    const is_theirs = element => is_secret_for_sure(element) || !is_name(element) && CODE.test(names(element));
    // What may be noted of what they have entered. A page in a language that nobody has thought of here does not say that it
    // asks for a code, but codes are short, and people say who they are first.
    const sort = (element, text) => {
        if (is_secret_for_sure(element)) return 'secret';
        if (is_name(element)) return 'name';
        if (CODE.test(names(element))) return text.length > 8 ? 'unsure' : 'secret';
        return /^\p{Nd}{3,8}$/u.test(text.replace(/[\s.-]/g, '')) ? 'unsure' : 'name';
    };

    // Somebody has to show that they are no program, so no program does it for them.
    const is_check = /captcha|challenges\.cloudflare\.com|arkoselabs|geetest/i.test(location.host + location.pathname);

    // Some websites let people press a password on the page. Every key says one sign, or nothing at all, and what they press is
    // as secret as what they type.
    const KEYS = 9;
    const sign = element => clean(element.innerText) || clean(element.getAttribute('aria-label'))
        || clean(element.querySelector?.('img[alt]')?.getAttribute('alt')) || clean(element.getAttribute('alt'));
    const is_key = element => [...sign(element)].length <= 1 && !['field', 'choice', 'checkbox', 'radio'].includes(what(element)) && has_room(element);
    const pad_of = key => {
        if (!is_key(key)) return null;
        for (let around = key.parentElement, up = 0; around && up < 4; around = around.parentElement, up++) {
            if ([...around.querySelectorAll(key.tagName)].filter(is_key).length >= KEYS) return around;
        }
        return null;
    };
    const pads = () => {
        const found = new Set();
        for (const element of all()) {
            if ([...clean(element.textContent)].length > 1 || [...found].some(pad => pad.contains(element))) continue;
            const pad = (what(element) || element.childElementCount === 0) && is_there(element) ? pad_of(element) : null;
            if (pad) found.add(pad);
        }
        return [...found];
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
        if (step.kind === 'pad') return pads();
        if (step.kind === 'check') return is_check ? [document.body] : [];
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
        // Two pages can tell in another order than they were used, so each step says when it was, by the clock of the computer.
        // Events have a time as well, but on a busy computer a press can have an earlier one than the letters before it.
        const clock = () => performance.timeOrigin + performance.now();
        const say = (does, element, at, extra, is_unsure = false) => {
            const it = { kind: what(element), name: name(element), mark: mark(element) };
            if (!it.kind) it.name = short(clean(element.innerText), 120);
            if (is_check) [does, element, it.kind, it.name, it.mark, extra] = ['theirs', document.body, 'check', '', '', {}];
            else if (does === 'theirs' && !['field', 'choice'].includes(it.kind)) [it.kind, it.name, it.mark] = ['pad', '', ''];
            const same = places(it, things());
            const address = location.host + location.pathname;
            const step = { host: location.hostname, ...it, nth: Math.max(0, same.indexOf(element)), does, ...extra };
            // Whoever is back on a page where they have been before begins there anew.
            const news = page === address ? null : things().slice(0, 300).map(element => [what(element), name(element)]);
            page = address;
            tell(JSON.stringify({ step, address, at, things: news, is_unsure }));
        };

        const typed = new Map();
        const flush = () => {
            for (const [element, { before, at }] of typed) {
                const text = value(element), is = sort(element, text);
                if (is === 'secret') say('theirs', element, at);
                else if (text !== before) say('fill', element, at, { value: text }, is === 'unsure');
            }
            typed.clear();
        };
        const first = event => event.composedPath()[0];
        const field = event => {
            const element = event.composedPath().find(e => e instanceof Element && ['field', 'choice'].includes(what(e)));
            return element && is_there(element) ? element : null;
        };

        // While it is still a password, before somebody lets the page show it.
        addEventListener('focusin', event => { const element = field(event); if (element) is_secret_for_sure(element); }, true);
        const before = new WeakMap();
        addEventListener('beforeinput', event => {
            const element = field(event);
            if (element && !typed.has(element)) before.set(element, value(element));
        }, true);
        addEventListener('input', event => {
            const element = field(event);
            if (element && what(element) === 'field' && !typed.has(element) && event.isTrusted) {
                is_secret_for_sure(element);
                typed.set(element, { before: before.get(element) ?? null, at: clock() });
            }
        }, true);
        addEventListener('change', event => {
            const element = field(event);
            if (!element) return;
            if (element.tagName === 'SELECT') say('choose', element, clock(), { value: value(element) });
            // These take a day or a time all at once.
            else if (!event.isTrusted && /^(date|time|datetime-local|month|week|color|range)$/.test(element.type)) {
                typed.set(element, { before: null, at: clock() });
            }
            flush();
        }, true);

        let entered = -Infinity;
        addEventListener('keydown', event => {
            const element = field(event);
            if (!event.isTrusted || event.key !== 'Enter' || !element || element.tagName === 'TEXTAREA') return;
            flush();
            entered = event.timeStamp;
            say('enter', element, clock());
        }, true);
        addEventListener('click', event => {
            if (!event.isTrusted) return;
            // The browser presses the button of a form after Enter.
            if (event.detail === 0 && event.timeStamp - entered < 200) return;
            const path = event.composedPath().filter(e => e instanceof Element);
            const pad = path.slice(0, 4).map(pad_of).find(Boolean);
            if (pad) {
                flush();
                return say('theirs', pad, clock());
            }
            // Whatever a label belongs to is pressed right after it.
            const target = path.find(e => kind(e)) ?? (path.some(e => e.tagName === 'LABEL' && e.control) ? null : first(event));
            if (!target || ['field', 'choice', 'file'].includes(what(target))) return;
            const words = clean(target.innerText);
            if (!kind(target) && (!words || words.length > 80 || target.childElementCount)) return;
            flush();
            say('press', target, clock());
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
                asks: fields.some(is_theirs), is_open: fields.some(element => !value(element)),
                wants_password: fields.some(element => element.type === 'password'),
                rests: document.readyState === 'loading' ? 0 : hub.rests(),
            };
        },
    };
})();
