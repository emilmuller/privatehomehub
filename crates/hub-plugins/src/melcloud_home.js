// MELCloud Home (melcloudhome.com) is the service of Mitsubishi Electric for heat pumps with one of its newer Wi-Fi
// adapters. There is no documentation. Others have found out how the app talks with it, such as aiomelcloudhome.
//
// It signs in on the same page as the app. A connection stays open, on which the service says what changes. What it doesn't
// say there is looked up every ten minutes.

const ACCOUNT = 'https://auth.melcloudhome.com';
const SERVICE = 'https://mobile.bff.melcloudhome.com';
const TICKETS = 'https://6x2dgdulg7omjsxalnhmo4ynba0dcgwk.lambda-url.eu-west-1.on.aws/';
const NEWS = 'wss://ws.melcloudhome.com/';
const APP = { client_id: 'homemobile', redirect_uri: 'melcloudhome://' };

const LOOK_EVERY = 600;
/// While there is no open connection.
const LOOK_WITHOUT_NEWS = 60;
const RENEW_BEFORE = 300;

const plugin = {
    name: 'MELCloud Home',
    icon: 'thermostat',
    about: 'Control the heat pumps from Mitsubishi Electric that you have in the MELCloud Home app.',
    reaches: [
        '*.melcloudhome.com',
        'live-melcloudhome.auth.eu-west-1.amazoncognito.com',
        '6x2dgdulg7omjsxalnhmo4ynba0dcgwk.lambda-url.eu-west-1.on.aws',
    ],
    settings: [
        field('email', 'Email address', { hint: 'The one you use to sign in to the MELCloud Home app.' }),
        field('password', 'Password', {
            kind: 'secret',
            hint: 'The hub saves it encrypted, because MELCloud Home sometimes ends the sign-in.',
        }),
    ],
    moves_from: { melcloud_home: { email: 'email', password: 'password' }, melcloudhome: { email: 'email', password: 'password' } },
};

// Signing in

function sign_in() {
    const [web, { verifier, challenge }] = [browser(), proof()];
    const failed = () => new OutsideError("MELCloud Home isn't responding as expected. Try again later");
    const asked = web.open(`${ACCOUNT}/connect/par`, {
        method: 'POST',
        form: {
            ...APP,
            response_type: 'code',
            scope: 'openid profile email offline_access IdentityServerApi',
            state: proof().verifier,
            code_challenge: challenge,
            code_challenge_method: 'S256',
        },
    });
    if (!asked.ok) throw failed();
    const query = { client_id: APP.client_id, request_uri: asked.json().request_uri };
    let page = web.open(`${ACCOUNT}/connect/authorize`, { query });
    const token = page.text.match(/name="_csrf"\s+value="([^"]+)"/)?.[1];
    if (!token) throw failed();
    page = web.open(page.address, {
        method: 'POST',
        form: { _csrf: token, username: settings.email, password: settings.password },
    });
    // It has a page of its own for apps, which goes on to the address in its own address.
    const onward = page.address.match(/[?&]RedirectUri=([^&]+)/i)?.[1];
    if (onward) page = web.open(new_address(page.address, decodeURIComponent(onward)));
    const code = page.address.startsWith(APP.redirect_uri) && page.address.match(/[?&]code=([^&]+)/)?.[1];
    if (!code) {
        if (page.status >= 500 || page.status === 429) throw failed();
        throw new OutsideError('Wrong email address or password');
    }
    take(web.open(`${ACCOUNT}/connect/token`, {
        method: 'POST',
        form: { ...APP, grant_type: 'authorization_code', code: decodeURIComponent(code), code_verifier: verifier },
    }));
    return settings.email;
}

const new_address = (from, to) => to.startsWith('/') ? from.match(/^https?:\/\/[^/]+/)[0] + to : to;

/// Keeps the keys that it got, and returns for how many seconds they are good.
function take(answer) {
    if (!answer.ok) throw new OutsideError("MELCloud Home didn't accept the sign-in. Try again later");
    const { access_token, refresh_token, expires_in } = answer.json();
    keep('token', access_token);
    if (refresh_token) keep('renewal', refresh_token);
    return expires_in ?? 3600;
}

function renew() {
    const form = { client_id: APP.client_id, grant_type: 'refresh_token', refresh_token: settings.renewal };
    const answer = request(`${ACCOUNT}/connect/token`, { method: 'POST', form });
    if (answer.ok) return take(answer);
    if (answer.status >= 500 || answer.status === 429) throw new OutsideError("MELCloud Home isn't responding");
    sign_in();
    return 3600;
}

// Talking to it

function ask(address, more = {}) {
    const send = () => request(address, { ...more, headers: { authorization: `Bearer ${settings.token}` } });
    let answer = send();
    if (answer.status === 401) {
        renew();
        answer = send();
    }
    if (answer.status === 401) throw new OutsideError('Your MELCloud Home sign-in has expired. Sign in again');
    if (answer.status === 429) try_later(LOOK_EVERY, 'MELCloud Home received too many requests. It works again soon');
    if (!answer.ok) throw new OutsideError(`MELCloud Home returned an error (${answer.status})`);
    return answer.text.trim() ? answer.json() : null;
}

function keep_up() {
    let good_until = Date.now() + renew() * 1000;
    const units = new Map();
    const look = () => {
        const { buildings = [], guestBuildings = [] } = ask(`${SERVICE}/context`);
        units.clear();
        for (const { airToAirUnits = [], airToWaterUnits = [] } of [...buildings, ...guestBuildings]) {
            for (const unit of airToAirUnits) units.set(unit.id, about(unit, AIR));
            for (const unit of airToWaterUnits) units.set(unit.id, about(unit, WATER));
        }
        for (const unit of units.values()) unit.outside = warmth_outside(unit);
        replace('devices', [...units.values()].flatMap(unit => [...devices(unit), ...protection(unit)]));
    };
    look();

    let line;
    try {
        line = socket(`${NEWS}?hash=${encodeURIComponent(ask(TICKETS).hash)}`);
    } catch (error) {
        if (!(error instanceof OutsideError)) throw error;
        log('There is no open connection:', error.message);
    }
    for (;;) {
        const next_look = Date.now() + (line ? LOOK_EVERY : LOOK_WITHOUT_NEWS) * 1000;
        while (Date.now() < next_look) {
            const seconds = Math.max(1, (next_look - Date.now()) / 1000);
            if (!line) {
                wait(seconds);
                continue;
            }
            // The service ends it after two hours. The hub begins again then.
            const said = line.receive(seconds);
            for (const { messageType, Data } of Array.isArray(said) ? said : []) {
                const unit = messageType === 'unitStateChanged' && units.get(Data?.id);
                if (!unit) continue;
                for (const { name, value } of Data.settings ?? []) if (value != null) unit.has[name] = value;
                // It says nothing about the protections, and somebody may have changed them since the last look.
                save('devices', devices(unit));
            }
        }
        if (Date.now() > good_until - RENEW_BEFORE * 1000) good_until = Date.now() + renew() * 1000;
        look();
        if (!line) return 1;
    }
}

/// The last value of today, or nothing. Not every heat pump knows.
function warmth_outside({ id, kind }) {
    if (kind !== AIR) return undefined;
    const now = new Date().toISOString();
    const query = {
        unitId: id, period: 'Daily', from: `${now.slice(0, 10)}T00:00:00.0000000`, to: `${now.slice(0, 19)}.0000000`,
    };
    try {
        const [report] = ask(`${SERVICE}/report/v1/trendsummary`, { query }) ?? [];
        const all = report?.datasets ?? report?.Datasets ?? [];
        const line = all.find(it => /OUTDOOR_TEMPERATURE/i.test(it.label ?? it.Label));
        return number((line?.data ?? line?.Data)?.at(-1)?.y);
    } catch (error) {
        if (!(error instanceof OutsideError)) throw error;
        return undefined;
    }
}

// What there is

const [AIR, WATER] = ['ataunit', 'atwunit'];

/// The settings come as texts at first, and as numbers and codes later.
const about = ({ id, givenDisplayName, settings = [], capabilities, isConnected, ...more }, kind) => ({
    id,
    kind,
    frost: more.frostProtection,
    heat: more.overheatProtection,
    holiday: more.holidayMode,
    name: givenDisplayName?.trim() || 'Heat pump',
    can: capabilities ?? {},
    is_connected: isConnected !== false,
    has: Object.fromEntries(settings.map(({ name, value }) => [name, value])),
});

const number = value => value == null || value === '' || !Number.isFinite(Number(value)) ? undefined : Number(value);
const yes = value => value === true || String(value).toLowerCase() === 'true';
/// `names` are in the order of their codes. Nothing for those that are new.
const named = (names, value) => {
    const code = number(value);
    return code === undefined ? Object.values(names).find(name => name === value) : names[code];
};
/// The name for people of what the service calls something else, and back.
const said = (names, value) => names.find(([, theirs]) => theirs === value)?.[0];
const theirs = (names, value) => names.find(([ours]) => ours === value)?.[1];

const MODE_CODES = { 1: 'Heat', 2: 'Dry', 3: 'Cool', 4: 'Fan', 5: 'Automatic' };
const MODES = [['heat', 'Heat'], ['cool', 'Cool'], ['auto', 'Automatic'], ['dry', 'Dry'], ['fan_only', 'Fan']];
const DOES = { heat: 'heating', cool: 'cooling', dry: 'drying', fan_only: 'fan', auto: 'auto' };
const FAN_CODES = ['Auto', 'One', 'Two', 'Three', 'Four', 'Five'];
const FANS = [['auto', 'Auto'], ['1', 'One'], ['2', 'Two'], ['3', 'Three'], ['4', 'Four'], ['5', 'Five']];
const UP_DOWN_CODES = [...FAN_CODES, 'Swing'];
const UP_DOWN = [...FANS, ['swing', 'Swing']];
const SIDES_CODES = { 0: 'Auto', 1: 'Left', 2: 'LeftCentre', 3: 'Centre', 4: 'RightCentre', 5: 'Right', 7: 'Swing' };
const SIDES = [
    ['auto', 'Auto'], ['left', 'Left'], ['left_center', 'LeftCentre'], ['center', 'Centre'],
    ['right_center', 'RightCentre'], ['right', 'Right'], ['swing', 'Swing'],
];

const of_unit = ({ id }, rows) => rows.map(it => ({ ...it, details: { ...it.details, thing: id } }));

const devices = unit =>
    of_unit(unit, (unit.kind === AIR ? air : water)(unit).map(it => ({ reachable: unit.is_connected, ...it })));

const switched = is_on => ({ is_on, state: is_on ? 'on' : 'off' });

/// What the service does by itself, also when the hub is off. The limits are those that it takes, in °C, and there have to
/// be at least two degrees between them.
const PROTECTIONS = {
    frost: { of: 'frost', words: 'frost protection', starts: 'starts below', from: [4, 14], to: [6, 16], now: [4, 10] },
    heat: { of: 'overheat', words: 'overheat protection', starts: 'starts above', from: [33, 40], to: [31, 38], now: [31, 35] },
};

function protection(unit) {
    const { id, name, kind, frost, heat, holiday } = unit;
    const pair = (part, has) => {
        const { words, starts, from, to, now: [least, most] } = PROTECTIONS[part];
        const { enabled, min = least, max = most } = has ?? {};
        const limit = (end, more, target, [least, most]) => ({
            key: `${id} ${part}_${end}`, name: `${name} ${words} ${more}`, kind: 'setting', unit: '°C', minor: true,
            target, details: { least, most, step: 1 }, can: ['target'],
        });
        const [first, last] = part === 'frost' ? [min, max] : [max, min];
        return [
            {
                key: `${id} ${part}`, name: `${name} ${words}`, kind: 'switch', what: `${PROTECTIONS[part].of}_protection`,
                minor: true, ...switched(!!enabled), can: ['on', 'off'],
            },
            limit('from', starts, first, from),
            limit('to', 'stops at', last, to),
        ];
    };
    return of_unit(unit, [
        ...pair('frost', frost),
        ...kind === AIR ? pair('heat', heat) : [],
        {
            key: `${id} holiday`, name: `${name} holiday mode`, kind: 'switch', what: 'holiday_mode', minor: true,
            ...holiday_now(holiday ?? {}), can: ['off', 'period'],
        },
    ]);
}

function holiday_now({ enabled, startDate, endDate }) {
    const [from, until] = [startDate, endDate].map(at => at ? moment(at) : undefined);
    const is_over = until && Date.parse(until) < Date.now();
    if (!enabled || is_over) return switched(false);
    const is_on = !(from && Date.parse(from) > Date.now());
    return { is_on, state: is_on ? 'on' : 'planned', details: { period: { from, until } } };
}

function air({ id, name, has, can, outside }) {
    const is_on = yes(has.Power);
    const mode = said(MODES, named(MODE_CODES, has.OperationMode));
    const ranges = {
        heat: [can.minTempHeat, can.maxTempHeat],
        auto: [can.minTempAutomatic, can.maxTempAutomatic],
    };
    const [least, most] = ranges[mode] ?? [can.minTempCoolDry, can.maxTempCoolDry];
    const modes = MODES.map(([ours]) => ours).filter(ours => ({
        heat: can.hasHeatOperationMode !== false,
        cool: can.hasCoolOperationMode !== false,
        auto: can.hasAutoOperationMode !== false,
        dry: can.hasDryOperationMode !== false,
        fan_only: true,
    })[ours]);
    const choice = (what, title, codes, names, minor) => has[what] == null ? [] : [{
        key: `${id} ${what}`,
        name: `${name} ${title}`,
        kind: 'setting',
        what: title.replace(' ', '_'),
        state: said(names, named(codes, has[what])),
        mode: said(names, named(codes, has[what])),
        details: { modes: names.map(([ours]) => ours) },
        can: ['mode'],
        minor,
    }];
    const speeds = FANS.filter(([ours]) => ours === 'auto'
        ? can.hasAutomaticFanSpeed !== false : Number(ours) <= (can.numberOfFanSpeeds ?? 5));
    return [
        {
            key: id,
            name,
            kind: 'climate',
            state: is_on ? DOES[mode] : 'off',
            is_on,
            value: number(has.RoomTemperature),
            target: mode === 'fan_only' ? undefined : number(has.SetTemperature),
            unit: '°C',
            mode: is_on ? mode : 'off',
            details: { least, most, step: can.hasHalfDegreeIncrements ? 0.5 : 1, modes: ['off', ...modes] },
            can: ['on', 'off', 'target', 'mode'],
        },
        ...choice('SetFanSpeed', 'fan speed', FAN_CODES, speeds, false),
        ...choice('VaneVerticalDirection', 'vertical airflow', UP_DOWN_CODES, UP_DOWN, true),
        ...choice('VaneHorizontalDirection', 'horizontal airflow', SIDES_CODES, SIDES, true),
        ...problem(id, name, has),
        ...outside === undefined ? [] : [{
            key: `${id} outside`,
            name: `${name} outdoor temperature`,
            kind: 'sensor',
            what: 'temperature',
            value: outside,
            unit: '°C',
            details: { is_outside: true },
        }],
    ];
}

const problem = (id, name, has) => has.IsInError == null ? [] : [{
    key: `${id} problem`,
    name: `${name} fault`,
    kind: 'sensor',
    what: 'problem',
    is_on: yes(has.IsInError),
    state: yes(has.IsInError) ? 'on' : 'off',
    minor: true,
}];

const ZONE_MODES = [
    ['heat', 'HeatRoomTemperature'], ['heat_flow', 'HeatFlowTemperature'], ['heat_curve', 'HeatCurve'],
    ['cool', 'CoolRoomTemperature'], ['cool_flow', 'CoolFlowTemperature'],
];

function water({ id, name, has, can }) {
    const is_on = yes(has.Power);
    const has_two = can.hasZone2 ?? yes(has.HasZone2);
    const may_cool = can.hasCoolingMode ?? yes(has.HasCoolingMode);
    const doing = String(has.OperationMode ?? '');
    const zone = number_of => {
        const mode = said(ZONE_MODES, has[`OperationModeZone${number_of}`]);
        const state = /^Heat(ing|Zones)?$/.test(doing) ? 'heating' : /^Cool/.test(doing) ? 'cooling' : 'idle';
        return {
            key: `${id} zone ${number_of}`,
            name: has_two ? `${name} zone ${number_of}` : name,
            kind: 'climate',
            state: is_on ? state : 'off',
            is_on,
            value: number(has[`RoomTemperatureZone${number_of}`]),
            target: number(has[`SetTemperatureZone${number_of}`]),
            unit: '°C',
            mode,
            details: {
                least: can.minSetTemperature,
                most: can.maxSetTemperature,
                step: can.hasHalfDegrees ? 0.5 : 1,
                modes: ZONE_MODES.map(([ours]) => ours).filter(ours => may_cool || ours.startsWith('heat')),
            },
            can: ['on', 'off', 'target', 'mode'],
        };
    };
    const tank = {
        key: `${id} tank`,
        name: `${name} hot water`,
        kind: 'climate',
        what: 'water',
        state: !is_on ? 'off' : doing === 'HotWater' ? 'heating' : 'idle',
        is_on,
        value: number(has.TankWaterTemperature),
        target: number(has.SetTankWaterTemperature),
        unit: '°C',
        mode: yes(has.ForcedHotWaterMode) ? 'now' : 'auto',
        details: {
            least: can.minSetTankTemperature, most: can.maxSetTankTemperature, step: 1, modes: ['auto', 'now'],
        },
        can: ['target', 'mode'],
    };
    return [zone(1), ...has_two ? [zone(2)] : [], ...can.hasHotWater === false ? [] : [tank], ...problem(id, name, has)];
}

// Controlling it

/// What the service gets for each command. It wants to hear of all of them, and nothing changes where it is null.
const NOTHING = {
    [AIR]: [
        'power', 'operationMode', 'setTemperature', 'setFanSpeed', 'vaneVerticalDirection', 'vaneHorizontalDirection',
        'temperatureIncrementOverride', 'inStandbyMode',
    ],
    [WATER]: [
        'power', 'setTemperatureZone1', 'setTemperatureZone2', 'operationModeZone1', 'operationModeZone2',
        'setTankWaterTemperature', 'forcedHotWaterMode', 'inStandbyMode', 'setHeatFlowTemperatureZone1',
        'setCoolFlowTemperatureZone1', 'setHeatFlowTemperatureZone2', 'setCoolFlowTemperatureZone2',
    ],
};
const ON = { power: true };
const OFF = { power: false };

function wanted(part, command, to) {
    const zone = part.match(/^zone (\d)$/)?.[1];
    if (command === 'on' || command === 'off') return command === 'on' ? ON : OFF;
    if (zone) {
        if (command === 'target') return { [`setTemperatureZone${zone}`]: to };
        return { ...ON, [`operationModeZone${zone}`]: theirs(ZONE_MODES, to) };
    }
    if (part === 'tank') return command === 'target' ? { setTankWaterTemperature: to } : { forcedHotWaterMode: to === 'now' };
    if (part === 'SetFanSpeed') return { setFanSpeed: theirs(FANS, to) };
    if (part === 'VaneVerticalDirection') return { vaneVerticalDirection: theirs(UP_DOWN, to) };
    if (part === 'VaneHorizontalDirection') return { vaneHorizontalDirection: theirs(SIDES, to) };
    if (command === 'target') return { setTemperature: to };
    return to === 'off' ? OFF : { ...ON, operationMode: theirs(MODES, to) };
}

function control({ key }, command, to) {
    const [id] = key.split(' ', 1);
    const part = key.slice(id.length + 1);
    if (/^(frost|heat|holiday)/.test(part)) return protect(id, part, command, to);
    const kind = /^(zone|tank)/.test(part) ? WATER : AIR;
    const nothing = Object.fromEntries(NOTHING[kind].map(name => [name, null]));
    ask(`${SERVICE}/monitor/${kind}/${id}`, { method: 'PUT', json: { ...nothing, ...wanted(part, command, to) } });
}

function protect(id, part, command, to) {
    const all = rows('devices').filter(({ details }) => details?.thing === id);
    const get = name => all.find(it => it.key === `${id} ${name}`);
    const units = { [get('tank') || get('zone 1') ? 'ATW' : 'ATA']: [id] };
    if (part === 'holiday') {
        const { period = {} } = get('holiday').details;
        const { from, until } = command === 'period' ? to : period;
        // By the clock at home.
        const [startDate, endDate] = [from ?? new Date().toISOString(), until ?? new Date().toISOString()].map(local_time);
        const now = { enabled: command === 'period', startDate, endDate };
        ask(`${SERVICE}/monitor/holidaymode`, { method: 'POST', json: { ...now, units } });
        const { details = {}, ...is } = holiday_now(now);
        return save('devices', { key: `${id} holiday`, ...is, details: { ...details, thing: id } });
    }
    const [which, end] = part.split('_');
    const now = { from: get(`${which}_from`).target, to: get(`${which}_to`).target };
    const is_on = end ? get(which).is_on : command === 'on';
    if (end) now[end] = to;
    // The other one makes room.
    const other = end === 'from' ? 'to' : 'from';
    const is_warmer = (which === 'frost') === (other === 'to');
    if (end) now[other] = is_warmer ? Math.max(now[other], to + 2) : Math.min(now[other], to - 2);
    const json = { enabled: is_on, min: Math.min(now.from, now.to), max: Math.max(now.from, now.to), units };
    ask(`${SERVICE}/monitor/protection/${PROTECTIONS[which].of}`, { method: 'POST', json });
    save('devices', [
        { key: `${id} ${which}`, ...switched(is_on) },
        { key: `${id} ${which}_from`, target: now.from },
        { key: `${id} ${which}_to`, target: now.to },
    ]);
}
