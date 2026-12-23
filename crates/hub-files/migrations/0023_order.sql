-- What the hub does on its own to keep photos in order. It notes everything, so that people can see it and take it back.
-- What a person did once, the hub never changes again.

create table deeds (
    id        uuid primary key default uuidv7(),
    audience  uuid not null references audiences on delete cascade,
    -- album: made one. screenshots, papers: set them apart. alike: put nearly equal ones behind the best.
    what      text not null check (what in ('album', 'screenshots', 'papers', 'alike')),
    items     uuid[] not null,
    -- For those that are alike, the best one of each.
    bests     uuid[] not null default '{}',
    album     uuid references albums on delete set null,
    -- What the album was called.
    name      text,
    at        timestamptz not null default now(),
    undone_at timestamptz
);
create index on deeds (audience, at desc);
create trigger tell after insert or update or delete on deeds for each row execute function tell_audience('order');

-- Audiences that want to do it all themselves.
create table unordered (
    audience uuid primary key references audiences on delete cascade
);

-- Trips and parties. Photos of them may still arrive years later.
create table occasions (
    id       uuid primary key default uuidv7(),
    audience uuid not null references audiences on delete cascade,
    began    timestamptz not null,
    ended    timestamptz not null,
    -- Null if somebody deleted it. Then it is not made again.
    album    uuid references albums on delete set null
);
create index on occasions (audience, began);

-- The hub gave it its name, and may find a better one.
alter table albums add column named_by_hub boolean not null default false;
-- What somebody took out of an album.
create table not_in_albums (
    album uuid not null references albums on delete cascade,
    item  uuid not null references items on delete cascade,
    primary key (album, item)
);

-- Set apart from the photos.
alter table items add column sort text check (sort in ('screenshot', 'paper'));
alter table items add column sorted_by_hand boolean not null default false;
-- The best of several nearly equal photos. It has its own id here.
alter table items add column stack uuid references items on delete set null;
alter table items add column stacked_by_hand boolean not null default false;
-- Which model has compared it with the others.
alter table items add column ordered_with text;
create index on items (stack) where stack is not null;
create index on items (audience, sort) where sort is not null;

-- The best one is never in the trash as long as another one is not: the next takes its place, and whoever comes back
-- first leads those that are still gone. One alone also stays the best of its own, so that the others find back to it.
create function pass_on_stack() returns trigger language plpgsql as $$
declare
    best uuid;
begin
    if new.audience <> old.audience then
        update items set stack = null where id = old.id;
    end if;
    select i.id into best from items i left join looks l on l.source = i.blob
    where i.stack = old.stack and i.trashed_at is null
    order by i.id = old.stack desc, l.sharp desc nulls last, i.id limit 1;
    if best is null then
        return null;
    end if;
    update items set stack = best where stack = old.stack and best <> old.stack;
    -- It says how many there are behind it.
    update items set changed = pg_current_xact_id() where id = best and changed <> pg_current_xact_id();
    return null;
end $$;
create trigger pass_on_stack after update of trashed_at, audience on items for each row
    when (old.stack is not null
          and (new.trashed_at is distinct from old.trashed_at or new.audience <> old.audience))
    execute function pass_on_stack();

drop trigger note_change on items;
create trigger note_change before update on items for each row
    when ((old.audience, old.parent, old.kind, old.name, old.blob, old.taken_at, old.trashed_at, old.out_of_photos,
           old.motion, old.sort, old.stack)
        is distinct from
        (new.audience, new.parent, new.kind, new.name, new.blob, new.taken_at, new.trashed_at, new.out_of_photos,
         new.motion, new.sort, new.stack))
    execute function note_change();
