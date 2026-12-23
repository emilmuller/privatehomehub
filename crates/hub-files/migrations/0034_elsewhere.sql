-- What was found out about giving a file to other homes: what to overwrite, so that it does not say where it was taken.
-- Three numbers each, or nothing if nobody can tell.
create table blots (
    blob bytea primary key references blobs on delete cascade,
    blots bigint[]
);

-- Albums that other homes share with this one. Only the lists are here, the photos stay over there. Everything has an id
-- of this hub, so that nothing from elsewhere can pretend to be something from here.
create table albums_elsewhere (
    id uuid primary key default uuidv7(),
    home uuid not null,
    theirs uuid not null,
    name text not null,
    -- Another one whenever something in it is another one.
    version text not null,
    unique (home, theirs)
);
create table items_elsewhere (
    id uuid primary key default uuidv7(),
    album uuid not null references albums_elsewhere on delete cascade,
    theirs uuid not null,
    place int not null,
    about jsonb not null,
    unique (album, theirs)
);
create index on items_elsewhere (album, place);

-- See `0005_live.sql`.
create function tell_elsewhere() returns trigger language plpgsql as $$
begin
    perform pg_notify('files', 'albums');
    return null;
end
$$;
create trigger tell after insert or update or delete on albums_elsewhere for each statement execute function tell_elsewhere();
