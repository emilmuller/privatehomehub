-- Posts, and what people say about them. Only the server uses this database, so nobody but its author can change what a
-- post says to other homes, and the AI neither. It is never rolled back. Which homes see a post is in the list of shares
-- of `hub-homes`, and its photos are a set of `hub-files` with the same id.
create table posts (
    id        uuid primary key,
    -- An entity in the home database. The name is what they were called when they wrote it.
    author    uuid not null,
    name      text not null,
    text      text not null,
    at        timestamptz not null default now(),
    edited_at timestamptz
);
create index on posts (at desc, id desc);

-- See the crate `hub-talk` for the next two.
create table comments (
    id         uuid primary key default uuidv7(),
    item       uuid not null references posts on delete cascade,
    home       bytea,
    home_name  text,
    person     uuid not null,
    name       text not null,
    text       text not null,
    at         timestamptz not null default now(),
    homes      uuid[] not null default '{}',
    arrived_at timestamptz not null default now()
);
create index on comments (item, at);
create index on comments (arrived_at);

create table hearts (
    item      uuid not null references posts on delete cascade,
    home      bytea,
    home_name text,
    person    uuid not null,
    name      text not null,
    at        timestamptz not null default now(),
    homes     uuid[] not null default '{}',
    unique nulls not distinct (item, home, person)
);

-- Posts of other homes, as they told them. Everything has an id of this hub.
create table posts_elsewhere (
    id         uuid primary key default uuidv7(),
    home       uuid not null,
    theirs     uuid not null,
    -- Another one whenever anything about it is another one.
    version    text not null,
    author     uuid not null,
    name       text not null,
    text       text not null,
    at         timestamptz not null,
    edited     boolean not null,
    arrived_at timestamptz not null default now(),
    unique (home, theirs)
);
create index on posts_elsewhere (at desc, id desc);

-- When somebody last looked at the posts.
create table looked (
    person uuid primary key,
    at     timestamptz not null default now()
);

-- Tells the apps what has changed. The argument is the topic.
create function tell() returns trigger language plpgsql as $$
begin
    perform pg_notify('posts', tg_argv[0]);
    return null;
end
$$;
create trigger tell after insert or update or delete on posts for each statement execute function tell('posts');
create trigger tell after insert or update or delete on posts_elsewhere
    for each statement execute function tell('posts');
create trigger tell after insert or delete on comments for each statement execute function tell('talk');
create trigger tell after insert or delete on hearts for each statement execute function tell('talk');
