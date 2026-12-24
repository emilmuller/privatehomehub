-- People of other homes can talk about photos too. See the crate `hub-talk` for what this means.
alter table comments
    add column home bytea,
    add column home_name text,
    add column homes uuid[] not null default '{}',
    add column arrived_at timestamptz not null default now();
create index on comments (arrived_at);
alter table hearts
    add column home bytea,
    add column home_name text,
    add column homes uuid[] not null default '{}',
    drop constraint hearts_pkey;
create unique index hearts_once on hearts (item, home, person) nulls not distinct;

-- Photos that belong together because of something that is not an album, such as a post. Whatever that is has the same
-- id, and its feature decides who sees it. The photos are always those of the household.
create table sets (
    id   uuid primary key,
    -- What the feature is called in the list of what other homes may see.
    area text not null
);
create table set_items (
    set_id uuid not null references sets on delete cascade,
    item   uuid not null references items on delete cascade,
    place  integer not null,
    primary key (set_id, item)
);
create index on set_items (item);
create trigger tell after insert or update or delete on set_items for each row execute function tell_item('sets');

-- The same from other homes.
alter table albums_elsewhere
    add column area text not null default 'photos',
    drop constraint albums_elsewhere_home_theirs_key;
alter table albums_elsewhere alter column area drop default;
create unique index albums_elsewhere_once on albums_elsewhere (home, area, theirs);
create index on items_elsewhere (theirs);
