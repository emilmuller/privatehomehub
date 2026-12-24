-- Short codes, each for one person on one device. A code is easy to guess, so it is of no use anywhere else, and only for
-- a few tries.
create table codes (
    user_id        uuid not null references users on delete cascade,
    key_thumbprint bytea not null check (length(key_thumbprint) = 32),
    record         bytea not null,
    -- Counted when somebody begins to try, and back to none when they come in, with the code or the password.
    tries          int not null default 0,
    chosen_at      timestamptz not null default now(),
    primary key (user_id, key_thumbprint)
);
