-- Chats. Everything people say is sealed by their devices, so this database holds no secrets of theirs. It does show
-- who is in a chat with whom, and when somebody writes.

-- The public keys of everybody who can be written to. Accounts are in the vault.
create table identities (
    account uuid primary key,
    signing bytea not null,
    sealing bytea not null,
    -- The AI of the home, which has no account.
    is_ai   boolean not null default false,
    since   timestamptz not null default now()
);
create unique index on identities (is_ai) where is_ai;

create table chats (
    id         uuid primary key,
    epoch      bigint not null default 0,
    -- The number of the newest letter.
    last       bigint not null default 0,
    -- The way in for devices that are not in the chat yet. Belongs to the current epoch.
    door       bytea not null,
    created_at timestamptz not null default now()
);

create table members (
    chat     uuid not null references chats on delete cascade,
    account  uuid not null,
    -- Opens the door, and only for this member.
    door_key bytea not null,
    read     bigint not null default 0,
    primary key (chat, account)
);
create index on members (account);

-- Devices in the group of a chat. Some may be signed out by now.
create table devices (
    chat    uuid not null,
    device  uuid not null,
    account uuid not null,
    primary key (chat, device),
    foreign key (chat, account) references members on delete cascade
);

create table letters (
    chat   uuid not null references chats on delete cascade,
    number bigint not null,
    id     uuid not null,
    kind   text not null check (kind in ('message', 'change')),
    device uuid not null,
    at     timestamptz not null default now(),
    data   bytea not null,
    primary key (chat, number),
    unique (chat, id)
);
create index on letters (at);

-- What each person has said and heard, sealed so that only their own devices can open it.
create table archive (
    running bigint generated always as identity primary key,
    account uuid not null,
    chat    uuid not null,
    letter  uuid not null,
    number  bigint not null,
    at      timestamptz not null,
    data    bytea not null,
    -- For a copy from somebody else, sent while this person had no device in the chat.
    key     bytea,
    -- Which device put it here. That one does not need it back.
    device  uuid not null,
    unique (account, chat, letter)
);
create index on archive (account, running);
create index on archive (chat, letter);
