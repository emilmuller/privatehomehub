-- What is said about things of other homes, as those homes told it. They decide what is there, this is only a copy, so
-- that it is there at once and also while they are away.
create table if not exists talk_elsewhere (
    home    uuid not null,
    -- What they call the thing.
    item    uuid not null,
    -- Another one whenever anything was said or taken back.
    version text not null,
    hearts  jsonb not null,
    primary key (home, item)
);
create table if not exists comments_elsewhere (
    home       uuid not null,
    item       uuid not null,
    id         uuid not null,
    who        jsonb not null,
    text       text not null,
    at         timestamptz not null,
    arrived_at timestamptz not null default now(),
    primary key (home, id),
    foreign key (home, item) references talk_elsewhere on delete cascade
);
create index if not exists comments_elsewhere_item on comments_elsewhere (home, item);
create index if not exists comments_elsewhere_arrived on comments_elsewhere (arrived_at);

-- What people here say about things of other homes, until those have heard it.
create table if not exists talk_sent (
    number bigint generated always as identity primary key,
    home   uuid not null,
    item   uuid not null,
    -- Who says what, see `Word`.
    word   jsonb not null
);
create index if not exists talk_sent_home on talk_sent (home, number);
