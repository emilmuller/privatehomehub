-- Every wiki has a database of its own: one for the family, one for each account, and one for each chat that the AI is
-- in. Only the hub itself reads it. The AI gets what `hub-wiki` lets through.

-- Where something is known from. A source is added and taken away, and never changed.
create table sources (
    id             uuid primary key,
    -- `memo` for what was kept from a talk, `hand` for what somebody wrote into the wiki themselves, `web` for a page on
    -- the web, and else whatever kind of thing it is in the hub.
    kind           text not null,
    -- What the search of the hub calls it, for whatever another part of the hub keeps.
    part           text,
    thing          uuid,
    address        text,
    title          text not null default '',
    -- As it was then. Nothing for what another part of the hub keeps, and for what somebody wrote themselves, because that
    -- is what the lines say.
    text           text not null default '',
    -- For a memo, the very words that it was made from.
    quote          text not null default '',
    said_by        uuid,
    said_by_name   text not null default '',
    said_at        timestamptz,
    -- The chat between people or the conversation with the AI, and the message in it.
    talk           uuid,
    message        uuid,
    is_chat        boolean not null default false,
    -- Only for conversations that are private.
    private        boolean not null default false,
    -- Somebody who does not live here says so.
    outside        boolean not null default false,
    added_at       timestamptz not null default now(),
    -- When the keeper last looked at whether a page needs it.
    worked_in_at   timestamptz,
    -- Whoever keeps it did not have it any more, or not for everybody who reads this wiki, the last time somebody asked.
    missed_since   timestamptz
);
create unique index on sources (part, thing) where part is not null;
create index on sources (added_at) where worked_in_at is null;

create table pages (
    id        uuid primary key,
    -- Such as `House/Kitchen`. Folders are there as long as something is in them.
    folder    text not null default '',
    name      text not null,
    -- The name in small letters. Not every database can do that with letters such as Ø.
    known_as  text not null,
    -- What it was known as before, because others may still link to that.
    former    text[] not null default '{}',
    -- The AI has it in mind in every conversation.
    always    boolean not null default false,
    -- Counts the edits.
    version   integer not null default 0,
    made_at   timestamptz not null default now(),
    gone_at   timestamptz
);
create unique index on pages (known_as) where gone_at is null;

-- One row for each line that a page ever had. A line that is changed is another line, so nothing here is written over, and
-- any version of a page is the lines that were there then.
create table lines (
    id           uuid primary key,
    page         uuid not null references pages on delete cascade,
    -- What it is called on its page. No other line ever gets the same number.
    number       integer not null,
    -- Lines are in the order of this text, which leaves room for another one between any two.
    place        text collate "C" not null,
    -- Says in one sentence what the page is about, and stands above it.
    about        boolean not null default false,
    text         text not null,
    -- There is an empty line before it.
    gap          boolean not null default false,
    -- Nobody for what the keeper wrote.
    by_person    uuid,
    by_name      text not null default '',
    private      boolean not null default false,
    made_in      integer not null,
    -- Whoever began first can be the last one to get the page, and the times are in the order of the versions.
    made_at      timestamptz not null default clock_timestamp(),
    gone_in      integer,
    -- The line that it took the place of.
    instead_of   uuid,
    -- The line that says something else. Somebody has to say which one is right.
    against      uuid,
    -- When this has to be looked at again, because it will not be true for ever.
    check_on     date,
    unique (page, number)
);
create index on lines (page, place);
create index on lines (check_on) where check_on is not null and gone_in is null;

create table line_sources (
    line    uuid not null references lines on delete cascade,
    source  uuid not null references sources,
    -- The words that say so.
    quote   text not null default '',
    -- What the source was like when the line was written, to notice when it says something else.
    version bigint,
    nth     smallint not null,
    primary key (line, source)
);
create index on line_sources (source);

create table edits (
    page       uuid not null references pages on delete cascade,
    version    integer not null,
    folder     text not null,
    name       text not null,
    always     boolean not null,
    by_person  uuid,
    by_name    text not null default '',
    why        text not null default '',
    private    boolean not null default false,
    at         timestamptz not null default clock_timestamp(),
    primary key (page, version)
);
create index on edits (at desc);

-- What the reason for an edit may tell about.
create table edit_sources (
    page     uuid not null,
    version  integer not null,
    source   uuid not null references sources on delete cascade,
    primary key (page, version, source),
    foreign key (page, version) references edits on delete cascade
);
create index on edit_sources (source);

-- What nobody knows yet, and what would answer it.
create table questions (
    id           uuid primary key,
    question     text not null,
    asked_by     uuid,
    page         uuid references pages on delete set null,
    -- What made it come up. The question goes with it.
    source       uuid references sources on delete cascade,
    private      boolean not null default false,
    asked_at     timestamptz not null default now(),
    answer       text,
    settled_at   timestamptz
);

-- About the wiki itself. There is one row.
create table this_wiki (
    only_one    boolean primary key default true check (only_one),
    -- Whoever it belongs to may know what the family knows. That is not so for a chat with a guest in it.
    sees_home   boolean not null default true,
    -- Whoever puts it in order right now.
    keeper      uuid,
    until       timestamptz,
    -- When that was done the last time.
    tidied_at   timestamptz
);
insert into this_wiki default values;

-- In which wikis a memo is, to find it again when it has to go. Only the wiki of the family has rows here.
create table kept (
    memo     uuid not null,
    talk     uuid,
    message  uuid,
    -- The account or the chat. Nobody for the family.
    whose    uuid,
    unique nulls not distinct (memo, whose)
);
create index on kept (talk);
create index on kept (message);
