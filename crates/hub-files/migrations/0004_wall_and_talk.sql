-- A few bytes that look like the picture, very blurred. Apps show it until the preview has arrived.
alter table previews add column glimpse bytea;
-- What there is so far gets one by being made again.
insert into preview_jobs (blob) select distinct source from previews on conflict (blob) do update set tries = 0;
delete from previews;

-- What people say about a file.
create table comments (
    id        uuid primary key default uuidv7(),
    item      uuid not null references items on delete cascade,
    -- An entity in the home database. The name is what they were called when they wrote it.
    person    uuid not null,
    name      text not null,
    text      text not null check (length(text) between 1 and 2000),
    at        timestamptz not null default now()
);
create index on comments (item, at);

create table hearts (
    item   uuid not null references items on delete cascade,
    person uuid not null,
    name   text not null,
    at     timestamptz not null default now(),
    primary key (item, person)
);
