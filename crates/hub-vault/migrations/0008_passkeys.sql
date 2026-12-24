-- What somebody signs in with in place of the password: Windows Hello, a phone or a security key.
create table passkeys (
    id                  uuid primary key default uuidv7(),
    user_id             uuid not null references users on delete cascade,
    credential_id       bytea not null unique,
    -- The public key and what else it takes to check a signature.
    credential          jsonb not null,
    name                text not null,
    -- The account key, locked with a secret that only the passkey can work out.
    wrapped_account_key bytea not null,
    created_at          timestamptz not null default now(),
    used_at             timestamptz
);
create index on passkeys (user_id);
