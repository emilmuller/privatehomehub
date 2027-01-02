// Home Assistant (home-assistant.io) knows the devices of thousands of makers. This brings them into the hub.
//
// It signs in with the name and password that people have there, and keeps a token of its own that they can take back in
// their profile there. Then one connection stays open, on which Home Assistant says whenever something changes.

const plugin = {
    name: 'Home Assistant',
    icon: 'home-assistant',
    about: 'Control the lights, heating, locks, sensors and other devices from Home Assistant.',
    settings: [
        field('address', 'Address', {
            kind: 'address',
            placeholder: 'homeassistant.local:8123',
            hint: 'The address you use to open Home Assistant in a browser.',
        }),
        field('username', 'Username', { optional: true, once: true, hint: 'Your Home Assistant username.' }),
        field('password', 'Password', { kind: 'secret', optional: true, once: true }),
        field('code', 'Two-factor code', { optional: true, once: true, more: true, hint: 'From your authenticator app.' }),
        field('token', 'Access token', {
            kind: 'secret',
            optional: true,
            more: true,
            hint: 'Use this instead of a username and password. Create one in Home Assistant under Profile > Security.',
        }),
    ],
    actions: {
        history: {
            about: 'The history of a device over the last hours. entity is the key of the device in house_devices.',
            input: '{ entity: string, hours?: number }',
        },
        states: {
            about: 'The current states in Home Assistant, also of entities that are no devices in the hub, such as its '
                + 'weather, calendars and updates. Without entity and domain, it only counts them.',
            input: '{ entity?: string, domain?: string }',
        },
        call: {
            about: 'Runs any action (service) of Home Assistant. Only if use_devices has no way to do it.',
            input: '{ domain: string, service: string, data?: object }',
            changes: true,
            careful: true,
        },
    },
};

// Signing in

function sign_in() {
    if (settings.username) sign_in_as_person();
    else if (!settings.token) ask_for('username', 'Enter your Home Assistant username');
    const answer = ask('GET', '/api/config');
    if (answer.status === 401) {
        if (settings.username) throw new OutsideError('Home Assistant rejected the sign-in');
        ask_for('username', 'Your Home Assistant sign-in has expired. Sign in again');
    }
    if (!answer.ok) throw new OutsideError('No Home Assistant found at this address, or it is still starting');
    return answer.json().location_name || 'Home Assistant';
}

function sign_in_as_person() {
    const client_id = `${settings.address}/`;
    const step = (path, value) => {
        const answer = request(`/auth/login_flow${path}`, { method: 'POST', json: { client_id, ...value } });
        if (answer.status === 429) throw new OutsideError('Too many attempts. Try again later');
        if (answer.status === 403) throw new OutsideError('Home Assistant blocked the hub. Check its list of banned IP addresses');
        if (!answer.ok) throw new OutsideError('No Home Assistant found at this address');
        return answer.json();
    };
    let flow = step('', { handler: ['homeassistant', null], redirect_uri: `${settings.address}/?auth_callback=1` });
    if (!flow.flow_id) ask_for('token', 'Password sign-in is turned off in this Home Assistant. Enter an access token');
    flow = step(`/${flow.flow_id}`, { username: settings.username, password: settings.password ?? '' });
    if (flow.errors?.base === 'invalid_auth') throw new OutsideError('Wrong username or password');
    if (flow.type === 'form' && flow.step_id === 'select_mfa_module') {
        const options = flow.data_schema?.find(it => it.name === 'multi_factor_auth_module')?.options ?? [];
        const names = options.map(it => Array.isArray(it) ? it[0] : it);
        flow = step(`/${flow.flow_id}`, { multi_factor_auth_module: names.includes('totp') ? 'totp' : names[0] });
    }
    if (flow.type === 'form') {
        if (!settings.code) ask_for('code', 'Enter the code from your authenticator app');
        flow = step(`/${flow.flow_id}`, { code: String(settings.code).replace(/\s/g, '') });
        if (flow.type === 'form') ask_for('code', 'Wrong code. Enter the latest one');
    }
    if (flow.type !== 'create_entry') throw new OutsideError('Home Assistant rejected the sign-in');

    const form = { grant_type: 'authorization_code', code: flow.result, client_id };
    const { access_token } = post('/auth/token', undefined, { form });
    // This one is only good for half an hour. With it, the hub gets one that is its own.
    keep('token', access_token);
    const line = open_line();
    const name = `Private Home Hub, ${today()} ${Math.random().toString(36).slice(2, 6)}`;
    keep('token', line.ask({ type: 'auth/long_lived_access_token', client_name: name, lifespan: 3650 }));
    line.close();
}

// Talking to it

const ask = (method, path, json) =>
    request(path, { method, json, headers: { authorization: `Bearer ${settings.token}` } });

/// The answer, or what Home Assistant says is wrong.
function answered(answer) {
    if (answer.ok) return answer.json();
    if (answer.status === 401) throw new OutsideError('Your Home Assistant sign-in has expired. Sign in again');
    let words;
    try {
        words = answer.json().message;
    } catch {}
    throw new OutsideError(words ? `Home Assistant: ${words}` : 'Home Assistant returned an error');
}

function open_line() {
    const line = socket(`${settings.address.replace(/^http/, 'ws')}/api/websocket`);
    const waiting = [];
    let last = 0;
    const next = seconds => waiting.shift() ?? line.receive(seconds);

    if (line.receive(20)?.type !== 'auth_required') throw new OutsideError('No Home Assistant found at this address');
    line.send({ type: 'auth', access_token: settings.token });
    if (line.receive(20)?.type !== 'auth_ok') {
        throw new OutsideError('Your Home Assistant sign-in has expired. Sign in again');
    }
    return {
        next,
        close: line.close,
        ask(message) {
            const id = ++last;
            line.send({ id, ...message });
            for (;;) {
                const said = line.receive(30);
                if (said === null) throw new OutsideError("Home Assistant isn't responding");
                if (said.id === id && said.type === 'result') {
                    if (said.success) return said.result;
                    throw new OutsideError(`Home Assistant: ${said.error?.message ?? 'unknown error'}`);
                }
                waiting.push(said);
            }
        },
    };
}

// What there is

function keep_up() {
    const line = open_line();
    const places = ['floor', 'area', 'device', 'entity'];
    places.forEach(what => line.ask({ type: 'subscribe_events', event_type: `${what}_registry_updated` }));
    let book = read_book(line);
    line.ask({ type: 'subscribe_entities' });

    const known = new Map();
    let is_complete = false;
    for (;;) {
        const said = line.next(300);
        if (said?.type !== 'event') continue;
        if (said.event.event_type) {
            // Somebody arranges things there, and rarely only one.
            wait(1);
            book = read_book(line);
            replace('devices', [...known].flatMap(([id, it]) => devices(id, it, book)));
            continue;
        }
        const { a: added = {}, c: changed = {}, r: removed = [] } = said.event;
        const touched = new Set([...Object.keys(added), ...Object.keys(changed)]);
        for (const [id, { s, a }] of Object.entries(added)) known.set(id, { state: s, has: a ?? {} });
        for (const [id, { '+': more = {}, '-': less = {} }] of Object.entries(changed)) {
            const it = known.get(id);
            if (!it) continue;
            if (more.s !== undefined) it.state = more.s;
            Object.assign(it.has, more.a);
            less.a?.forEach(name => delete it.has[name]);
        }
        removed.forEach(id => known.delete(id));
        if (!is_complete) {
            replace('devices', [...known].flatMap(([id, it]) => devices(id, it, book)));
            is_complete = true;
            continue;
        }
        const news = [...touched].filter(id => known.has(id)).flatMap(id => devices(id, known.get(id), book));
        if (news.length) save('devices', news);
        if (removed.length) remove('devices', removed.flatMap(id => [id, ...Object.keys(WITH_CLIMATE).map(part => `${id} ${part}`)]));
    }
}

/// Where things are, and which of them people want to see.
function read_book(line) {
    const list = what => line.ask({ type: `config/${what}_registry/list` });
    const by = (list, key) => new Map(list.map(it => [it[key], it]));
    let floors = [];
    try {
        floors = list('floor');
    } catch (error) {
        // It has none before 2024.3.
        log(`Floors: ${error.message}`);
    }
    return {
        floors: by(floors, 'floor_id'),
        areas: by(list('area'), 'area_id'),
        devices: by(list('device'), 'id'),
        entities: by(list('entity'), 'entity_id'),
    };
}

/// The room of an entity, and the floor that it is on.
function place_of(entity, { floors, areas, devices }) {
    let area = entity?.area_id;
    // One part of a device may say that it is where the whole device is.
    for (let id = entity?.device_id, steps = 0; !area && id && steps < 5; steps += 1) {
        const it = devices.get(id);
        area = it?.area_id;
        id = it?.parent_device_id;
    }
    const { name: room, floor_id } = areas.get(area) ?? {};
    const { name, level } = floors.get(floor_id) ?? {};
    return { room, floor: name && { name, level: level ?? undefined } };
}

// Everything somebody would look for. Others are there as well, but do not stand in the way.
const MEASURES = ['temperature', 'humidity', 'power', 'energy', 'carbon_dioxide', 'carbon_monoxide', 'pm25', 'pm10', 'aqi',
    'illuminance', 'moisture', 'pressure', 'water', 'gas', 'wind_speed', 'precipitation', 'weight', 'monetary'];
const NOTICES = ['door', 'window', 'opening', 'garage_door', 'lock', 'motion', 'occupancy', 'presence', 'moisture', 'smoke',
    'gas', 'carbon_monoxide', 'safety', 'heat', 'cold', 'vibration', 'sound', 'light'];
const WORDS = {
    door: ['open', 'closed'], window: ['open', 'closed'], opening: ['open', 'closed'], garage_door: ['open', 'closed'],
    lock: ['unlocked', 'locked'], moisture: ['wet', 'dry'], occupancy: ['occupied', 'empty'], presence: ['home', 'away'],
    battery: ['low', 'normal'], connectivity: ['connected', 'disconnected'], problem: ['problem', 'fine'],
    plug: ['plugged in', 'unplugged'], safety: ['unsafe', 'safe'], tamper: ['tampered', 'fine'], heat: ['hot', 'normal'],
    cold: ['cold', 'normal'], light: ['bright', 'dark'], update: ['update available', 'up to date'],
};
const NOTICED = ['detected', 'clear'];

const round = (number, digits = 1) => number == null ? undefined : Number(Number(number).toFixed(digits));
const share = number => number == null ? undefined : Math.min(100, Math.max(0, Math.round(number)));
const hex = rgb => rgb && `#${rgb.map(part => Math.round(part).toString(16).padStart(2, '0')).join('')}`;
/// The names of those that are true.
const those = all => Object.keys(all).filter(name => all[name]);

/// What a climate entity has besides its mode and its temperature. Each one is a setting of its own here, like the fan speed
/// of any other air conditioner.
const WITH_CLIMATE = {
    fan_mode: { all: 'fan_modes', what: 'fan_speed', words: 'fan speed' },
    swing_mode: { all: 'swing_modes', what: 'vertical_airflow', words: 'airflow' },
    swing_horizontal_mode: { all: 'swing_horizontal_modes', what: 'horizontal_airflow', words: 'horizontal airflow' },
    preset_mode: { all: 'preset_modes', what: 'preset', words: 'preset' },
};

/// An entity with all that is set on its own.
function devices(key, it, book) {
    const main = device(key, it, book);
    if (!main) return [];
    if (!key.startsWith('climate.')) return [main];
    const parts = Object.entries(WITH_CLIMATE).filter(([, { all }]) => it.has[all]?.length > 1);
    return [main, ...parts.map(([part, { all, what, words }]) => ({
        key: `${key} ${part}`,
        name: `${main.name} ${words}`,
        room: main.room,
        floor: main.floor,
        kind: 'setting',
        what,
        state: it.has[part],
        mode: it.has[part],
        details: { modes: it.has[all], thing: main.details.thing },
        can: ['mode'],
        reachable: main.reachable,
    }))];
}

/// One entity of Home Assistant as a device of the hub, or nothing if it is none.
function device(key, { state, has }, book) {
    const [domain] = key.split('.');
    const read = READ[domain];
    const entity = book.entities.get(key);
    if (!read || entity?.hidden_by || entity?.disabled_by || entity?.entity_category) return null;
    const bits = has.supported_features ?? 0;
    const it = read({ state, has, can: bit => (bits & bit) !== 0, what: has.device_class });
    return it && {
        key,
        name: has.friendly_name?.trim() || key,
        ...place_of(entity, book),
        what: has.device_class,
        reachable: state !== 'unavailable',
        ...it,
        state: ['unavailable', 'unknown'].includes(it.state) ? undefined : it.state,
        // Everything of one device is on the same page.
        details: { ...it.details, thing: entity?.device_id ?? key },
    };
}

const switched = ({ state }) => ({ kind: 'switch', state, is_on: state === 'on', can: ['on', 'off'] });
const pressed = () => ({ kind: 'scene', can: ['run'] });
const moved = kind => ({ state, has, can, what }) => {
    const is_a_way_in = kind === 'valve' || ['garage', 'gate', 'door'].includes(what);
    const does = those({ open: can(1), close: can(2), level: can(4), stop: can(8) });
    return {
        kind,
        state,
        is_on: state !== 'closed',
        level: share(has.current_position),
        can: does,
        careful: is_a_way_in ? does.filter(name => ['open', 'level'].includes(name)) : [],
    };
};
const chosen = ({ state, has }) => ({ kind: 'setting', state, mode: state, details: { modes: has.options }, can: ['mode'] });
const set = ({ state, has }) => ({
    kind: 'setting',
    target: Number.isFinite(Number(state)) ? Number(state) : undefined,
    unit: has.unit_of_measurement,
    details: { least: has.min, most: has.max, step: has.step },
    can: ['target'],
});

const READ = {
    light({ state, has }) {
        const modes = has.supported_color_modes ?? [];
        const is_on = state === 'on';
        const is_colorful = ['hs', 'xy', 'rgb', 'rgbw', 'rgbww'];
        return {
            kind: 'light',
            state,
            is_on,
            level: is_on && has.brightness != null ? Math.max(1, share(has.brightness / 2.55)) : undefined,
            details: {
                color: is_colorful.includes(has.color_mode) ? hex(has.rgb_color) : undefined,
                warmth: has.color_mode === 'color_temp' ? has.color_temp_kelvin ?? undefined : undefined,
                warmest: has.min_color_temp_kelvin,
                coolest: has.max_color_temp_kelvin,
            },
            can: those({
                on: true,
                off: true,
                level: modes.some(mode => !['onoff', 'unknown'].includes(mode)),
                warmth: modes.includes('color_temp'),
                color: modes.some(mode => is_colorful.includes(mode)),
            }),
        };
    },
    switch: switched,
    input_boolean: switched,
    remote: switched,
    siren: it => ({ ...switched(it), what: 'siren', careful: ['on'] }),
    button: pressed,
    input_button: pressed,
    scene: pressed,
    script: pressed,
    cover: moved('cover'),
    valve: moved('valve'),
    select: chosen,
    input_select: chosen,
    number: set,
    input_number: set,
    climate({ state, has, can }) {
        const modes = has.hvac_modes ?? [];
        return {
            kind: 'climate',
            state: has.hvac_action ?? state,
            is_on: state !== 'off',
            value: round(has.current_temperature),
            target: round(has.temperature),
            unit: has.temperature_unit ?? '°C',
            mode: modes.includes(state) ? state : undefined,
            details: { least: has.min_temp, most: has.max_temp, step: has.target_temp_step ?? 0.5, modes },
            can: those({
                target: can(1) && has.temperature != null,
                mode: modes.length > 1,
                on: can(256),
                off: can(128) || modes.includes('off'),
            }),
        };
    },
    water_heater({ state, has, can }) {
        const modes = has.operation_list ?? [];
        return {
            kind: 'climate',
            what: 'water',
            state,
            is_on: state !== 'off',
            value: round(has.current_temperature),
            target: round(has.temperature),
            unit: has.temperature_unit ?? '°C',
            mode: modes.includes(state) ? state : undefined,
            details: { least: has.min_temp, most: has.max_temp, step: has.target_temp_step ?? 1, modes },
            can: those({
                target: can(1) && has.temperature != null, mode: can(2) && modes.length > 1, on: can(8), off: can(8),
            }),
        };
    },
    humidifier({ state, has, can }) {
        return {
            kind: 'climate',
            what: has.device_class ?? 'humidifier',
            state: has.action ?? state,
            is_on: state === 'on',
            value: round(has.current_humidity),
            target: round(has.humidity),
            unit: '%',
            mode: has.mode ?? undefined,
            details: {
                least: has.min_humidity, most: has.max_humidity, step: has.target_humidity_step ?? 1,
                modes: has.available_modes ?? [],
            },
            can: those({ on: true, off: true, target: has.humidity != null, mode: can(1) }),
        };
    },
    lock({ state, has, can }) {
        // Codes stay out of the hub. Whoever needs one opens the lock there.
        const is_free = !has.code_format;
        return {
            kind: 'lock',
            state,
            is_on: ['unlocked', 'open', 'opening', 'unlocking'].includes(state),
            can: those({ lock: is_free, unlock: is_free, open: is_free && can(1) }),
            careful: is_free ? those({ unlock: true, open: can(1) }) : [],
        };
    },
    alarm_control_panel({ state, has, can }) {
        const modes = those({
            armed_home: can(1), armed_away: can(2), armed_night: can(4), armed_vacation: can(32),
        });
        const can_arm = modes.length > 0 && !(has.code_format && has.code_arm_required);
        return {
            kind: 'alarm',
            state,
            is_on: state !== 'disarmed',
            mode: modes.includes(state) ? state : undefined,
            details: { modes },
            can: those({ mode: can_arm, disarm: !has.code_format }),
            careful: has.code_format ? [] : ['disarm'],
        };
    },
    media_player({ state, has, can }) {
        const modes = can(2048) ? has.source_list ?? [] : [];
        return {
            kind: 'media',
            state,
            is_on: ['on', 'playing', 'buffering'].includes(state),
            level: share(has.volume_level == null ? null : has.volume_level * 100),
            mode: modes.includes(has.source) ? has.source : undefined,
            details: {
                title: has.media_title ?? undefined,
                by: has.media_artist ?? has.media_series_title ?? has.app_name ?? undefined,
                modes,
            },
            can: those({
                on: can(128), off: can(256), play: can(16384), pause: can(1), previous: can(16), next: can(32), level: can(4),
                mode: modes.length > 0,
            }),
        };
    },
    fan({ state, has, can }) {
        const modes = has.preset_modes ?? [];
        return {
            kind: 'fan',
            state,
            is_on: state === 'on',
            level: share(has.percentage),
            mode: modes.includes(has.preset_mode) ? has.preset_mode : undefined,
            details: { modes },
            can: those({ on: true, off: true, level: can(1), mode: can(8) && modes.length > 0 }),
        };
    },
    vacuum({ state, has, can }) {
        const modes = can(32) ? has.fan_speed_list ?? [] : [];
        return {
            kind: 'vacuum',
            state,
            is_on: state === 'cleaning',
            mode: modes.includes(has.fan_speed) ? has.fan_speed : undefined,
            details: { modes },
            can: those({ start: can(8192), pause: can(4), stop: can(8), dock: can(16), mode: modes.length > 0 }),
        };
    },
    lawn_mower({ state, can }) {
        return {
            kind: 'mower', state, is_on: state === 'mowing', can: those({ start: can(1), pause: can(2), dock: can(4) }),
        };
    },
    sensor({ state, has, what }) {
        const number = state === '' ? NaN : Number(state);
        const measures = has.unit_of_measurement != null || has.state_class != null;
        const is_minor = what ? !MEASURES.includes(what) : !measures;
        return measures
            ? { kind: 'sensor', value: Number.isFinite(number) ? round(number, 3) : undefined,
                unit: has.unit_of_measurement, minor: is_minor }
            : { kind: 'sensor', state: String(state).slice(0, 200), minor: is_minor };
    },
    binary_sensor({ state, what }) {
        const [yes, no] = WORDS[what] ?? (what ? NOTICED : ['on', 'off']);
        const is_known = ['on', 'off'].includes(state);
        return {
            kind: 'sensor',
            state: is_known ? (state === 'on' ? yes : no) : undefined,
            is_on: is_known ? state === 'on' : undefined,
            minor: what != null && !NOTICES.includes(what),
        };
    },
};

// Doing something

/// The service and what it takes, by what the entity is and what it should do.
const DOES = {
    light: {
        level: to => to > 0 ? ['turn_on', { brightness_pct: to }] : ['turn_off'],
        warmth: to => ['turn_on', { color_temp_kelvin: Math.round(to) }],
        color: to => ['turn_on', { rgb_color: [1, 3, 5].map(at => parseInt(to.slice(at, at + 2), 16)) }],
    },
    button: { run: () => ['press'] },
    input_button: { run: () => ['press'] },
    scene: { run: () => ['turn_on'] },
    script: { run: () => ['turn_on'] },
    cover: {
        open: () => ['open_cover'],
        close: () => ['close_cover'],
        stop: () => ['stop_cover'],
        level: to => ['set_cover_position', { position: Math.round(to) }],
    },
    valve: {
        open: () => ['open_valve'],
        close: () => ['close_valve'],
        stop: () => ['stop_valve'],
        level: to => ['set_valve_position', { position: Math.round(to) }],
    },
    select: { mode: to => ['select_option', { option: to }] },
    input_select: { mode: to => ['select_option', { option: to }] },
    number: { target: to => ['set_value', { value: to }] },
    input_number: { target: to => ['set_value', { value: to }] },
    climate: {
        target: to => ['set_temperature', { temperature: to }],
        mode: to => ['set_hvac_mode', { hvac_mode: to }],
        off: () => ['set_hvac_mode', { hvac_mode: 'off' }],
        ...Object.fromEntries(Object.keys(WITH_CLIMATE).map(part => [part, to => [`set_${part}`, { [part]: to }]])),
    },
    water_heater: {
        target: to => ['set_temperature', { temperature: to }],
        mode: to => ['set_operation_mode', { operation_mode: to }],
    },
    humidifier: {
        target: to => ['set_humidity', { humidity: Math.round(to) }],
        mode: to => ['set_mode', { mode: to }],
    },
    lock: { lock: () => ['lock'], unlock: () => ['unlock'], open: () => ['open'] },
    alarm_control_panel: {
        mode: to => [`alarm_arm_${to.replace('armed_', '')}`],
        disarm: () => ['alarm_disarm'],
    },
    media_player: {
        play: () => ['media_play'],
        pause: () => ['media_pause'],
        next: () => ['media_next_track'],
        previous: () => ['media_previous_track'],
        level: to => ['volume_set', { volume_level: to / 100 }],
        mode: to => ['select_source', { source: to }],
    },
    fan: {
        level: to => ['set_percentage', { percentage: Math.round(to) }],
        mode: to => ['set_preset_mode', { preset_mode: to }],
    },
    vacuum: {
        start: () => ['start'],
        pause: () => ['pause'],
        stop: () => ['stop'],
        dock: () => ['return_to_base'],
        mode: to => ['set_fan_speed', { fan_speed: to }],
    },
    lawn_mower: { start: () => ['start_mowing'], pause: () => ['pause'], dock: () => ['dock'] },
};

function control({ key }, command, to) {
    const [entity, part] = key.split(' ');
    const [domain] = entity.split('.');
    const plain = { on: () => ['turn_on'], off: () => ['turn_off'] };
    const does = DOES[domain]?.[part ?? command] ?? plain[command];
    if (!does) throw new Error("This device doesn't support this action");
    const [service, data = {}] = does(to);
    answered(ask('POST', `/api/services/${domain}/${service}`, { entity_id: entity, ...data }));
}

const actions = {
    history({ entity, hours = 24 }) {
        const from = new Date(Date.now() - Math.min(hours, 24 * 30) * 3600e3).toISOString();
        const [list = []] = answered(request(`/api/history/period/${from}`, {
            headers: { authorization: `Bearer ${settings.token}` },
            query: { filter_entity_id: entity, end_time: new Date().toISOString(), minimal_response: '', no_attributes: '' },
        }));
        // Enough to see what happened.
        const every = Math.ceil(list.length / 300);
        return list.filter((_, at) => at % every === 0 || at === list.length - 1)
            .map(it => [it.last_changed, it.state]);
    },
    states({ entity, domain }) {
        if (entity) return answered(ask('GET', `/api/states/${encodeURIComponent(entity)}`));
        const all = answered(ask('GET', '/api/states'));
        if (domain) return all.filter(it => it.entity_id.startsWith(`${domain}.`)).slice(0, 200);
        const counted = {};
        for (const { entity_id } of all) counted[entity_id.split('.')[0]] = (counted[entity_id.split('.')[0]] ?? 0) + 1;
        return counted;
    },
    call({ domain, service, data = {} }) {
        const name = /^[a-z0-9_]+$/;
        if (!name.test(domain) || !name.test(service)) throw new Error('No such action');
        return answered(ask('POST', `/api/services/${domain}/${service}`, data)).map(it => [it.entity_id, it.state]);
    },
};
