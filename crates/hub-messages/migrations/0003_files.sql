-- Files that people sent each other. They are sealed twice: by the device that sent them, with a key that only the chat
-- knows, and once more by the hub's own storage.
create table files (
    id      uuid primary key,
    chat    uuid not null,
    -- Who sent it and may take it back.
    account uuid not null,
    -- Where the storage keeps it.
    blob    bytea not null,
    size    bigint not null,
    at      timestamptz not null default now()
);
create index on files (chat);
create index on files (blob);
