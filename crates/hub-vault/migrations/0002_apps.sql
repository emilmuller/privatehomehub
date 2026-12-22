-- Apps that somebody else made. Each works for one person and may do only what this person allowed.
create table apps (
    id           uuid primary key default uuidv7(),
    user_id      uuid not null references users on delete cascade,
    name         text not null,
    -- The address of the app's own description (an OAuth client id). Empty for an app with a password.
    client_id    text,
    allowed      jsonb not null,
    connected_at timestamptz not null default now(),
    last_used_at timestamptz
);
create index on apps (user_id);

create table app_secrets (
    secret_hash bytea primary key check (length(secret_hash) = 32),
    app_id      uuid not null references apps on delete cascade,
    purpose     text not null check (purpose in ('password', 'access', 'refresh')),
    -- Passwords last until somebody disconnects the app.
    expires_at  timestamptz,
    -- When a refresh token was exchanged for the next one. Seeing it again much later means that somebody copied it.
    replaced_at timestamptz
);
create index on app_secrets (app_id);
