-- How people get back into their account when they have lost the password and everything else that signs them in. No
-- administrator is among these ways, because then they would get to what is private to somebody else.

-- People who can help somebody back in, by giving them a code.
create table recovery_contacts (
    -- Whose account it is.
    user_id uuid not null references users on delete cascade,
    contact uuid not null references users on delete cascade,
    days smallint not null check (days between 1 and 365),
    -- What the contact has, sealed for their keys in chats. They get this, and never the next one.
    sealed_share bytea not null,
    -- The account key, locked with the share.
    wrapped_account_key bytea not null,
    primary key (user_id, contact),
    check (user_id <> contact)
);

-- Codes with which somebody can choose a new password without the old one.
create table recovery_codes (
    id uuid primary key default uuidv7(),
    user_id uuid not null references users on delete cascade,
    -- Of what whoever has the code can show. The hub never sees the code itself.
    secret_hash bytea not null unique check (length(secret_hash) = 32),
    -- What the network layer calls somebody who comes with it from elsewhere.
    endpoint bytea not null check (length(endpoint) = 32),
    -- The contact who gave it, or nothing.
    contact uuid references users on delete cascade,
    -- The device it was made on without showing who it is, or nothing.
    device text,
    -- The account key, locked with the code or with the share of the contact. A code that was made at the computer of the
    -- hub has none.
    wrapped_account_key bytea,
    -- The share of the contact, locked with the code.
    wrapped_share bytea,
    -- How many hours it takes until it works, and how many of them have gone by. Only those count in which the hub was on,
    -- as with emergency access.
    wait_hours integer not null check (wait_hours >= 0),
    waited_hours integer not null default 0,
    created_at timestamptz not null default now()
);
create index on recovery_codes (user_id);

-- When somebody last showed on this device that it is still them.
alter table devices add column confirmed_at timestamptz;
