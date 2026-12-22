-- What the AI wrote down for itself about this person and their world. The same shape as the shared pages in the home
-- database, but in here, because the AI must not be able to say by itself that something private no longer is.
drop table skills;

create table pages (
    id              uuid primary key default uuidv7(),
    name            text not null,
    about           text not null,
    text            text not null,
    kind            text not null default 'knowledge' check (kind in ('knowledge', 'skill')),
    always          boolean not null default false,
    why             text not null default '',
    removed         boolean not null default false,
    -- Written by somebody who knew something private. Such a page exists beside an open one of the same name, so that
    -- a private addition never hides what every conversation may know.
    private         boolean not null default false,
    created_at      timestamptz not null default now()
);
create index on pages (name, private, id desc);

-- No reference, because shared pages live in the home database.
alter table vectors add column page_id uuid;
alter table vectors drop constraint vectors_check;
alter table vectors add check (num_nonnulls(entry_id, memory_id, page_id) = 1);
create unique index on vectors (page_id, position, model) where page_id is not null;
alter table vectors drop constraint vectors_entry_id_memory_id_position_model_key;
create unique index on vectors (entry_id, position, model) where entry_id is not null;
create unique index on vectors (memory_id, position, model) where memory_id is not null;

-- Now and then the AI puts what it learned in order. Everything up to this entry has found its place.
alter table conversations drop constraint conversations_kind_check;
alter table conversations add check (kind in ('chat', 'task', 'helper', 'tidying'));
alter table settings add column tidied_entry uuid;
alter table settings add column tidied_at timestamptz;
