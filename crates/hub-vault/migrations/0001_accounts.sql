-- The vault holds what must never be lost, leaked or rearranged: who may sign in, and from where.
-- Everything a family actually puts into the hub lives in the "home" database instead.

create table hub (
    only_row   boolean primary key default true check (only_row),
    name       text not null,
    claimed_at timestamptz
);

create table users (
    id                  uuid primary key,
    -- An entity in the home database. Another database, so there is no foreign key: the server keeps them in step.
    person_id           uuid not null unique,
    username            text not null unique,
    role                text not null check (role in ('owner', 'member')),
    password_record     bytea not null,
    wrapped_account_key bytea not null,
    created_at          timestamptz not null default now(),
    password_changed_at timestamptz not null default now()
);

-- One row per signed-in device. Signing out deletes it.
create table devices (
    id             uuid primary key default uuidv7(),
    user_id        uuid not null references users on delete cascade,
    name           text not null,
    platform       text not null,
    key_thumbprint bytea not null check (length(key_thumbprint) = 32),
    token_hash     bytea not null unique check (length(token_hash) = 32),
    signed_in_at   timestamptz not null default now(),
    last_seen_at   timestamptz not null default now()
);
create index on devices (user_id);

-- Single use links. For 'claim' and 'join' the account does not exist yet and gets the ids chosen here.
create table links (
    id          uuid primary key default uuidv7(),
    secret_hash bytea not null unique check (length(secret_hash) = 32),
    purpose     text not null check (purpose in ('claim', 'join', 'recover')),
    user_id     uuid not null,
    person_id   uuid not null,
    role        text not null check (role in ('owner', 'member')),
    created_by  uuid references users on delete set null,
    created_at  timestamptz not null default now(),
    expires_at  timestamptz not null
);
create index on links (person_id);

-- What happened to accounts, so that something odd can be traced later.
create table events (
    id      bigint generated always as identity primary key,
    at      timestamptz not null default now(),
    user_id uuid,
    kind    text not null,
    detail  text not null default ''
);
