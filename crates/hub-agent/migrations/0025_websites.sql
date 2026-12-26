-- The websites that this person is signed in to in the browser of the AI.
create table websites (
    id           uuid primary key,
    -- Usually one. More if it sends people to another website of the same company. The first one is where they signed in.
    sites        text[] not null,
    -- Where they signed in, to open it again.
    address      text not null,
    -- For what is kept. Itself sealed with a secret from the hub's safe.
    key          bytea not null,
    -- What the browser remembers, such as cookies. Encrypted.
    kept         bytea,
    created_at   timestamptz not null default now(),
    -- Empty until they have said that they are done.
    signed_in_at timestamptz,
    -- When the AI used it last.
    used_at      timestamptz
);
create unique index on websites ((sites[1]));
-- Encrypted data can't be made smaller.
alter table websites alter column kept set storage external;
