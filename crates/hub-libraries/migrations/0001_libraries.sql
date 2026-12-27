-- Libraries that were put together for programs. Nothing in here ever changes: the id says what is in the files.
create table bundles (
    id          text primary key,
    made_at     timestamptz not null default now()
);

create table files (
    bundle      text not null references bundles on delete cascade,
    name        text not null,
    content     bytea not null,
    primary key (bundle, name)
);

-- Which one a program gets, by everything that it imports.
create table uses (
    wanted      text primary key,
    bundle      text not null references bundles on delete cascade,
    -- Which file is for which import, and the versions, as `About` in lib.rs.
    about       jsonb not null,
    made_at     timestamptz not null default now()
);
