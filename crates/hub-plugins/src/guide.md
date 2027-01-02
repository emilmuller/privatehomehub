# Building a plugin

A plugin connects the hub with something else and keeps what it hears up to date: a service on the internet, or a
device at home that speaks HTTP or WebSocket. It is one JavaScript program that runs on the hub. What it writes are rows
in home, so everything works with it at once: you with query, screens, schedules that watch a query, and the page House
in everyone's app for devices.

Build one when something has to come in regularly or a device has to be controlled. To look something up once,
opening its address is enough. Look up how the service works before you write, with search_web and open, and never guess
addresses or fields.

```js
const plugin = {
    name: 'Parcels',                        // one or two words
    icon: 'mail',                           // of the same icons as screens
    about: 'Where your parcels are.',       // for people, one sentence
    reaches: ['api.example.com'],           // services on the internet. The owner agrees to them
    settings: [
        field('key', 'Access key', { kind: 'secret', hint: 'On example.com under Account, API.' }),
    ],
    tables: {
        parcels: { about: 'Parcels on their way.', columns: { carrier: 'text', status: 'text', due: 'date' } },
    },
    actions: { track: { about: 'Follows another parcel.', input: '{ number: string }', changes: true } },
};
const headers = { authorization: `Bearer ${settings.key}` };

function keep_up() {
    const { shipments } = get('/v1/shipments', { headers });
    replace('parcels', shipments.map(it => ({ key: it.id, carrier: it.carrier, status: it.status, due: it.eta })));
    return 900;
}

const actions = { track: ({ number }) => post('/v1/shipments', { number }, { headers }) };
```

## What it says about itself
- settings: what people enter in the app, never through you. field(name, label, { kind, placeholder, hint, optional,
  once, more, options }). kind is text, address (of a device at home or a server of their own), secret (passwords and
  keys) or choice with options [{ value, label }]. once: only for sign_in, forgotten afterwards. more: hidden behind
  "More", for the few who need it.
- Only what is in reaches (https, on the public internet) or was entered as an address can be opened. '*.example.com'
  stands for all names below it. An address that starts with / belongs to the first address entered, or else to the
  first in reaches.
- tables: tables of its own in home. The hub makes them and adds id, plugin and key. Types are text, number, integer,
  boolean, date, timestamp and json. A name that someone else uses already is refused.
- actions: what you can do with it through use_plugin. changes: it changes something. careful: a person has to agree
  every time, for what costs money or cannot be taken back.

## Its functions, all optional
- sign_in(): runs once with what people entered. Returns the name of the account for them to see. keep('token', value)
  keeps something that it got, which is settings.token from then on. ask_for('code', 'Enter the code from the text
  message') asks for one more setting.
- keep_up(): runs for as long as the plugin is on. Returns in how many seconds to run it again, or stays inside and
  listens. Ask as rarely as makes sense, and let a service that can report changes do that.
- control(device, command, to): does something with one of its devices. device has the key and the columns. A device gets
  one command at a time, and of several that set the same thing only the last.
- The functions in actions get their input and return what you get to see.

## What it can use
Everything waits by itself: there is no async, no await and no fetch. Nothing stays in variables between two runs, so
use rows or keep.
- get(address, { headers, query, user: [name, password], seconds }) and post(address, value, { … }) return the parsed
  JSON and end the run if the answer is an error. request(address, { method, headers, query, json, form, body }) returns
  { status, ok, headers, text, json() } whatever the answer is.
- browser(): for services whose app signs in on a web page. browser().open(address, { method, query, form, headers })
  keeps cookies and follows redirects. It returns { address, status, ok, text } of the last page, or only the address if
  that is one for an app, such as example://signed-in?code=123. proof() returns { verifier, challenge } for PKCE.
- socket(address, { headers }): send(value), receive(seconds) returns the next message, parsed if it is JSON, or null if
  none came in time, close().
- replace(table, rows): these are all there are. save(table, rows): changes the columns given and adds new rows.
  remove(table, keys). rows(table): what the plugin wrote before. Every row needs key, a text that stays the same.
- keep(name, value) for tokens, also when a service gives out new ones. null forgets it.
- wait(seconds), log(…) for you to read later. today() is '2026-12-31' where the home is, local_time(date) the clock there
  as '2026-12-31T18:30:00', and moment('2026-12-31T18:30') turns that into an exact time such as '2026-12-31T17:30:00Z'.
- throw new Error('The door is blocked') is for people to read. The hub tries again soon. try_later(3600, 'Weather Now
  received too many requests') does the same and says in how many seconds. Every other error counts as a mistake in the
  program.
- A secret is only a mark that becomes the real one on its way out. Put it into headers, queries or bodies as it is. It
  cannot be encoded, cut or compared. For a name and password in the header use user.

## Devices
Every plugin can write to the table 'devices' without naming it in tables. They appear on the page House, and
use_devices works with them.
```js
save('devices', { key: 'lamp-1', name: 'Ceiling', room: 'Kitchen', kind: 'light', state: 'on', is_on: true, level: 60,
    can: ['on', 'off', 'level'] });
```
- kind: light, switch, climate, cover, lock, alarm, media, fan, vacuum, mower, valve, scene, sensor, setting, other.
- what: more exactly, such as garage, temperature, motion. state: one word. is_on. level: 0 to 100. value and unit: what
  it measures. target: what it should reach. mode: one of details.modes. minor: true for what nobody looks for, such as
  the battery of a sensor. reachable: false if it does not answer.
- room: its name, if the other side knows it. floor: the name of the floor that the room is on, or { name, level } with 0
  for the ground floor. Both only count until someone at home says something else.
- details: { least, most, step, modes, color: '#ffb46b', warmth, warmest, coolest (kelvin), title, by, thing, period, says,
  is_outside }. is_outside: true for a sensor that measures outdoors, so that it doesn't count for the room it's in.
- thing: the same text for every row of one real device, such as its id. Its settings, scenes and sensors are then on the
  page of the device itself, without the name of the device in theirs: 'Hall heat pump' has 'Hall heat pump fan speed'.
  The app draws a picture for a setting with what: fan_speed (modes auto, 1 to 5), vertical_airflow (auto, 1 to 5,
  swing) and horizontal_airflow (auto, left, left_center, center, right_center, right, wide, swing).
- period: { from, until } while something is on for a while, such as a holiday mode. says: what the maker calls a fault.
- can: which of these it understands: on, off, open, close, stop, lock, unlock, disarm, play, pause, next, previous,
  run, start, dock, and with a value level, target, mode, warmth, color, period ({ from, until }). careful: those of them
  that a person has to confirm, such as unlock and opening a garage.
- control does not have to write anything if keep_up hears about the change soon. Otherwise save the new state there.
