-- Links with which anybody can open something in a browser. What makes one a secret follows from its id and a key of the
-- hub, so it is not in here.
create table links (
    id        uuid primary key,
    -- What a browser asks for. It follows from the secret, and not the other way round.
    known_by  uuid not null unique,
    area      text not null,
    item      text not null,
    label     text not null,
    -- The account that made it.
    by        uuid not null,
    -- Who at home can see that there is one: whoever can see the thing.
    audience  text not null,
    since     timestamptz not null default now(),
    until     timestamptz,
    opened    integer not null default 0,
    opened_at timestamptz,
    -- When the thing was deleted. The link works again for whoever restores it.
    gone_at   timestamptz,
    unique (area, item)
);
