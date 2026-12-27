-- Long documents that are read from the first page to the last for a wiki, a part at a time.
create table documents (
    file        uuid primary key,
    title       text not null,
    -- Only this person can see it, and not the others who see their wiki.
    private     boolean not null,
    -- What was read, because somebody can bring in another version.
    content     bytea not null,
    -- Whether it is worth reading. Empty until somebody has decided that.
    is_wanted   boolean,
    -- How many of its parts there are, and how many were read.
    parts       integer not null,
    read        integer not null default 0,
    began_at    timestamptz not null default now(),
    ended_at    timestamptz
);

-- What stands in them that belongs in the wiki, perhaps. Whoever looks after the wiki decides that.
create table document_notes (
    id          bigint generated always as identity primary key,
    file        uuid not null references documents on delete cascade,
    page        integer not null,
    -- The thing that it is about, in words.
    about       text not null,
    text        text not null,
    -- The words that say so.
    quote       text not null,
    -- Somebody has put it on a page, or decided against it.
    worked_in   boolean not null default false
);
create index on document_notes (file) where not worked_in;

-- Which of them a keeper was given.
alter table tidying add notes bigint[] not null default '{}';

-- Somebody has looked whether it is a document that is too long for the keeper.
alter table happenings add looked_into boolean not null default false;
