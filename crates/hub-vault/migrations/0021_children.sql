-- What a child account may do without permission. Without a row, it has to ask first.
create table child_rules (
    user_id uuid not null references users on delete cascade,
    area text not null,
    rule text not null check (rule in ('ask', 'allow', 'deny')),
    primary key (user_id, area)
);

-- What a child has asked for. Only the last request for the same thing is kept.
create table child_requests (
    id uuid primary key,
    user_id uuid not null references users on delete cascade,
    area text not null,
    -- What the hub knows the thing by.
    key text not null,
    what text not null,
    details text not null,
    lasts text not null,
    asked_at timestamptz not null default now(),
    is_allowed boolean,
    answered_by uuid references users on delete set null,
    answered_at timestamptz,
    -- Until when the answer counts. Without it, it counts until there is another one.
    until timestamptz,
    unique (user_id, area, key),
    check ((is_allowed is null) = (answered_at is null))
);

-- When the assistant of a child told whoever manages it that the child needs help. Not what the child said.
create table child_alerts (
    id uuid primary key,
    user_id uuid not null references users on delete cascade,
    danger text not null,
    sent_at timestamptz not null default now()
);
