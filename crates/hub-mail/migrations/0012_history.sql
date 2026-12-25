-- What happened to conversations, by whom and why. See `Deed` in the protocol. It goes with the conversation.
create table deeds (
    id              bigint generated always as identity primary key,
    thread          uuid not null references threads on delete cascade,
    entry           jsonb not null
);
create index on deeds (thread, id);

-- Whether the assistant sent it, because then the history says so.
alter table drafts add column sent_by_assistant boolean not null default false;
