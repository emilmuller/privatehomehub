-- A task can be given in somebody's own words. Every time it works, it does so in a conversation of its own, so that a
-- question that waits holds up nothing else, and nothing from one time gets into another.
alter table schedules
    -- What the person wrote, exactly as they wrote it. The AI never changes it.
    add words text not null default '',
    -- The kinds of things that it is about, such as mail.
    add about text[] not null default '{}',
    -- False until the AI has worked out when it has to do what.
    add is_ready boolean not null default true,
    -- Whether its conversation is only there for it. Every time it works is a conversation below that one then.
    add own boolean not null default false,
    -- Who does the work, if that is not the one that does everything else.
    add model text,
    -- When somebody last turned it on. It is paused when it works too often after that.
    add on_since timestamptz not null default now();
update schedules s set own = true, model = c.model from conversations c
where c.id = s.conversation_id and c.kind = 'task' and not coalesce(s.watches::jsonb ? 'answer', false);

alter table conversations
    -- The task that this is one time of.
    add schedule_id uuid references schedules on delete set null,
    -- What came of it, in a sentence. Null while it works, and empty if there was nothing to do.
    add summary text,
    -- Every change it made, in words.
    add did text[] not null default '{}',
    add undone boolean not null default false;
create index on conversations (schedule_id, created_at) where schedule_id is not null;

-- What a task has made or changed itself. It does not wake up because of that.
create table touched (
    conversation_id uuid not null references conversations on delete cascade,
    thing           uuid not null,
    primary key (conversation_id, thing)
);

-- Whether it is something new, instead of a change to something that was there.
alter table happenings add is_new boolean not null default false;
