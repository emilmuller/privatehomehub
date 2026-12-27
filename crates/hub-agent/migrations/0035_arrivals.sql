-- What comes in from others, such as new mail, and what the AI does about it by itself.

-- Where it comes in, as a topic of the wiki. Such a schedule has no time of its own: it is there for what comes in, and
-- each thing that takes work is one of its times.
alter table schedules add source jsonb;
create unique index on schedules (source) where source is not null;

-- Something from outside is the reason for it, such as a mail, or it is something that such a conversation planned.
alter table schedules add from_outside boolean not null default false;
alter table conversations add from_outside boolean not null default false;

create table arrivals (
    -- What came in, such as one mail.
    id              uuid not null,
    schedule_id     uuid not null references schedules on delete cascade,
    -- What people open to see it, such as the conversation it belongs to.
    thing           jsonb not null,
    sender          text not null,
    title           text not null,
    -- Only until the AI has looked at it. What it is about has the rest.
    text            text not null,
    -- What the hub itself knows about it.
    facts           text[] not null default '{}',
    private         boolean not null,
    groups          uuid[] not null default '{}',
    -- Whoever wrote it may want to trick the person.
    is_doubtful     boolean not null default false,
    -- The person has seen it by themselves.
    is_seen         boolean not null default false,
    -- The hub would have told them about it if there was no AI.
    is_news         boolean not null,
    at              timestamptz not null,
    created_at      timestamptz not null default now(),

    -- Null until the AI has decided.
    outcome         text check (outcome in ('nothing', 'told', 'work')),
    why             text not null default '',
    told            jsonb,
    -- What deciding it has cost.
    dollars         float8 not null default 0,
    -- Which model decided it, and under which id people can read what it was asked.
    model           jsonb,
    request         uuid,
    -- The person was told that it came, because the AI could not be reached or did not get anywhere.
    is_announced    boolean not null default false,
    tries           integer not null default 0,
    try_at          timestamptz not null default now(),
    -- Where the AI worked on it, and since when.
    conversation_id uuid references conversations on delete set null,
    began_at        timestamptz,
    primary key (schedule_id, id)
);
create index on arrivals (try_at) where outcome is null;
create index on arrivals (schedule_id, at desc);
create index on arrivals (conversation_id);

-- What came in that a notification is about.
alter table notifications add about jsonb;
