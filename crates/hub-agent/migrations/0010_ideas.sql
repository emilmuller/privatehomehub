-- What the AI looks into by itself, without being asked.
alter table conversations drop constraint conversations_kind_check;
alter table conversations add check (kind in ('chat', 'task', 'helper', 'tidying', 'idea'));

alter table settings
    add initiative text not null default 'now_and_then' check (initiative in ('never', 'now_and_then', 'often')),
    -- When it was last asked whether there is something to do. What happened since then is new.
    add looked_at timestamptz;

create table ideas (
    id              uuid primary key default uuidv7(),
    conversation_id uuid not null references conversations on delete cascade,
    -- Why it began to look into it.
    lead            text not null,
    -- What it suggested. Empty until then, and for good if it was not worth anybody's time.
    title           text not null default '',
    text            text not null default '',
    button          text not null default '',
    -- After this it is no use any more.
    until           timestamptz,
    outcome         text check (outcome in ('nothing', 'wanted', 'not_wanted', 'no_answer')),
    created_at      timestamptz not null default now(),
    ended_at        timestamptz
);
create unique index on ideas (conversation_id);
create index on ideas (created_at);
