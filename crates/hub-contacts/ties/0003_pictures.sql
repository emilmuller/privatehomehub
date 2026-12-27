-- What contacts look like. Like everything else here, this is only for the server, so the AI cannot change a picture past the
-- rules for it, and a contact keeps it when somebody shares it with others.
create table pictures (
    contact uuid not null,
    -- Somebody at home chose it, or the hub or the assistant found it.
    origin text not null check (origin in ('chosen', 'found')),
    version uuid not null default gen_random_uuid(),
    -- Nothing if somebody removed what was found, so that it does not come back by itself.
    picture bytea,
    -- Where it was found, see `PictureFrom` in hub-protocol.
    source jsonb,
    added_by uuid,
    added_at timestamptz not null default now(),
    primary key (contact, origin)
);
-- Which person of a connected home a contact is. Nothing if somebody said that it is not the one with the same name.
create table same_people (
    contact uuid primary key,
    person uuid,
    said_by uuid not null
);
-- For which site the hub has looked for the logo of a contact, and when to do it again.
create table looked_for (
    contact uuid primary key,
    site text not null,
    look_again_at timestamptz not null
);
