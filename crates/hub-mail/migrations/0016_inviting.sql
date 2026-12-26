-- The events to which somebody invites others by mail, and what their guests know about each.
create table hosted (
    event           uuid primary key,
    -- Where the invitations come from, and where the answers go.
    mailbox         uuid not null references mailboxes on delete cascade,
    -- What every file about it calls it, and which time it is about if the guests are only invited to one of several.
    uid             text not null default '',
    occurrence      text not null default '',
    -- Goes up with everything new that the guests hear of.
    sequence        int not null default 0,
    -- Which one moved it last. What somebody has answered to an earlier one does not count any more.
    moved_in        int not null default 0,
    -- How the event was in the last mail about it. Nothing before the first one.
    says            jsonb,
    -- When it is over, going by that. Nothing if it goes on for years.
    ends_at         timestamptz,
    -- Where they can join on the internet.
    link            text
);
create index on hosted (uid);

create table hosted_guests (
    event           uuid not null references hosted on delete cascade,
    contact         uuid not null,
    address         text not null,
    name            text not null,
    -- How the event is, as far as they know.
    says            jsonb not null,
    answer          text,
    words           text not null default '',
    answered_at     timestamptz,
    primary key (event, contact)
);

-- What somebody says to an invitation, in a mail.
create table guest_answers (
    mail            uuid primary key references mails on delete cascade,
    mailbox         uuid not null references mailboxes on delete cascade,
    uid             text not null,
    occurrence      text not null default '',
    file            text not null,
    -- Whether the hub still has to look at it.
    is_new          boolean not null default true
);
create index on guest_answers (mail) where is_new;

-- A mail that tells the guests of an event something about it, and what.
alter table drafts add column tells uuid, add column news text;
