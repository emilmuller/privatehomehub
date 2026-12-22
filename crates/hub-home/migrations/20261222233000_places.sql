-- The AI may have made a table with this name, so every column is added on its own.
create table if not exists places (
    id uuid primary key references entities on delete cascade
);
alter table places add column if not exists address text not null default '';
alter table places add column if not exists latitude double precision;
alter table places add column if not exists longitude double precision;
alter table places add column if not exists country text;
alter table places add column if not exists is_home boolean not null default false;
create unique index if not exists places_home_idx on places (is_home) where is_home;

comment on table places is
    'Where things are: the home itself, and any place worth remembering, such as a school or a cabin. The name is in entities.';
comment on column places.address is 'On one line, the way people write it there.';
comment on column places.country is 'Two capital letters, ISO 3166-1.';
comment on column places.is_home is 'Whether the family lives there. At most one place is the home. The hub reads it.';
