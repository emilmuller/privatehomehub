-- Every change is a new row, so an earlier version can always be brought back. The newest row of a name counts.
create table if not exists skills (
    id           uuid primary key default uuidv7(),
    name         text not null,
    about        text not null,
    instructions text not null,
    -- Whether the AI always has it in mind instead of looking it up.
    always       boolean not null default false,
    removed      boolean not null default false,
    created_at   timestamptz not null default now()
);
create index if not exists skills_name_idx on skills (name, id desc);

comment on table skills is
    'What the AI has learned to do and how it wants to behave, for everyone who uses this database. Use the tools for skills to change it, they keep earlier versions.';
