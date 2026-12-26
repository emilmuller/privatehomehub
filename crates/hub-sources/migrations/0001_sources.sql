-- Other systems that people have connected. Only the server reads this. The keys are in the safe.
create table sources (
    id             uuid primary key,
    user_id        uuid not null,
    person_id      uuid not null,
    service        text not null,
    address        text not null,
    account        text not null,
    stay_connected boolean not null,
    paused         boolean not null default false,
    -- Where to go on asking what is new. The service decides what is in it.
    cursor         jsonb not null default 'null',
    -- When all of it was looked at. Changes can slip through, so this happens again now and then.
    all_at         timestamptz,
    looked_at      timestamptz,
    next_look      timestamptz not null default now(),
    trouble        text,
    added_at       timestamptz not null default now()
);
create index on sources (user_id);

-- Every photo and video there.
create table things (
    source  uuid not null references sources on delete cascade,
    -- What it is called there.
    theirs  text not null,
    -- What the service says about it. Null for one of which only an album was heard.
    says    jsonb,
    albums  text[] not null default '{}',
    -- What it said when the hub last acted on it.
    said    jsonb,
    -- What it is here.
    item    uuid,
    state   text not null default 'waiting' check (state in ('waiting', 'here', 'deleted', 'failed')),
    tries   int not null default 0,
    trouble text,
    primary key (source, theirs)
);
create index on things (source, state);
