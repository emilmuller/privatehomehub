-- What another system did automatically before the home moved to this hub, until somebody sets it up here or dismisses it.
create table house_old_automations (
    id         uuid primary key default uuidv7(),
    -- What it had there, so that a second import doesn't bring it twice.
    key        text not null unique,
    name       text not null,
    kind       text not null,
    -- Whether it was turned on there.
    is_on      boolean not null,
    -- In the language of the other system, with what the names in it stand for: [{ name, what }].
    code       text not null,
    means      jsonb not null default '[]',
    added_at   timestamptz not null default now(),
    -- Since when nobody has to do anything about it any more.
    done_at    timestamptz,
    -- The automation that does it here now, wherever that is. When that is deleted, this one waits again.
    automation uuid
);

comment on table house_old_automations is
    'What Home Assistant did automatically before this home moved to the hub. None of it runs here. Those without done_at wait until somebody sets them up, see open_automations.';
