-- What mails invite somebody to, or have for their calendar, as the file in them says it (RFC 5546).
create table invitations (
    mail            uuid primary key references mails on delete cascade,
    mailbox         uuid not null references mailboxes on delete cascade,
    -- What every file about the same thing calls it, and which time it is about if it repeats and this is only one of them.
    uid             text not null,
    occurrence      text not null default '',
    method          text not null,
    -- The higher one is the newer one, and after that the later one.
    sequence        int not null,
    stamped_at      timestamptz,
    -- The address of whoever invites them.
    organizer       text,
    file            text not null,
    -- When it is over. Nothing if it goes on for years.
    ends_at         timestamptz,
    -- Whether the hub still has to look at what it changes.
    is_new          boolean not null default true,
    -- Whether somebody waits for an answer, and whether the person has said that they need not have one.
    waits           boolean not null default false,
    is_set_aside    boolean not null default false
);
create index on invitations (mailbox, uid);
create index on invitations (mail) where is_new;
create index on invitations (mail) where waits;

-- What the person said, with the mail whose file is in their calendar because of it.
create table answers (
    mailbox         uuid not null references mailboxes on delete cascade,
    uid             text not null,
    occurrence      text not null default '',
    answer          text not null,
    mail            uuid not null,
    file            text not null,
    sender          text not null,
    -- It is at another time now, so the answer does not count any more.
    asks_again      boolean not null default false,
    at              timestamptz not null default now(),
    primary key (mailbox, uid, occurrence)
);

-- A mail that tells whoever invited them what they say.
alter table drafts add column answer text;

-- Reads those mails again that may have one.
update mails set reading = 0
where at > now() - interval '90 days' and files::text ~* '(text/calendar|application/ics|\.ics"|\.calendar")';
