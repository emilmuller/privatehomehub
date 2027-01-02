// A house with nothing real in it. Every device does what it is told, and it gets warmer where the heating is on.

const plugin = {
    name: 'Demo house',
    icon: 'smart-home',
    about: 'Simulated lights, heating, locks and sensors for testing.',
};

const lamp = (key, room, name, more) => ({
    key, room, name, kind: 'light', state: more.level ? 'on' : 'off', is_on: !!more.level, level: more.level || null,
    can: ['on', 'off', 'level', ...(more.warmth ? ['warmth'] : []), ...(more.color ? ['warmth', 'color'] : [])],
    details: { warmth: more.color ? undefined : more.warmth, color: more.color, warmest: 2200, coolest: 6500 },
});
const heater = (key, room, value, target) => ({
    key, room, name: 'Heating', kind: 'climate', value, target, unit: '°C', is_on: true, mode: 'heat',
    state: value < target ? 'heating' : 'idle', can: ['on', 'off', 'target', 'mode'],
    details: { least: 7, most: 28, step: 0.5, modes: ['off', 'heat', 'auto'] },
});
const blinds = (key, room, name, level) => ({
    key, room, name, kind: 'cover', what: 'blind', state: level ? 'open' : 'closed', is_on: level > 0, level,
    can: ['open', 'close', 'level', 'stop'],
});
const sensor = (key, room, name, what, value, unit) => ({ key, room, name, kind: 'sensor', what, value, unit });
const notice = (key, room, name, what, state, is_on = false) => ({ key, room, name, kind: 'sensor', what, state, is_on });
const battery = (key, room, name, value) => ({ ...sensor(key, room, name, 'battery', value, '%'), minor: true });
const plug = (key, room, name, is_on) => ({
    key, room, name, kind: 'switch', state: is_on ? 'on' : 'off', is_on, can: ['on', 'off'],
});
const scene = (key, name) => ({ key, name, kind: 'scene', can: ['run'] });

const FLOORS = {
    'Ground floor': { level: 0, rooms: ['Living room', 'Kitchen', 'Hall'] },
    Upstairs: { level: 1, rooms: ['Bedroom', 'Bathroom'] },
};
// The garage and the garden are on none.
const floor_of = room => {
    const [name, floor] = Object.entries(FLOORS).find(([, { rooms }]) => rooms.includes(room)) ?? [];
    return name && { name, level: floor.level };
};

const EVERYTHING = [
    scene('good-night', 'Good night'),
    scene('film', 'Movie night'),
    scene('away', 'Everyone is out'),
    scene('smoke', 'Test the smoke alarm'),
    { key: 'alarm', name: 'Alarm', kind: 'alarm', state: 'disarmed', is_on: false, can: ['mode', 'disarm'],
      careful: ['disarm'], details: { modes: ['armed_home', 'armed_away', 'armed_night'] } },
    sensor('power', null, 'Electricity', 'power', 1240, 'W'),

    lamp('living-ceiling', 'Living room', 'Ceiling', { level: 70, warmth: 2700 }),
    lamp('living-sofa', 'Living room', 'Sofa lamp', { level: 45, color: '#ff8f5a' }),
    lamp('living-shelf', 'Living room', 'Shelf', { level: 80, color: '#9a6bff' }),
    lamp('living-reading', 'Living room', 'Reading lamp', { level: 0, warmth: 4000 }),
    heater('living-heating', 'Living room', 21.4, 21.5),
    blinds('living-blinds', 'Living room', 'Garden blinds', 60),
    { key: 'living-speaker', room: 'Living room', name: 'Speaker', kind: 'media', what: 'speaker', state: 'playing',
      is_on: true, level: 30, can: ['play', 'pause', 'next', 'previous', 'level', 'mode'], mode: 'Radio',
      details: { title: 'Clair de lune', by: 'Claude Debussy', modes: ['Radio', 'Our music', 'Bluetooth'] } },
    plug('living-tree', 'Living room', 'Christmas tree', true),
    plug('living-corner', 'Living room', 'Plug in the corner', true),
    lamp('living-corner-up', 'Living room', 'Upper bulb', { level: 60, warmth: 2700 }),
    lamp('living-corner-down', 'Living room', 'Lower bulb', { level: 40, warmth: 2200 }),
    sensor('living-humidity', 'Living room', 'Humidity', 'humidity', 38, '%'),
    sensor('living-air', 'Living room', 'Air', 'carbon_dioxide', 640, 'ppm'),
    battery('living-remote', 'Living room', 'Remote battery', 64),

    lamp('kitchen-ceiling', 'Kitchen', 'Ceiling', { level: 100, warmth: 4000 }),
    lamp('kitchen-counter', 'Kitchen', 'Counter', { level: 0, warmth: 3000 }),
    heater('kitchen-heating', 'Kitchen', 20.1, 21),
    plug('kitchen-coffee', 'Kitchen', 'Coffee machine', false),
    { key: 'kitchen-fan', room: 'Kitchen', name: 'Hood', kind: 'fan', state: 'off', is_on: false, level: null,
      can: ['on', 'off', 'level'] },
    sensor('kitchen-warmth', 'Kitchen', 'By the window', 'temperature', 20.3, '°C'),
    notice('kitchen-window', 'Kitchen', 'Window', 'window', 'open', true),
    notice('kitchen-smoke', 'Kitchen', 'Smoke', 'smoke', 'clear'),

    { key: 'hall-door', room: 'Hall', name: 'Front door', kind: 'lock', state: 'locked', is_on: false,
      can: ['lock', 'unlock'], careful: ['unlock'] },
    lamp('hall-ceiling', 'Hall', 'Ceiling', { level: 0, warmth: 2700 }),
    notice('hall-motion', 'Hall', 'Motion', 'motion', 'clear'),
    battery('hall-lock', 'Hall', 'Lock battery', 11),

    lamp('bedroom-ceiling', 'Bedroom', 'Ceiling', { level: 0, warmth: 2700 }),
    lamp('bedroom-night', 'Bedroom', 'Night lamp', { level: 0, color: '#ff9a3d' }),
    heater('bedroom-heating', 'Bedroom', 18.2, 18),
    blinds('bedroom-blinds', 'Bedroom', 'Blinds', 0),

    heater('bath-heating', 'Bathroom', 22.8, 23),
    sensor('bath-humidity', 'Bathroom', 'Humidity', 'humidity', 57, '%'),
    notice('bath-floor', 'Bathroom', 'Floor', 'moisture', 'dry'),

    { key: 'garage-door', room: 'Garage', name: 'Garage door', kind: 'cover', what: 'garage', state: 'closed',
      is_on: false, can: ['open', 'close', 'stop'], careful: ['open'] },
    plug('garage-car', 'Garage', 'Car charger', true),
    { key: 'robot', name: 'Robot', room: 'Hall', kind: 'vacuum', state: 'docked', is_on: false,
      can: ['start', 'pause', 'dock'] },
    { key: 'pump', room: 'Garden', name: 'Fountain', kind: 'switch', state: 'off', is_on: false, can: ['on', 'off'],
      reachable: false },
];

function keep_up() {
    const known = rows('devices');
    if (known.length === 0) {
        replace('devices', EVERYTHING.map(it => ({ ...it, floor: floor_of(it.room) })));
        return 20;
    }
    const news = known.filter(it => it.kind === 'climate').map(({ key, value, target, is_on }) => {
        const wanted = is_on ? target : 16;
        const next = Math.abs(wanted - value) < 0.1 ? wanted : value + Math.sign(wanted - value) * 0.1;
        return { key, value: Number(next.toFixed(1)), state: !is_on ? 'off' : next < wanted ? 'heating' : 'idle' };
    });
    save('devices', [...news, { key: 'power', value: 1100 + Math.round(Math.random() * 300) }]);
    return 20;
}

const SIMPLE = {
    on: ({ kind, level }) => ({ is_on: true, state: 'on', ...(kind === 'light' && { level: level || 70 }) }),
    off: ({ kind }) => ({ is_on: false, state: 'off', ...(kind === 'light' && { level: null }) }),
    open: ({ can }) => ({ is_on: true, state: 'open', ...(can.includes('level') && { level: 100 }) }),
    close: ({ can }) => ({ is_on: false, state: 'closed', ...(can.includes('level') && { level: 0 }) }),
    stop: () => ({}),
    lock: () => ({ is_on: false, state: 'locked' }),
    unlock: () => ({ is_on: true, state: 'unlocked' }),
    disarm: () => ({ is_on: false, state: 'disarmed', mode: null }),
    play: () => ({ is_on: true, state: 'playing' }),
    pause: ({ kind }) => ({ is_on: false, state: kind === 'media' ? 'paused' : 'docked' }),
    start: () => ({ is_on: true, state: 'cleaning' }),
    dock: () => ({ is_on: false, state: 'docked' }),
    next: ({ details }) => ({ details: { ...details, title: 'Gymnopédie No. 1', by: 'Erik Satie' } }),
    previous: ({ details }) => ({ details: { ...details, title: 'Clair de lune', by: 'Claude Debussy' } }),
};

function control(device, command, to) {
    const { key, kind, details } = device;
    const tell = columns => save('devices', { key, ...columns });
    if (SIMPLE[command]) return tell(SIMPLE[command](device));
    if (command === 'target') return tell({ target: to, state: device.value < to ? 'heating' : 'idle' });
    if (command === 'warmth') return tell({ is_on: true, state: 'on', details: { ...details, warmth: to, color: undefined } });
    if (command === 'color') return tell({ is_on: true, state: 'on', details: { ...details, color: to, warmth: undefined } });
    if (command === 'level') {
        const words = { cover: ['closed', 'open'], media: [device.state, device.state] }[kind] ?? ['off', 'on'];
        return tell({ level: to, is_on: kind === 'media' ? device.is_on : to > 0, state: words[to > 0 ? 1 : 0] });
    }
    if (command === 'mode') {
        if (kind === 'alarm') return tell({ mode: to, state: to, is_on: true });
        return tell(kind === 'climate' ? { mode: to, is_on: to !== 'off', state: to === 'off' ? 'off' : 'idle' } : { mode: to });
    }
    if (command === 'run') run_scene(key);
}

function run_scene(key) {
    const all = rows('devices');
    if (key === 'smoke') {
        const is_on = !all.find(it => it.key === 'kitchen-smoke').is_on;
        return save('devices', { key: 'kitchen-smoke', is_on, state: is_on ? 'detected' : 'clear' });
    }
    const some = (wanted, columns) => all.filter(wanted).map(it => ({ key: it.key, ...columns(it) }));
    const lamps = some(it => it.kind === 'light', SIMPLE.off);
    const doors = some(it => it.kind === 'lock', SIMPLE.lock);
    const film = [
        { key: 'living-sofa', is_on: true, state: 'on', level: 15 },
        { key: 'living-blinds', ...SIMPLE.close({ can: ['level'] }) },
    ];
    save('devices', key === 'film'
        ? [...lamps.filter(it => it.key.startsWith('living') && it.key !== 'living-sofa'), ...film]
        : [...lamps, ...doors]);
}
