// MELCloud (melcloud.com) is the service of Mitsubishi Electric for heat pumps and ventilation with one of its older Wi-Fi
// adapters. There is no documentation. Others have found out how its website works, such as pymelcloud.
//
// One look brings everything. It has to be a rare one: whoever asks too often is locked out for hours. After a command, the
// service says at once how things are.

const plugin = {
    name: 'MELCloud',
    icon: 'thermostat',
    about: 'Control the heat pumps from Mitsubishi Electric that you have in the MELCloud app.',
    reaches: ['app.melcloud.com'],
    settings: [
        field('email', 'Email address', { hint: 'The one you use to sign in to the MELCloud app.' }),
        field('password', 'Password', { kind: 'secret', once: true }),
    ],
    tables: {
        melcloud_reports: {
            about: 'When each unit from MELCloud last reported something.',
            columns: { reported: 'text', noticed: 'timestamp' },
        },
        melcloud_protections: {
            about: 'The frost protection and the holiday mode of each unit from MELCloud, and when the hub asked for them.',
            columns: { asked: 'timestamp', frost: 'json', holiday: 'json' },
        },
    },
    // Home Assistant signs in the same way, and keeps the same.
    moves_from: { melcloud: { email: 'username', token: 'token' } },
};

const SERVICE = 'https://app.melcloud.com/Mitsubishi.Wifi.Client';
/// Others were locked out with less than five minutes.
const LOOK_EVERY = 360;
/// Asking again would only make it longer.
const WHEN_LOCKED_OUT = 2 * 3600;
const HOUR = 3600 * 1000;
/// Frost protection and holiday mode aren't in the look. Hardly anybody changes them, and each one is a request.
const LOOK_AT_PROTECTIONS = 12 * HOUR;
/// They report every ten minutes. One that hasn't for this long can't be reached.
const SILENT = HOUR;

function sign_in() {
    const { LoginData, LoginMinutes } = post(`${SERVICE}/Login/ClientLogin`, {
        Email: settings.email,
        Password: settings.password,
        Language: 0,
        AppVersion: '1.19.1.1',
        Persist: true,
        CaptchaResponse: null,
    });
    if (!LoginData?.ContextKey) {
        throw new OutsideError(LoginMinutes > 0
            ? `MELCloud blocked the sign-in after too many attempts. Try again in ${LoginMinutes} minutes`
            : 'Wrong email address or password');
    }
    keep('token', LoginData.ContextKey);
    return settings.email;
}

function send(path, json, query) {
    const answer = request(`${SERVICE}${path}`, {
        method: json ? 'POST' : 'GET',
        json,
        query,
        headers: { 'x-mitscontextkey': settings.token, 'x-requested-with': 'XMLHttpRequest', cookie: 'policyaccepted=true' },
    });
    if (answer.status === 401) try_later(WHEN_LOCKED_OUT, 'Your MELCloud sign-in has expired. Sign in again');
    if (answer.status === 429) try_later(WHEN_LOCKED_OUT, 'MELCloud received too many requests. It works again in a few hours');
    return answer;
}

function ask(path, json, query) {
    const answer = send(path, json, query);
    if (!answer.ok) try_later(LOOK_EVERY, `MELCloud returned an error (${answer.status})`);
    return answer.json();
}

function keep_up() {
    const all = ask('/User/ListDevices').flatMap(units);
    const reports = last_reports(all);
    replace('melcloud_reports', reports);
    const show = protections => replace('devices', all.flatMap((unit, at) => [
        ...devices(unit, is_there(unit, reports[at])),
        ...protection(unit, protections.get(`${unit.DeviceID}`)),
    ]));
    const known = new Map(rows('melcloud_protections').map(it => [it.key, it]));
    show(known);
    // One unit each time, so that several don't ask for a lot at once.
    const due = all.find(({ DeviceID }) => !(Date.now() - Date.parse(known.get(`${DeviceID}`)?.asked) < LOOK_AT_PROTECTIONS));
    if (due) show(known.set(`${due.DeviceID}`, look_at_protections(due.DeviceID, known.get(`${due.DeviceID}`))));
    return LOOK_EVERY;
}

/// Everything else works without them, so it doesn't matter if the service has none or can't say it right now.
function look_at_protections(id, before = {}) {
    const query = { id, tableName: 'DeviceLocation' };
    const look = what => {
        const answer = send(`/${what}/GetSettings`, null, query);
        return answer.ok ? answer.json() : null;
    };
    const frost = look('FrostProtection') ?? before.frost ?? null;
    const holiday = look('HolidayMode') ?? before.holiday ?? null;
    const now = { key: `${id}`, asked: new Date().toISOString(), frost, holiday };
    save('melcloud_protections', now);
    return now;
}

/// When each of them has last reported something new, by the clock here. The service only says it by the clock at home and
/// not which one that is, so a report that is new here happened half a day after it at the latest.
function last_reports(all) {
    const known = new Map(rows('melcloud_reports').map(it => [it.key, it]));
    return all.map(({ DeviceID, Device }) => {
        const [key, reported] = [`${DeviceID}`, Device.LastTimeStamp ?? ''];
        if (known.get(key)?.reported === reported) return known.get(key);
        const latest = Date.parse(`${reported}Z`) + 12 * HOUR;
        return { key, reported, noticed: new Date(Math.min(Date.now(), latest || 0)).toISOString() };
    });
}

/// The service also calls some offline that report all the time.
const is_there = ({ Device }, { noticed }) => !Device.Offline || Date.now() - Date.parse(noticed) < SILENT;

/// A building has units, and so have its floors and areas. Some are in it twice.
function units({ Structure }) {
    const places = [Structure, ...Structure.Areas ?? [], ...(Structure.Floors ?? []).flatMap(it => [it, ...it.Areas ?? []])];
    const all = places.flatMap(it => it.Devices ?? []);
    return [...new Map(all.map(it => [it.DeviceID, it])).values()];
}

// What there is

const [AIR, WATER, FRESH_AIR] = [0, 1, 3];

const key_of = ({ BuildingID, DeviceID }) => `${BuildingID}/${DeviceID}`;
const name_for = ({ DeviceName }) => DeviceName?.trim() || 'Heat pump';
/// All parts of one say which one it is and of which kind.
const together = (unit, parts) => parts.filter(Boolean)
    .map(it => ({ ...it, details: { ...it.details, thing: key_of(unit), type: unit.Device.DeviceType } }));

const devices = (one, reachable) => {
    const about = { HideVaneControls: one.HideVaneControls, Presets: one.Presets, ...one.Device };
    const unit = { key: key_of(one), name: name_for(one), about };
    const parts = { [AIR]: air, [WATER]: water, [FRESH_AIR]: fresh_air }[about.DeviceType]?.(unit) ?? [];
    const problem = {
        key: `${unit.key} problem`,
        name: `${unit.name} fault`,
        kind: 'sensor',
        what: 'problem',
        minor: true,
        ...switched(!!about.HasError),
        details: { says: about.HasError ? fault(about) : undefined },
    };
    const signal = about.WifiSignalStrength < 0 && {
        key: `${unit.key} signal`,
        name: `${unit.name} Wi-Fi signal`,
        kind: 'sensor',
        what: 'signal_strength',
        value: about.WifiSignalStrength,
        unit: 'dBm',
        minor: true,
    };
    const outside = about.HasOutdoorTemperature && about.OutdoorTemperature != null && {
        key: `${unit.key} outside`,
        name: `${unit.name} outdoor temperature`,
        kind: 'sensor',
        what: 'temperature',
        value: about.OutdoorTemperature,
        unit: '°C',
        details: { is_outside: true },
    };
    const energy = about.HasEnergyConsumedMeter && about.CurrentEnergyConsumed > 0 && {
        key: `${unit.key} energy`,
        name: `${unit.name} energy use`,
        kind: 'sensor',
        what: 'energy',
        value: about.CurrentEnergyConsumed / 1000,
        unit: 'kWh',
    };
    return together(one, [...parts, problem, outside, energy, signal]).map(it => ({ reachable, ...it }));
};

const NO_FAULT = 8000;
/// What its maker calls it, and the code that a technician asks for.
const fault = ({ ErrorCode, ErrorMessages }) =>
    [String(ErrorMessages ?? '').trim(), ErrorCode && ErrorCode !== NO_FAULT && `Code ${ErrorCode}`].filter(Boolean).join('. ') || undefined;

/// The service keeps both by itself. It doesn't matter for them whether the unit can be reached right now.
function protection(one, { frost, holiday } = {}) {
    const [key, name] = [key_of(one), name_for(one)];
    const limit = (part, words, target, [least, most]) => ({
        key: `${key} ${part}`, name: `${name} ${words}`, kind: 'setting', unit: '°C', minor: true,
        target: target ?? least, details: { least, most, step: 1 }, can: ['target'],
    });
    return together(one, [
        frost && {
            key: `${key} frost`, name: `${name} frost protection`, kind: 'switch', what: 'frost_protection', minor: true,
            ...switched(!!frost.FPEnabled), can: ['on', 'off'],
        },
        frost && limit('frost_from', 'frost protection starts below', frost.FPMinTemperature, FROST_FROM),
        frost && limit('frost_to', 'frost protection stops at', frost.FPMaxTemperature, FROST_TO),
        holiday && {
            key: `${key} holiday`, name: `${name} holiday mode`, kind: 'switch', what: 'holiday_mode', minor: true,
            ...holiday_now(holiday), can: ['off', 'period'],
        },
    ]);
}

/// What the service takes, in °C. There have to be at least two degrees between them.
const [FROST_FROM, FROST_TO] = [[4, 14], [6, 16]];

function holiday_now({ HMEnabled, HMStartDate, HMEndDate }) {
    const [from, until] = [HMStartDate, HMEndDate].map(at => at ? moment(at) : undefined);
    const is_over = until && Date.parse(until) < Date.now();
    if (!HMEnabled || is_over) return { ...switched(false), details: {} };
    const is_on = !(from && Date.parse(from) > Date.now());
    return { is_on, state: is_on ? 'on' : 'planned', details: { period: { from, until } } };
}

const switched = is_on => ({ is_on, state: is_on ? 'on' : 'off' });
/// The name of a code, and the code of a name.
const name_of = (names, code) => names.find(([, theirs]) => theirs === code)?.[0];
const code_of = (names, name) => names.find(([ours]) => ours === name)?.[1];
const choice = (what, key, name, names, code, minor) => ({
    key,
    name,
    kind: 'setting',
    what,
    ...chosen(names, code),
    details: { modes: names.map(([ours]) => ours) },
    can: ['mode'],
    minor,
});
const chosen = (names, code) => ({ mode: name_of(names, code), state: name_of(names, code) });

/// The flag for it.
const POWER = 1;
const MODES = [['heat', 1], ['cool', 3], ['auto', 8], ['dry', 2], ['fan_only', 7]];
const DOES = { heat: 'heating', cool: 'cooling', auto: 'auto', dry: 'drying', fan_only: 'fan' };
const SPEEDS = [['auto', 0], ['1', 1], ['2', 2], ['3', 3], ['4', 4], ['5', 5]];
const UP_DOWN = [['auto', 0], ['1', 1], ['2', 2], ['3', 3], ['4', 4], ['5', 5], ['swing', 7]];
const SIDES = [
    ['auto', 0], ['left', 1], ['left_center', 2], ['center', 3], ['right_center', 4], ['right', 5], ['wide', 8], ['swing', 12],
];

/// How one is now, whether it comes from a look or from the answer to a command.
const air_now = has => {
    const mode = name_of(MODES, has.OperationMode);
    return {
        state: has.Power ? DOES[mode] ?? 'on' : 'off',
        is_on: has.Power,
        value: has.RoomTemperature,
        target: mode === 'fan_only' ? null : has.SetTemperature,
        mode: has.Power ? mode : 'off',
    };
};

function air({ key, name, about }) {
    const [least, most] = {
        heat: [about.MinTempHeat, about.MaxTempHeat],
        auto: [about.MinTempAutomatic, about.MaxTempAutomatic],
    }[name_of(MODES, about.OperationMode)] ?? [about.MinTempCoolDry, about.MaxTempCoolDry];
    const has = {
        heat: about.CanHeat, cool: about.CanCool, auto: about.ModelSupportsAuto, dry: about.CanDry, fan_only: true,
    };
    const modes = MODES.map(([ours]) => ours).filter(ours => has[ours] !== false);
    const speeds = SPEEDS.filter(([, code]) => code ? code <= (about.NumberOfFanSpeeds ?? 5) : about.HasAutomaticFanSpeed);
    const swings = ([ours]) => ours !== 'swing' || about.SwingFunction !== false;
    return [
        {
            key,
            name,
            kind: 'climate',
            unit: '°C',
            details: { least, most, step: about.TemperatureIncrement ?? 0.5, modes: ['off', ...modes] },
            can: ['on', 'off', 'target', 'mode'],
            ...air_now(about),
        },
        about.NumberOfFanSpeeds !== 0 && {
            ...choice('fan_speed', `${key} speed`, `${name} fan speed`, speeds, about.FanSpeed, false),
            // How fast it really is, which says more than “auto”.
            level: about.Power && about.ActualFanSpeed > 0 ? 100 * about.ActualFanSpeed / (about.NumberOfFanSpeeds ?? 5) : 0,
        },
        // The service has these two the wrong way round.
        about.ModelSupportsVaneHorizontal && !about.HideVaneControls
            && choice('vertical_airflow', `${key} up_down`, `${name} vertical airflow`, UP_DOWN.filter(swings), about.VaneVerticalDirection, true),
        about.ModelSupportsVaneVertical && !about.HideVaneControls
            && choice('horizontal_airflow', `${key} sides`, `${name} horizontal airflow`, SIDES.filter(swings), about.VaneHorizontalDirection, true),
        ...(about.Presets ?? []).map((preset, at) => ({
            key: `${key} preset${preset.ID}`,
            name: `${name} ${preset.NumberDescription?.trim() || `Preset ${at + 1}`}`,
            kind: 'scene',
            what: 'preset',
            minor: true,
            details: { sets: sets_of(preset) },
            can: ['run'],
            is_on: is_like(sets_of(preset), about),
        })),
    ];
}

/// What a preset sets: the name in it and in a look, and the name in a command with the flag for it.
const IN_PRESET = [
    ['Power', 'Power', POWER],
    ['OperationMode', 'OperationMode', 2],
    ['SetTemperature', 'SetTemperature', 4],
    ['FanSpeed', 'SetFanSpeed', 8],
    ['VaneVerticalDirection', 'VaneVertical', 0x10],
    ['VaneHorizontalDirection', 'VaneHorizontal', 0x100],
];
/// In the words of a command, whichever of the two names the service uses there.
const sets_of = preset => Object.fromEntries(
    IN_PRESET.map(([seen, sent]) => [sent, preset[sent] ?? preset[seen]]).filter(([, to]) => to != null));
const is_like = (sets, has) => IN_PRESET.every(([seen, sent]) => sets[sent] === undefined || sets[sent] === has[seen]);

const ZONE_MODES = [['heat', 0], ['heat_flow', 1], ['heat_curve', 2], ['cool', 3], ['cool_flow', 4]];
const [HEATS_WATER, HEATS, COOLS] = [1, 2, 3];

const zone_now = (has, zone) => ({
    state: !has.Power ? 'off' : has[`IdleZone${zone}`] ? 'idle'
        : { [HEATS]: 'heating', [COOLS]: 'cooling' }[has.OperationMode] ?? 'idle',
    is_on: has.Power,
    value: has[`RoomTemperatureZone${zone}`],
    target: has[`SetTemperatureZone${zone}`],
    mode: name_of(ZONE_MODES, has[`OperationModeZone${zone}`]),
});
const tank_now = has => ({
    state: !has.Power ? 'off' : has.OperationMode === HEATS_WATER ? 'heating' : 'idle',
    is_on: has.Power,
    value: has.TankWaterTemperature,
    target: has.SetTankWaterTemperature,
    mode: has.ForcedHotWaterMode ? 'now' : 'auto',
});

function water({ key, name, about }) {
    const modes = ZONE_MODES.map(([ours]) => ours);
    const zone = number => ({
        key: `${key} zone${number}`,
        name: about.HasZone2 ? `${name} zone ${number}` : name,
        kind: 'climate',
        unit: '°C',
        details: {
            least: about.MinSetTemperature,
            most: about.MaxSetTemperature,
            step: about.TemperatureIncrement ?? 0.5,
            modes: modes.filter(ours => ours.startsWith('heat') ? about.CanHeat !== false : about.CanCool),
        },
        can: ['on', 'off', 'target', 'mode'],
        ...zone_now(about, number),
    });
    const tank = {
        key: `${key} tank`,
        name: `${name} hot water`,
        kind: 'climate',
        what: 'water',
        unit: '°C',
        details: { least: 40, most: about.MaxTankTemperature ?? 60, step: 1, modes: ['auto', 'now'] },
        can: ['target', 'mode'],
        ...tank_now(about),
    };
    return [zone(1), about.HasZone2 && zone(2), about.HasHotWaterTank && tank];
}

const VENTILATION = [['recovery', 0], ['bypass', 1], ['auto', 2]];

const fresh_air_now = has => ({ ...switched(has.Power), mode: name_of(VENTILATION, has.VentilationMode) });

function fresh_air({ key, name, about }) {
    const speeds = SPEEDS.filter(([, code]) => code <= (about.NumberOfFanSpeeds ?? 4));
    return [
        {
            key,
            name,
            kind: 'fan',
            details: { modes: VENTILATION.map(([ours]) => ours) },
            can: ['on', 'off', 'mode'],
            ...fresh_air_now(about),
        },
        choice('fan_speed', `${key} speed`, `${name} fan speed`, speeds, about.FanSpeed, false),
        about.RoomTemperature != null && {
            key: `${key} room`, name: `${name} room temperature`, kind: 'sensor', what: 'temperature',
            value: about.RoomTemperature, unit: '°C',
        },
        about.HasCO2Sensor && {
            key: `${key} co2`, name: `${name} CO₂`, kind: 'sensor', what: 'carbon_dioxide', value: about.RoomCO2Level, unit: 'ppm',
        },
    ];
}

// Controlling it

/// What is different then, and the flags that say so. Without them, the service leaves it as it is.
const CHANGES = {
    [AIR]: {
        '': {
            on: () => [{ Power: true }, POWER],
            off: () => [{ Power: false }, POWER],
            target: to => [{ SetTemperature: to }, 4],
            mode: to => to === 'off' ? [{ Power: false }, POWER]
                : [{ Power: true, OperationMode: code_of(MODES, to) }, POWER + 2],
        },
        speed: { mode: to => [{ SetFanSpeed: code_of(SPEEDS, to) }, 8] },
        up_down: { mode: to => [{ VaneVertical: code_of(UP_DOWN, to) }, 0x10] },
        sides: { mode: to => [{ VaneHorizontal: code_of(SIDES, to) }, 0x100] },
    },
    [WATER]: {
        zone1: zone(1, 0x200000080, 8),
        zone2: zone(2, 0x800000200, 0x10),
        tank: {
            target: to => [{ SetTankWaterTemperature: to }, 0x1000000000020],
            mode: to => [{ ForcedHotWaterMode: to === 'now' }, 0x10000],
        },
    },
    [FRESH_AIR]: {
        '': {
            on: () => [{ Power: true }, POWER],
            off: () => [{ Power: false }, POWER],
            mode: to => [{ VentilationMode: code_of(VENTILATION, to) }, 4],
        },
        speed: { mode: to => [{ SetFanSpeed: code_of(SPEEDS, to) }, 8] },
    },
};

function zone(number, target, mode) {
    return {
        on: () => [{ Power: true }, POWER],
        off: () => [{ Power: false }, POWER],
        target: to => [{ [`SetTemperatureZone${number}`]: to }, target],
        mode: to => [{ [`OperationModeZone${number}`]: code_of(ZONE_MODES, to) }, mode],
    };
}

function control({ key, details = {} }, command, to) {
    const [unit, part = ''] = key.split(' ');
    const id = Number(unit.split('/')[1]);
    const { type, sets, period, ...others } = details;
    if (part === 'holiday') {
        const now = holiday_now(set_holiday(id, command === 'period' ? to : null));
        return save('devices', { key, ...now, details: { type, ...others, ...now.details } });
    }
    if (part.startsWith('frost')) {
        const { FPEnabled, FPMinTemperature, FPMaxTemperature } = set_frost(id, part, command, to);
        return save('devices', [
            { key: `${unit} frost`, ...switched(FPEnabled) },
            { key: `${unit} frost_from`, target: FPMinTemperature },
            { key: `${unit} frost_to`, target: FPMaxTemperature },
        ]);
    }
    // A preset sets everything at once.
    const [change, flags] = sets
        ? [sets, IN_PRESET.reduce((sum, [, sent, flag]) => sent in sets ? sum + flag : sum, 0)]
        : CHANGES[type][part][command](to);
    const setter = { [AIR]: 'SetAta', [WATER]: 'SetAtw', [FRESH_AIR]: 'SetErv' }[type];
    const then = ask(`/Device/${setter}`, { DeviceID: id, ...change, EffectiveFlags: flags, HasPendingCommand: true });
    // It says less about them here than in a look, and calls some of it something else.
    const all = {
        [AIR]: () => [
            { key: unit, ...air_now(then) },
            { key: `${unit} speed`, ...chosen(SPEEDS, then.SetFanSpeed) },
            { key: `${unit} up_down`, ...chosen(UP_DOWN, then.VaneVertical) },
            { key: `${unit} sides`, ...chosen(SIDES, then.VaneHorizontal) },
        ],
        [WATER]: () => [
            { key: `${unit} zone1`, ...zone_now(then, 1) },
            { key: `${unit} zone2`, ...zone_now(then, 2) },
            { key: `${unit} tank`, ...tank_now(then) },
        ],
        [FRESH_AIR]: () => [
            { key: unit, ...fresh_air_now(then) },
            { key: `${unit} speed`, ...chosen(SPEEDS, then.SetFanSpeed) },
        ],
    }[type]();
    const known = rows('devices');
    const keys = new Set(known.map(it => it.key));
    const has = Object.fromEntries(IN_PRESET.map(([seen, sent]) => [seen, then[sent]]));
    const presets = known.filter(it => it.key.startsWith(`${unit} preset`))
        .map(({ key, details }) => ({ key, is_on: is_like(details.sets, has) }));
    save('devices', [...all.filter(it => keys.has(it.key)).map(it => ({ reachable: true, ...it })), ...presets]);
}

function set_frost(id, part, command, to) {
    const { frost } = rows('melcloud_protections').find(it => it.key === `${id}`);
    let { FPEnabled: is_on, FPMinTemperature: from = FROST_FROM[0], FPMaxTemperature: until = FROST_TO[1] } = frost;
    if (part === 'frost') is_on = command === 'on';
    // The other one makes room.
    if (part === 'frost_from') [from, until] = [to, Math.max(until, to + 2)];
    if (part === 'frost_to') [from, until] = [Math.min(from, to - 2), to];
    protect('FrostProtection', { Enabled: is_on, MinimumTemperature: from, MaximumTemperature: until, DeviceIds: [id] });
    const now = { ...frost, FPEnabled: is_on, FPMinTemperature: from, FPMaxTemperature: until };
    save('melcloud_protections', { key: `${id}`, frost: now });
    return now;
}

/// It turns the unit off at the start and on again at the end, by the clock at home.
function set_holiday(id, period) {
    const { holiday } = rows('melcloud_protections').find(it => it.key === `${id}`);
    const [from, until] = period
        ? [period.from ?? new Date().toISOString(), period.until].map(at => local_time(at).slice(0, 19)) : [null, null];
    const parts = at => at && Object.fromEntries(
        ['Year', 'Month', 'Day', 'Hour', 'Minute', 'Second'].map((name, n) => [name, Number(at.split(/[-T:]/)[n])]));
    protect('HolidayMode', {
        Enabled: !!period, StartDate: parts(from), EndDate: parts(until), HMTimeZones: [{ Devices: [id] }],
    });
    const now = { ...holiday, HMEnabled: !!period, HMStartDate: from, HMEndDate: until };
    save('melcloud_protections', { key: `${id}`, holiday: now });
    return now;
}

function protect(what, change) {
    const answer = ask(`/${what}/Update`, change);
    if (answer?.Success === false) throw new Error("MELCloud didn't accept this. Try it in the MELCloud app");
}
