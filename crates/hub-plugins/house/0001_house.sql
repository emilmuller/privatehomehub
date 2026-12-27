-- The devices of the house, whichever plugins they come from.
create table house_devices (
    id            uuid primary key references entities on delete cascade,
    plugin        uuid not null,
    key           text not null,
    kind          text not null default 'other',
    what          text,
    room          text,
    state         text,
    is_on         boolean,
    level         double precision,
    value         double precision,
    unit          text,
    target        double precision,
    mode          text,
    details       jsonb not null default '{}',
    can           text[] not null default '{}',
    careful       text[] not null default '{}',
    reachable     boolean not null default true,
    minor         boolean not null default false,
    hidden        boolean not null default false,
    changed_at    timestamptz not null default now(),
    their_name    text,
    their_room    text,
    missing_since timestamptz,
    unique (plugin, key)
);

comment on table house_devices is
    'Lamps, heating, locks, sensors and everything else in the house that plugins know, as it is right now. The name is in entities. Only for reading: use the tool use_devices to switch something, because writing here changes nothing in the house. A schedule can watch a query on it.';
comment on column house_devices.kind is
    'light, switch, climate, cover (blinds, garages, gates), lock, alarm, media, fan, vacuum, mower, valve, scene, sensor, setting or other.';
comment on column house_devices.what is 'More exactly what it is or measures, such as garage, temperature, motion or door.';
comment on column house_devices.state is 'In one word, such as on, closed, locked, heating or playing.';
comment on column house_devices.is_on is 'On, open, unlocked, playing or detected. Null for what is neither on nor off.';
comment on column house_devices.level is '0 to 100: how bright, how far open, how loud.';
comment on column house_devices.value is 'What it measures, in unit. target is what it should reach.';
comment on column house_devices.can is 'The commands that use_devices can give it.';
comment on column house_devices.reachable is 'False if it does not answer. What is in the other columns is then the last that was heard.';
comment on column house_devices.changed_at is 'When it last changed what it does, such as when a door was opened.';
comment on column house_devices.missing_since is 'Set when its plugin does not know it any more. It is removed after two weeks.';
