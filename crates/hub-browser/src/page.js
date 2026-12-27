// Reads a page for the AI and finds what it wants to use. This runs in a world of its own inside the page: the page
// cannot see it, and nothing the page redefined has any effect here.
(() => {
    if (globalThis.__hub) return;

    const things = [];
    const numbers = new WeakMap();
    const number = element => {
        if (!numbers.has(element)) {
            things.push(new WeakRef(element));
            numbers.set(element, things.length);
        }
        return numbers.get(element);
    };

    let changed = performance.now();
    const watch = () => new MutationObserver(() => { changed = performance.now(); })
        .observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    watch();

    const clean = text => (text ?? '').replace(/\s+/g, ' ').trim();
    const short = (text, most = 160) => text.length > most ? `${text.slice(0, most).trimEnd()}…` : text;
    const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK', 'CANVAS', 'AUDIO', 'OBJECT', 'EMBED']);
    const USED = new Set(['button', 'link', 'checkbox', 'radio', 'switch', 'tab', 'menuitem', 'menuitemcheckbox',
        'menuitemradio', 'option', 'combobox', 'textbox', 'searchbox', 'slider', 'spinbutton', 'treeitem', 'gridcell']);

    const is_seen = element => {
        if (element.checkVisibility && !element.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
        return element.getAttribute('aria-hidden') !== 'true';
    };

    // Only people type here, and nobody else reads it. Many forms do not say what a field is for, but its name does.
    const SECRET = /(^|\s)(current-password|new-password|one-time-code|cc-(number|csc|exp|exp-month|exp-year))(\s|$)/;
    const CARD = /card[-_ ]?(number|num|no)\b|cardnumber|\bcc[-_]?(num|number|csc|cvc)|\b(cvc|cvv|csc)\d?\b|security[-_ ]?code/i;
    const is_card = element => /(^|\s)cc-/.test(element.autocomplete ?? '')
        || element.tagName === 'INPUT' && CARD.test([element.name, element.id, element.placeholder, element.getAttribute('aria-label')].join(' '));
    const is_secret = element => element.type === 'password' || SECRET.test(element.autocomplete ?? '') || is_card(element);

    // Whether somebody pays with what this belongs to. The number of a card is often in a frame of a payment company.
    const pays = element => {
        const form = element.form ?? element.closest('form') ?? element.ownerDocument;
        const has_room = e => { const { width, height } = e.getBoundingClientRect(); return width > 1 && height > 1; };
        return [...form.querySelectorAll('input')].some(field => is_card(field) && is_seen(field))
            || [...form.querySelectorAll('iframe[allow*="payment"]')].some(has_room);
    };

    // What a label says, without what is in the field that it belongs to.
    const words_of = label => {
        const said = [];
        const walk = document.createTreeWalker(label, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) {
            const around = walk.currentNode.parentElement;
            if (!around.closest('select, textarea, script, style') && is_seen(around)) said.push(walk.currentNode.data);
        }
        return clean(said.join(' '));
    };

    const label = element => {
        const from = (element.getAttribute('aria-labelledby') ?? '').split(/\s+/).filter(Boolean)
            .map(id => element.getRootNode().getElementById?.(id)?.textContent);
        const image = element.querySelector?.('img[alt], svg title');
        return clean(from.join(' ')) || clean(element.getAttribute('aria-label'))
            || clean([...element.labels ?? []].map(words_of).join(' '))
            || clean(element.innerText) || clean(element.getAttribute('placeholder')) || clean(element.getAttribute('title'))
            || clean(image?.getAttribute('alt') ?? image?.textContent) || clean(element.getAttribute('name'))
            || (element.type === 'submit' || element.type === 'button' ? clean(element.value) : '');
    };

    // What it is to somebody who uses it, or nothing when it is only there to be read.
    const kind = element => {
        const role = element.getAttribute('role');
        switch (element.tagName) {
            case 'A': return element.hasAttribute('href') ? 'link' : role && USED.has(role) ? role : null;
            case 'BUTTON': case 'SUMMARY': return USED.has(role) ? role : 'button';
            case 'SELECT': return 'choice';
            case 'TEXTAREA': return 'field';
            case 'INPUT': switch (element.type) {
                case 'hidden': return null;
                case 'checkbox': case 'radio': return element.type;
                case 'button': case 'submit': case 'reset': case 'image': return 'button';
                case 'file': return 'file';
                default: return 'field';
            }
        }
        if (element.isContentEditable && !element.parentElement?.isContentEditable) return 'field';
        if (role && USED.has(role)) return role === 'textbox' || role === 'searchbox' ? 'field' : role;
        if (element.hasAttribute('onclick')) return 'button';
        return null;
    };

    const words = (element, what) => {
        const about = short(label(element), what === 'link' ? 200 : 120);
        const off = element.disabled || element.getAttribute('aria-disabled') === 'true' ? ' (off)' : '';
        const n = number(element);
        const on = element.checked ?? (element.getAttribute('aria-checked') ?? element.getAttribute('aria-selected')) === 'true';
        const open = element.getAttribute('aria-expanded');
        switch (what) {
            case 'link': return about ? `[${n}: ${about}]` : '';
            case 'field': {
                const secret = is_secret(element);
                const value = secret ? (element.value ? '•••' : '') : clean(element.value ?? element.innerText);
                const type = element.type && !['text', 'textarea', 'search'].includes(element.type) ? ` ${element.type}` : '';
                return `[${n}${type} field: ${about}${value ? ` = "${short(value)}"` : ''}${element.required ? ' (needed)' : ''}${off}]`;
            }
            case 'choice': {
                const options = [...element.options].map(option => clean(option.label));
                const all = options.length > 25 ? `${options.slice(0, 25).join(' | ')} | … ${options.length - 25} more` : options.join(' | ');
                const now = [...element.selectedOptions].map(option => clean(option.label)).join(', ');
                return `[${n} choice: ${about} = "${now}" of ${all}${off}]`;
            }
            case 'checkbox': case 'radio': case 'switch': case 'tab': case 'option': case 'menuitemcheckbox': case 'menuitemradio':
                return `[${n} ${what}: ${about}${on ? ' (on)' : ''}${off}]`;
            default: return `[${n} ${what}: ${about}${open === null ? '' : open === 'true' ? ' (open)' : ' (closed)'}${off}]`;
        }
    };

    const children = node => {
        if (node.tagName === 'SLOT') {
            const given = node.assignedNodes({ flatten: true });
            if (given.length) return given;
        }
        return (node.shadowRoot ?? node).childNodes;
    };

    const read = () => {
        const lines = [''];
        const say = text => { lines[lines.length - 1] += text; };
        const end = () => { if (lines[lines.length - 1].trim()) lines.push(''); else lines[lines.length - 1] = ''; };
        const walk = (node, depth) => {
            if (node.nodeType === Node.TEXT_NODE) return say(node.textContent.replace(/\s+/g, ' '));
            if (node.nodeType !== Node.ELEMENT_NODE || SKIP.has(node.tagName) || depth > 200 || !is_seen(node)) return;
            const what = kind(node);
            const display = getComputedStyle(node).display;
            const is_block = !(display.startsWith('inline') || display === 'contents');
            if (is_block) end();
            if (what) {
                say(` ${words(node, what)} `);
                if (is_block) end();
                return;
            }
            switch (node.tagName) {
                case 'IMG': case 'VIDEO': {
                    const alt = clean(node.getAttribute('alt') ?? node.getAttribute('aria-label'));
                    if (alt) say(` (picture: ${short(alt)}) `);
                    return;
                }
                case 'svg': case 'SVG': return;
                // What it says is the name of the field already.
                case 'LABEL': {
                    const field = node.control;
                    if (!field) break;
                    if (is_seen(field)) {
                        if (inside(field, node)) walk(field, depth + 1);
                        return;
                    }
                    // Pages hide these and draw their own in the label, which does the same when it is clicked.
                    if (!['checkbox', 'radio', 'file'].includes(field.type)) break;
                    say(` ${words(field, kind(field))} `);
                    if (is_block) end();
                    return;
                }
                case 'BR': return end();
                case 'HR': return end();
                case 'IFRAME': case 'FRAME': {
                    const { width, height } = node.getBoundingClientRect();
                    if (width < 40 || height < 40) return;
                    let inside = null;
                    try { inside = node.contentDocument?.body; } catch {}
                    if (inside) walk(inside, depth + 1);
                    return end();
                }
                case 'H1': case 'H2': case 'H3': case 'H4': case 'H5': case 'H6':
                    say(`${'#'.repeat(Number(node.tagName[1]))} `);
                    break;
                case 'LI': say('- '); break;
                case 'TD': case 'TH': for (const child of children(node)) walk(child, depth + 1); say(' | '); return;
            }
            if (node.tagName === 'DIALOG' || node.getAttribute('aria-modal') === 'true') { end(); say('Dialog:'); end(); }
            const before = lines.length;
            if (node.tagName === 'TR') {
                // A row is one line, whatever its cells look like.
                for (const child of children(node)) walk(child, depth + 1);
                const row = lines.splice(before - 1).map(clean).filter(Boolean).join(' ');
                lines.push(row);
            } else {
                for (const child of children(node)) walk(child, depth + 1);
            }
            if (is_block) end();
        };
        if (document.body) walk(document.body, 0);
        return lines.map(clean).filter((line, at, all) => line && line !== '-' && line !== '|' && line !== all[at - 1]).join('\n');
    };

    const find = n => {
        const element = things[n - 1]?.deref();
        if (!element?.isConnected) throw new Error(`Number ${n} is no longer on the page. Look at the page again`);
        return element;
    };

    // Where the element is seen from the top of this page, through all frames around it.
    const place = element => {
        let { left, top, width, height } = element.getBoundingClientRect();
        let view = element.ownerDocument.defaultView;
        while (view !== globalThis && view.frameElement) {
            const frame = view.frameElement.getBoundingClientRect();
            left += frame.left + view.frameElement.clientLeft;
            top += frame.top + view.frameElement.clientTop;
            view = view.frameElement.ownerDocument.defaultView;
        }
        return { x: left + width / 2, y: top + height / 2, width, height };
    };

    const at = (x, y) => {
        let root = document, found = null;
        for (;;) {
            const next = root.elementFromPoint(x, y);
            if (!next || next === found) return found;
            found = next;
            if (next.shadowRoot) root = next.shadowRoot;
            else return found;
        }
    };

    const inside = (element, outer) => {
        for (let node = element; node; node = node.parentNode ?? node.host) if (node === outer) return true;
        return false;
    };

    const kind_of_field = element => {
        if (is_secret(element)) return 'secret';
        return kind(element);
    };

    const about = element => {
        const what = kind(element) ?? '';
        const sends = element.type === 'submit' || element.type === 'image' || element.tagName === 'BUTTON' || what === 'field';
        const goes = what === 'link' && !element.hasAttribute('onclick') && /^https?:$/.test(element.protocol ?? '')
            && element.href.split('#')[0] !== location.href.split('#')[0];
        return {
            kind: what, name: short(label(element), 120), leads_to: goes ? element.href : null,
            pays: (sends || !goes && what !== 'checkbox' && what !== 'radio') && pays(element), is_secret: is_secret(element),
        };
    };

    // The part of the page that somebody has to see before they agree to press something: what it is about and what it
    // costs. That is the smallest part with enough in it.
    const around = element => {
        const body = element.ownerDocument.body;
        let part = element;
        while (part !== body && part.parentElement) {
            const words = clean(part.innerText);
            const is_whole = part.matches('form, dialog, [role=dialog], [aria-modal=true], article');
            if (is_whole && (words.length > 60 || /\d/.test(words)) || words.length > 400) break;
            part = part.parentElement;
        }
        const text = (part.innerText ?? '').split('\n').map(clean).filter(Boolean).join('\n');
        if (text.length <= 1500) return text;
        // What stands right before the button says the most about it, such as the total.
        const name = clean(element.innerText);
        const at = name ? text.lastIndexOf(name) : text.length;
        const from = Math.max(0, Math.min(at + name.length + 300, text.length) - 1500);
        return (from ? '…\n' : '') + text.slice(from, from + 1500);
    };

    const focused = () => {
        let element = document.activeElement;
        while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement;
        return element && element !== document.body ? element : null;
    };

    globalThis.__hub = {
        // For other scripts of ours.
        parts: { clean, find, is_secret, is_seen, kind, label, number, short, words_of },

        // For how long nothing has moved, in milliseconds.
        rests: () => performance.now() - changed,

        about: n => about(find(n)),
        around: n => around(n === null ? focused() ?? document.body : find(n)),

        // What a key would go to. A form is sent with its first button.
        about_focused() {
            const element = focused();
            if (!element) return null;
            const it = about(element);
            const button = it.kind === 'field' && element.tagName !== 'TEXTAREA'
                && element.form?.querySelector('button:not([type]), [type=submit], [type=image]');
            return button ? { ...it, name: `${it.name} → ${short(label(button), 80)}` } : it;
        },

        // Pictures show what is in a field, so they get the same dots as a password.
        cover() {
            for (const field of document.querySelectorAll('input')) {
                if (is_secret(field) && field.type !== 'password') field.style.setProperty('-webkit-text-security', 'disc', 'important');
            }
            return true;
        },

        read: () => ({ title: document.title, address: location.href, text: read() }),

        // Resolves once nothing has moved for a while. Some pages never rest.
        // Says no when another page is about to take the place of this one.
        settle: (quiet, longest) => new Promise(resolve => {
            if (globalThis.__hub.leaves) return resolve(false);
            const start = performance.now();
            const look = () => {
                const now = performance.now();
                const rests = document.readyState !== 'loading' && now - Math.max(changed, start) >= quiet;
                if (rests || now - start > longest) resolve(true); else setTimeout(look, 50);
            };
            look();
        }),

        async target(n) {
            const element = find(n);
            const has_room = e => { const { width, height } = e.getBoundingClientRect(); return width > 1 && height > 1; };
            const shown = [element, ...element.labels ?? [], ...element.children].find(has_room);
            if (!shown) throw new Error(`Number ${n} is not visible`);
            shown.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
            await new Promise(done => setTimeout(done, 60));
            const spot = place(shown);
            if (element.ownerDocument === document) {
                const top = at(spot.x, spot.y);
                const its = [element, ...element.labels ?? []];
                if (top && !its.some(e => inside(top, e) || inside(e, top))) {
                    let cover = top;
                    while (cover && !kind(cover) && !cover.innerText?.trim()) cover = cover.parentElement;
                    throw new Error(`Number ${n} is covered by: ${short(clean(cover?.innerText) || cover?.tagName || '')}`);
                }
            }
            return spot;
        },

        // Gets a field ready to be typed into. Fields for a day, a time or a color take what they should say at once, and
        // then nothing is left to type.
        focus(n, text, may_be_secret) {
            const element = find(n);
            const what = kind_of_field(element);
            if (what === 'secret' && !may_be_secret) {
                throw new Error('Passwords, codes and card numbers must be entered by the person. Ask them to do this step');
            }
            if (what === 'file') throw new Error("Files can't be uploaded to websites");
            element.scrollIntoView({ block: 'center', behavior: 'instant' });
            element.focus();
            const example = {
                date: '2026-05-17', time: '18:30', 'datetime-local': '2026-05-17T18:30', month: '2026-05', week: '2026-W20',
                color: '#3f7ae0', range: '5',
            }[element.tagName === 'INPUT' ? element.type : ''];
            if (example) {
                // The way of the browser itself, because some pages put their own in front of it.
                Object.getOwnPropertyDescriptor(element.ownerDocument.defaultView.HTMLInputElement.prototype, 'value').set.call(element, text);
                const same = element.type === 'range' ? Number(element.value) === Number(text) : element.value.toLowerCase() === text.toLowerCase();
                if (!same) throw new Error(`Number ${n} rejected “${short(text)}”. Use the format ${example}`);
                element.dispatchEvent(new Event('input', { bubbles: true }));
                element.dispatchEvent(new Event('change', { bubbles: true }));
                return false;
            }
            if (element.select) element.select();
            else element.ownerDocument.getSelection().selectAllChildren(element);
            return true;
        },

        choose(n, option) {
            const element = find(n);
            if (element.tagName !== 'SELECT') throw new Error(`Number ${n} is not a dropdown. Click it instead`);
            const wanted = clean(option).toLowerCase();
            const all = [...element.options];
            const found = all.find(o => clean(o.label).toLowerCase() === wanted || o.value.toLowerCase() === wanted)
                ?? all.find(o => clean(o.label).toLowerCase().includes(wanted));
            if (!found) throw new Error(`No option “${option}”. Options: ${short(all.map(o => clean(o.label)).join(' | '), 1500)}`);
            element.focus();
            if (element.multiple) found.selected = true; else element.value = found.value;
            element.dispatchEvent(new Event('input', { bubbles: true }));
            element.dispatchEvent(new Event('change', { bubbles: true }));
            return true;
        },

        scroll(way) {
            const areas = [document.scrollingElement, ...document.querySelectorAll('main, [role=main], [role=feed], div')]
                .filter(e => e && e.scrollHeight > e.clientHeight + 40 && (e === document.scrollingElement || /auto|scroll/.test(getComputedStyle(e).overflowY)));
            const area = areas.sort((a, b) => b.clientHeight * b.clientWidth - a.clientHeight * a.clientWidth)[0];
            const far = innerHeight * 0.85;
            area?.scrollBy({ top: way === 'up' ? -far : way === 'end' ? area.scrollHeight : far, behavior: 'instant' });
            return true;
        },
    };
})();
