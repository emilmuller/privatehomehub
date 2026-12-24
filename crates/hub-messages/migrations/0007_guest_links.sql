-- Links with which people without an account join the calls of a chat that is kept here. The link itself is only on the
-- devices in the chat. This is what the hub needs to talk to whoever opens one.
create table guest_links (
    id    uuid primary key,
    chat  uuid not null references chats on delete cascade,
    key   bytea not null check (length(key) = 32),
    -- What guests see before they join. The hub cannot open it.
    card  bytea not null,
    -- Where the hub and the guests meet.
    relay text not null,
    at    timestamptz not null default now()
);
create index on guest_links (chat);

-- When a link works. A meeting that repeats has several of these, and a link that was revoked has none.
create table guest_link_times (
    link   uuid not null references guest_links on delete cascade,
    opens  timestamptz not null,
    closes timestamptz not null check (closes > opens),
    primary key (link, opens)
);
