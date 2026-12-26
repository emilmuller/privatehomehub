-- The mail of one person, as it is at the services they use. Only the hub uses this database, and the AI reads it
-- through its tools. It is not in the person's private database, because restore points are copies of that one, and
-- going back to an earlier state of a mailbox would mean nothing to the service that has it.

create table mailboxes (
    -- The one of the account in the safe.
    id              uuid primary key,
    address         text not null,
    name            text not null default '',
    signature       text not null default '',
    sorts           boolean not null default true,
    added_at        timestamptz not null default now()
);

create table folders (
    id              uuid primary key default uuidv7(),
    mailbox         uuid not null references mailboxes on delete cascade,
    -- What the service calls it. Null until the service has it too.
    path            text,
    name            text not null,
    role            text,
    -- Whether it has everything there is in the mailbox, like the one of Gmail. Whatever is taken out of other folders
    -- stays in this one.
    has_all         boolean not null default false,
    -- What the service said the last time everything was the same here: the numbers of its mails count for as long as
    -- the validity stays, the next number says that something came, and the state that something changed.
    validity        bigint,
    next_uid        bigint,
    state           bigint,
    -- How many mails it has there.
    there           integer not null default 0,
    unique (mailbox, path)
);

create table threads (
    id              uuid primary key default uuidv7(),
    mailbox         uuid not null references mailboxes on delete cascade,
    -- The one of the first mail.
    subject         text not null,
    begun_at        timestamptz not null,
    -- When the newest one came.
    at              timestamptz not null,
    kind            text not null check (kind in ('for_you', 'updates', 'news')),
    kind_by_person  boolean not null default false,
    gist            text,
    to_answer       boolean not null default false,
    to_remember     boolean not null default false,
    -- When the AI looked at it. Null once something new has come.
    sorted_at       timestamptz,
    -- What the mails and copies below say together, so that lists are quick. See `Store::refresh`.
    mails           integer not null default 0,
    unread          boolean not null default false,
    flagged         boolean not null default false,
    has_files       boolean not null default false,
    folders         uuid[] not null default '{}',
    roles           text[] not null default '{}',
    -- Nothing of it is anywhere but in spam and the trash.
    is_gone         boolean not null default false
);
create index on threads (mailbox, at desc);
create index on threads (at desc);
create index on threads using gin (folders);
create index on threads using gin (roles);

create table mails (
    id              uuid primary key default uuidv7(),
    mailbox         uuid not null references mailboxes on delete cascade,
    thread          uuid not null references threads on delete cascade,
    message_id      text not null,
    -- The mails it answers, by their message ids.
    refs            text[] not null default '{}',
    sender          jsonb not null,
    receivers       jsonb not null default '[]',
    copied          jsonb not null default '[]',
    reply_to        jsonb not null default '[]',
    subject         text not null,
    at              timestamptz not null,
    body            text not null,
    quoted          text not null default '',
    files           jsonb not null default '[]',
    has_page        boolean not null default false,
    unsubscribe     jsonb,
    is_mine         boolean not null default false,
    seen            boolean not null,
    flagged         boolean not null,
    -- Everything in it that a search looks at, in simple small letters.
    words           tsvector not null,
    unique (mailbox, message_id)
);
create index on mails (thread, at);
create index on mails using gin (refs);
create index on mails using gin (words);
create index on mails (lower(sender ->> 'address'));

-- Where mails are. The same one can be in several folders.
create table copies (
    id              uuid primary key default uuidv7(),
    folder          uuid not null references folders on delete cascade,
    mail            uuid not null references mails on delete cascade,
    -- Its number there. Null while the service has not said yet which one it got.
    uid             bigint,
    -- What the service said last.
    seen            boolean not null,
    flagged         boolean not null,
    -- When the hub put it there. Without a number, it is a promise that the service has to keep.
    since           timestamptz not null default now(),
    unique (folder, uid)
);
create index on copies (mail);

-- What the service still has to be told, in this order.
create table errands (
    id              bigint generated always as identity primary key,
    mailbox         uuid not null references mailboxes on delete cascade,
    what            jsonb not null,
    raw             bytea,
    tries           integer not null default 0
);
create index on errands (mailbox, id);

-- Everybody who mail came from or went to, to find them while somebody types.
create table acquaintances (
    address         text primary key,
    name            text not null default '',
    written         integer not null default 0,
    heard           integer not null default 0,
    last_at         timestamptz not null
);

-- Into which part of the inbox somebody wants what comes from an address.
create table senders (
    address         text primary key,
    kind            text not null check (kind in ('for_you', 'updates', 'news'))
);

create table drafts (
    id              uuid primary key default uuidv7(),
    mailbox         uuid not null references mailboxes on delete cascade,
    receivers       jsonb not null default '[]',
    copied          jsonb not null default '[]',
    hidden          jsonb not null default '[]',
    subject         text not null default '',
    body            text not null default '',
    -- The mail it answers or passes on.
    answers         uuid references mails on delete set null,
    passes_on       uuid references mails on delete set null,
    state           text not null default 'writing' check (state in ('writing', 'waiting', 'sending', 'failed')),
    until           timestamptz,
    problem         text,
    by_ai           boolean not null default false,
    changed_at      timestamptz not null default now()
);

create table draft_files (
    id              bigint generated always as identity primary key,
    draft           uuid not null references drafts on delete cascade,
    name            text not null,
    mime            text not null,
    content         bytea not null
);
create index on draft_files (draft);

-- The mails that the index of the hub still has to hear of, because they came, went, or are somewhere else now. The
-- triggers write them down, so that nothing that touches a mail has to think of it.
create table to_index (
    mail            uuid primary key
);

create function note_for_index() returns trigger language plpgsql as $$
begin
    insert into to_index select distinct mail from changed on conflict do nothing;
    return null;
end $$;

-- A mail that is read or gets a flag is still where it was.
create function note_moved_for_index() returns trigger language plpgsql as $$
begin
    insert into to_index
        select distinct n.mail from changed n join before b on b.id = n.id where n.folder <> b.folder
        on conflict do nothing;
    return null;
end $$;

create trigger copies_come after insert on copies
    referencing new table as changed for each statement execute function note_for_index();
create trigger copies_go after delete on copies
    referencing old table as changed for each statement execute function note_for_index();
create trigger copies_move after update on copies
    referencing old table as before new table as changed for each statement execute function note_moved_for_index();
