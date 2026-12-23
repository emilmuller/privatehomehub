-- People of other homes can be in a chat, too. An account alone does not say who somebody is any more, so everything is
-- kept by home and account. The home is the key of its hub.
--
-- One hub keeps each chat and gives its letters their order. The hubs of the others have a copy of what they need, so
-- that their people can read while that hub is away.

-- Chats from before this have no home in them, and nobody outside development had any.
drop table letters, devices, members, chats, identities;
delete from archive;
delete from ai_rooms;
delete from files where chat not in (select id from old_chats);

create table identities (
    home    bytea not null check (length(home) = 32),
    account uuid not null,
    signing bytea not null,
    sealing bytea not null,
    -- The AI of this home, which has no account.
    is_ai   boolean not null default false,
    since   timestamptz not null default now(),
    primary key (home, account)
);
create unique index on identities (is_ai) where is_ai;

create table chats (
    id         uuid primary key,
    -- The home whose hub gives the order.
    keeper     bytea not null check (length(keeper) = 32),
    -- Together with the keeper it makes the id, so that no other hub can say that it keeps this chat.
    seed       bytea not null,
    epoch      bigint not null default 0,
    -- The number of the newest letter.
    last       bigint not null default 0,
    -- The way in for devices that are not in the chat yet. Belongs to the current epoch.
    door       bytea not null,
    -- Another one whenever anything about the chat is different. In a copy, the one of the keeper.
    version    bigint not null,
    -- In a copy: the newest file the keeper has told about.
    files_after bigint not null default 0,
    created_at timestamptz not null default now()
);

create table members (
    chat     uuid not null references chats on delete cascade,
    home     bytea not null check (length(home) = 32),
    account  uuid not null,
    -- Opens the door, and only for this member. In a copy, only for those who live here.
    door_key bytea,
    read     bigint not null default 0,
    -- In a copy: how far the keeper knows that somebody who lives here has read.
    told     bigint not null default 0,
    primary key (chat, home, account)
);
create index on members (home, account);

-- Devices in the group of a chat. Some may be signed out by now.
create table devices (
    chat    uuid not null,
    device  uuid not null,
    home    bytea not null,
    account uuid not null,
    -- The hub of another home said that it was signed out.
    is_gone boolean not null default false,
    primary key (chat, device),
    foreign key (chat, home, account) references members on delete cascade
);

create table letters (
    chat   uuid not null references chats on delete cascade,
    number bigint not null,
    id     uuid not null,
    kind   text not null check (kind in ('message', 'change')),
    device uuid not null,
    at     timestamptz not null default now(),
    data   bytea not null,
    -- The same for people instead of devices, for those of other homes until their hubs have it.
    copy   bytea,
    primary key (chat, number),
    unique (chat, id)
);
create index on letters (at);

-- The keys to the copies.
create table copy_keys (
    chat    uuid not null,
    number  bigint not null,
    home    bytea not null,
    account uuid not null,
    key     bytea not null,
    primary key (chat, number, home, account),
    foreign key (chat, number) references letters on delete cascade
);

-- Other homes with somebody in a chat that is kept here.
create table visitors (
    chat  uuid not null references chats on delete cascade,
    home  bytea not null,
    -- What was before is not for them.
    since bigint not null,
    -- How far their hub has everything.
    got   bigint not null,
    primary key (chat, home)
);

-- Whom somebody here let into a chat that is kept elsewhere. Without that, another hub can only bring people into its
-- chats who let themselves be found from there.
create table vouched (
    chat    uuid not null,
    account uuid not null,
    primary key (chat, account)
);

alter table ai_rooms drop column people;
-- By home and account.
alter table ai_rooms add column people jsonb not null;

-- A file is here as soon as this hub has fetched it from the home where it was sent.
alter table files alter column blob drop not null;
alter table files add column home bytea;
-- Whether the keeper of the chat knows of it.
alter table files add column is_told boolean not null default true;
alter table files add column running bigint generated always as identity;

create or replace function note_deleted_file() returns trigger language plpgsql as $$
begin
    if old.blob is not null and not exists (select from files where blob = old.blob) then
        insert into deleted_blobs (id) values (old.blob) on conflict do nothing;
    end if;
    return null;
end $$;
