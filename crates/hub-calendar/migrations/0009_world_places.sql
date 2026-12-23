create table if not exists world_places (
    id uuid primary key default gen_random_uuid(),
    name text not null,
    address text not null default '',
    latitude double precision not null,
    longitude double precision not null,
    country text,
    time_zone text,
    added_at timestamptz not null default now()
);

comment on table world_places is
    'Places elsewhere whose time and daylight this person wants to see next to the hours in their calendar, such as where their family lives.';
comment on column world_places.name is 'Short, such as Jaipur.';
comment on column world_places.time_zone is 'Such as Asia/Kolkata. If it is empty, the hub fills it in from the coordinates.';
