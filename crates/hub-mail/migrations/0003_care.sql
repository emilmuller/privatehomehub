-- What people and the assistant do with mail besides reading it: put it off, silence it, give it labels, and say once what
-- should happen with everything like it.

-- The same label can be on conversations of all mailboxes. Where a service lets a mail be in several folders, as Gmail does,
-- the label is a folder there. Elsewhere only the hub knows it.
create table labels (
    id              uuid primary key default uuidv7(),
    name            text not null,
    color           text not null,
    -- It is only here because a service has it, and goes with the last folder of it.
    by_service      boolean not null default false,
    added_at        timestamptz not null default now()
);
create unique index on labels (lower(name));
alter table folders add column label uuid references labels on delete set null;
create table thread_labels (
    thread          uuid not null references threads on delete cascade,
    label           uuid not null references labels on delete cascade,
    primary key (thread, label)
);
create index on thread_labels (label);

alter table threads
    -- Both kinds together. See `refresh`.
    add column labels uuid[] not null default '{}',
    -- Out of the inbox until then, or until somebody writes in it.
    add column snoozed_until timestamptz,
    -- When it came back from there. It is in the inbox since then, whatever folder it is in.
    add column back_at timestamptz,
    -- What comes in it goes past the inbox.
    add column muted boolean not null default false,
    -- The rule that last did something with it.
    add column rule uuid;
alter table threads
    -- Where it stands in a list.
    add column shown_at timestamptz not null generated always as (greatest(at, back_at)) stored;
drop index threads_mailbox_at_idx;
drop index threads_at_idx;
create index on threads (mailbox, shown_at desc, id desc);
create index on threads (shown_at desc, id desc);
create index on threads using gin (labels);
create index on threads (snoozed_until) where snoozed_until is not null;
create index on threads (back_at) where back_at is not null;

-- What to do with mail that comes in, in this order.
create table rules (
    id              uuid primary key default uuidv7(),
    -- For all of them if there is none.
    mailbox         uuid references mailboxes on delete cascade,
    -- What has to be true, and what happens then. See `Rule` in the protocol.
    fits            jsonb not null,
    changes         jsonb not null,
    is_on           boolean not null default true,
    -- The instruction that the assistant made it for.
    task            uuid,
    by_ai           boolean not null default false,
    times           integer not null default 0,
    last_at         timestamptz,
    made_at         timestamptz not null default now()
);

-- Came in and still has to go through the rules.
alter table mails add column is_fresh boolean not null default false;
-- A program sent it, or it went to many people. Nobody wants an automatic reply to that.
alter table mails add column is_automatic boolean not null default true;
create index on mails (at) where is_fresh;
-- Rules in plain words that the sorting model still has to judge for a conversation.
create table to_judge (
    thread          uuid not null references threads on delete cascade,
    rule            uuid not null references rules on delete cascade,
    primary key (thread, rule)
);

-- Whoever was told to stop.
create table unsubscribed (
    address         text primary key,
    at              timestamptz not null default now()
);

create table templates (
    id              uuid primary key default uuidv7(),
    name            text not null,
    subject         text not null default '',
    body            text not null,
    changed_at      timestamptz not null default now()
);

-- What everybody who writes gets as an answer while somebody is away. See `Away` in the protocol.
alter table mailboxes add column away jsonb;
create table told_away (
    mailbox         uuid not null references mailboxes on delete cascade,
    address         text not null,
    at              timestamptz not null default now(),
    primary key (mailbox, address)
);

-- When a conversation comes back if nobody has answered what goes out.
alter table drafts add column remind_at timestamptz;
