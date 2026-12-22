-- Skills became pages, which can also hold knowledge and link to each other.
drop table if exists skills;

-- Every change is a new row, so an earlier version can always be brought back. The newest row of a name counts.
create table if not exists pages (
    id           uuid primary key default uuidv7(),
    name         text not null,
    about        text not null,
    text         text not null,
    -- knowledge: what is known. skill: how the AI does something.
    kind         text not null default 'knowledge' check (kind in ('knowledge', 'skill')),
    -- Whether the AI always has it in mind instead of looking it up.
    always       boolean not null default false,
    -- What was changed and where it comes from.
    why          text not null default '',
    removed      boolean not null default false,
    created_at   timestamptz not null default now()
);
create index if not exists pages_name_idx on pages (name, id desc);

comment on table pages is
    'What the AI knows and has learned to do, for everyone who uses this database. Use the tools for pages to change it, they keep earlier versions.';
