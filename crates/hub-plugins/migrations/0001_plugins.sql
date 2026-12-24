-- Plugins that are in use. Only the server reads this: a program decides what the hub talks to, so it must not lie where
-- the AI could change it without anybody saying yes. Its secrets are in the safe.
create table plugins (
    id       uuid primary key,
    -- One that comes with the hub, whose program is part of it. Null for one that was built here.
    built_in text,
    -- What was entered, without secrets.
    given    jsonb not null default '{}',
    -- What it is connected to, in its own words. Null until somebody has entered what it takes.
    account  text,
    ready    boolean not null default false,
    paused   boolean not null default false,
    added_by uuid not null,
    added_at timestamptz not null default now()
);

-- The programs of those that were built here. The newest one counts.
create table programs (
    id         uuid primary key default uuidv7(),
    plugin     uuid not null references plugins on delete cascade,
    code       text not null,
    why        text not null,
    created_at timestamptz not null default now()
);
create index on programs (plugin, id desc);
