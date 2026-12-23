-- Homes that this one is connected with. Only the server reads this, and it is never rolled back: a connection that
-- somebody has ended must not come back with a restore point.
create table homes (
    id       uuid primary key,
    key      bytea not null unique,
    name     text not null,
    -- Where its hub was found last.
    place    jsonb not null,
    -- The account that connected it.
    by       uuid not null,
    since    timestamptz not null default now(),
    seen_at  timestamptz,
    -- When they ended the connection.
    ended_at timestamptz
);

create table invitations (
    id         uuid primary key,
    -- The fingerprint of what is in the link.
    secret     bytea not null unique,
    by         uuid not null,
    -- People who can be found from there once they accept.
    find       uuid[] not null,
    made_at    timestamptz not null default now(),
    expires_at timestamptz not null,
    -- The hub that used it. It may ask again if the answer got lost.
    used_by    bytea
);

-- What another home may see. Nothing is shared that is not in here.
create table shares (
    id     uuid primary key,
    home   uuid not null references homes on delete cascade,
    area   text not null,
    item   text not null,
    label  text not null,
    -- The account that shared it.
    by     uuid not null,
    -- Whether everybody at home may know about it.
    is_open boolean not null,
    since  timestamptz not null default now(),
    unique (home, area, item)
);
create index on shares (area, item);

-- Who can be found there. A copy, so that people have names while their home is away.
create table people (
    id      uuid primary key,
    home    uuid not null references homes on delete cascade,
    -- What they are called there.
    theirs  uuid not null,
    account uuid,
    name    text not null,
    version text,
    picture bytea,
    unique (home, theirs)
);

-- Requests that have to arrive, also if the other home is away now.
create table waiting (
    number bigint generated always as identity primary key,
    id     uuid not null unique,
    home   uuid not null references homes on delete cascade,
    path   text not null,
    body   bytea not null,
    at     timestamptz not null default now()
);
create index on waiting (home, number);
