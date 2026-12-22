-- The harness's own books about one account. Only the harness uses this database. The AI reads it through tools.

create table conversations (
    id              uuid primary key default uuidv7(),
    kind            text not null default 'chat' check (kind in ('chat', 'task', 'helper')),
    parent_id       uuid references conversations on delete cascade,
    title           text not null default '',
    title_by_person boolean not null default false,
    model           text,
    computer        json,
    state           text not null default 'idle' check (state in ('idle', 'working', 'waiting', 'failed')),
    problem         text,
    -- The newest entry. Its parents are the conversation, everything else is an earlier version of it.
    head_id         uuid,
    -- Whether something private was read in here. Nothing gets out again without a person's permission.
    private         boolean not null default false,
    archived        boolean not null default false,
    created_at      timestamptz not null default now(),
    updated_at      timestamptz not null default now()
);
create index on conversations (updated_at);
create index on conversations (parent_id);

create table entries (
    id              uuid primary key default uuidv7(),
    conversation_id uuid not null references conversations on delete cascade,
    parent_id       uuid,
    kind            text not null,
    -- Not jsonb, which would change the order of keys. Providers recognise a conversation by its exact text.
    body            json not null,
    -- What search looks at.
    text            text not null default '',
    search          tsvector generated always as (to_tsvector('simple', left(text, 200000))) stored,
    created_at      timestamptz not null default now()
);
create index on entries (conversation_id, id);
create index on entries using gin (search);

-- A piece of work that ends with an answer, a question to somebody, or a problem.
create table runs (
    id              uuid primary key default uuidv7(),
    conversation_id uuid not null references conversations on delete cascade,
    origin          text not null check (origin in ('person', 'schedule')),
    state           text not null default 'working' check (state in ('working', 'waiting', 'done', 'failed', 'stopped')),
    stop            boolean not null default false,
    steps           integer not null default 0,
    failures        integer not null default 0,
    retry_at        timestamptz,
    tokens          bigint not null default 0,
    started_at      timestamptz not null default now(),
    ended_at        timestamptz
);
create unique index on runs (conversation_id) where state in ('working', 'waiting');
create index on runs (started_at) where origin <> 'person';

-- The tool calls of the last answer. Kept until all of them are done, then their results become entries.
create table calls (
    id              uuid primary key default uuidv7(),
    conversation_id uuid not null references conversations on delete cascade,
    position        integer not null,
    call_id         text not null,
    name            text not null,
    input           json not null,
    state           text not null default 'new' check (state in ('new', 'started', 'waiting', 'done')),
    waits_for       json,
    answer          json,
    output          text,
    failed          boolean not null default false,
    created_at      timestamptz not null default now()
);
create index on calls (conversation_id, position);

-- What the AI has not seen yet.
create table inbox (
    id              uuid primary key default uuidv7(),
    conversation_id uuid not null references conversations on delete cascade,
    origin          text not null check (origin in ('person', 'schedule')),
    notice          boolean not null default false,
    content         json not null,
    later           boolean not null default false,
    replaces        uuid,
    schedule_id     uuid,
    private         boolean not null default false,
    created_at      timestamptz not null default now()
);
create index on inbox (conversation_id, id);

create table schedules (
    id              uuid primary key default uuidv7(),
    conversation_id uuid not null references conversations on delete cascade,
    title           text not null,
    instructions    text not null,
    rule            json not null,
    watches         json,
    -- What the watched thing looked like last time.
    seen            text,
    time_zone       text not null,
    private         boolean not null default false,
    enabled         boolean not null default true,
    next_at         timestamptz,
    last_at         timestamptz,
    failures        integer not null default 0,
    problem         text,
    created_at      timestamptz not null default now()
);
create index on schedules (next_at) where enabled;

create table notifications (
    id              uuid primary key default uuidv7(),
    conversation_id uuid references conversations on delete set null,
    title           text not null,
    text            text not null default '',
    urgent          boolean not null default false,
    read_at         timestamptz,
    created_at      timestamptz not null default now()
);

create table memories (
    id              uuid primary key default uuidv7(),
    text            text not null,
    private         boolean not null default false,
    search          tsvector generated always as (to_tsvector('simple', left(text, 200000))) stored,
    created_at      timestamptz not null default now()
);
create index on memories using gin (search);

-- What the person allowed, in one conversation or for good.
create table permissions (
    key             text not null,
    conversation_id uuid references conversations on delete cascade,
    created_at      timestamptz not null default now(),
    unique nulls not distinct (key, conversation_id)
);

-- Texts as numbers, to find what means the same in other words. The signs alone find candidates quickly, the full
-- vector puts them in order.
create table vectors (
    entry_id        uuid references entries on delete cascade,
    memory_id       uuid references memories on delete cascade,
    position        integer not null default 0,
    model           text not null,
    text            text not null,
    signs           bit varying not null,
    vector          real[] not null,
    check (num_nonnulls(entry_id, memory_id) = 1),
    unique nulls not distinct (entry_id, memory_id, position, model)
);
create index on vectors (memory_id);

create table settings (
    one             boolean primary key default true check (one),
    time_zone       text not null default 'UTC',
    -- When the person was last told that the AI has used up its tokens for the day.
    limit_told_at   timestamptz
);
insert into settings default values;

-- What the AI has learned for this person only. The same shape as the shared skills in the home database, but in
-- here, because the AI must not be able to say by itself that something private no longer is.
create table skills (
    id              uuid primary key default uuidv7(),
    name            text not null,
    about           text not null,
    instructions    text not null,
    always          boolean not null default false,
    removed         boolean not null default false,
    private         boolean not null default false,
    created_at      timestamptz not null default now()
);
create index on skills (name, id desc);
