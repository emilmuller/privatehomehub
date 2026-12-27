create table if not exists place_uses (
    place uuid primary key,
    clock boolean not null default false,
    weather boolean not null default false,
    time_zone text
);

comment on table place_uses is
    'Where the person whose database this is wants to see a saved place besides the map. The place can be in any database that they see, such as one that everyone at home shares. The hub reads it.';
comment on column place_uses.place is 'places.id, in this database or another one.';
comment on column place_uses.clock is
    'Whether its time and daylight are next to the hours in their calendar, such as for where their family lives. Four places fit there.';
comment on column place_uses.weather is 'Whether it is in the list of the Weather app.';
comment on column place_uses.time_zone is 'Such as Asia/Kolkata. If it is empty, the hub fills it in from the coordinates.';
