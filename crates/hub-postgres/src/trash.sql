-- What somebody deleted, see trash.rs of the crate hub-postgres.
create table if not exists trash (
    -- That of the thing itself.
    id           uuid primary key,
    deed         uuid not null,
    person       uuid not null,
    by_assistant boolean not null,
    -- The table that it was in. Null for something that was never in this database.
    place        text,
    kind         text not null,
    name         text not null,
    -- What the feature has to know for restoring it.
    about        json not null default 'null',
    at           timestamptz not null default now(),
    restored_at  timestamptz,
    restored_by  uuid
);
-- Who else sees that it was deleted: a group, or everyone at home if it is all zeros. Null for nobody else.
alter table trash add column if not exists seen_by uuid;
create index if not exists trash_at on trash (at);
create index if not exists trash_deed on trash (deed);
create index if not exists trash_person on trash (person);
create index if not exists trash_seen_by on trash (seen_by) where seen_by is not null;

-- Its row, and those that went with it.
create table if not exists trash_rows (
    thing  uuid not null references trash on delete cascade,
    number bigint generated always as identity,
    place  text not null,
    -- Where the row was in its table. Only means something while it is being deleted.
    spot   text not null,
    -- Not jsonb, which would change the order of keys and could not hold every text.
    row    json not null,
    primary key (thing, place, spot)
);

-- Those that stayed and referred to it, with only their key and that reference.
create table if not exists trash_ties (
    thing uuid not null references trash on delete cascade,
    place text not null,
    row   json not null
);
create index if not exists trash_ties_thing on trash_ties (thing);
