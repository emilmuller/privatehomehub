-- Chats that people brought along from other apps. Their own device seals them, so all the hub sees is how many there
-- are and how long they are. They belong to one person and have no members.
create table old_chats (
    id      uuid primary key,
    account uuid not null,
    -- What it is and which pages it has, sealed. Null while the first page is on its way.
    cover   bytea,
    version bigint not null default 0
);
create index on old_chats (account);

create table old_pages (
    chat uuid not null references old_chats on delete cascade,
    id   uuid not null,
    data bytea not null,
    primary key (chat, id)
);
