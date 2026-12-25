-- What is on Home for this person: what was chosen for each situation, what they decided by hand, and what they open at
-- which time of the day. The AI may have been here first, so nothing is assumed to be missing.

create table if not exists home_pages (
    situation text primary key,
    things    jsonb not null,
    worth     jsonb not null default '{}',
    day       date not null,
    shown_at  timestamptz not null default now()
);
create index if not exists home_pages_shown_at on home_pages (shown_at);

comment on table home_pages is
    'What the assistant chose for the Home page of this person, once for each situation: the time of the day and what there was to show. Only the hub writes it.';
comment on column home_pages.worth is 'How much everything there was to show was worth a look then.';
comment on column home_pages.day is 'When it was chosen.';
comment on column home_pages.shown_at is 'When it was on Home last.';

create table if not exists home_wishes (
    kind  text not null,
    id    text not null default '',
    show  boolean,
    size  text,
    place integer,
    primary key (kind, id)
);

comment on table home_wishes is
    'What this person decided by hand about their Home page. Change it with the deed home.wish and not here, so that it is checked.';
comment on column home_wishes.kind is 'What it is about, such as weather, upcoming, photo or screen.';
comment on column home_wishes.id is 'Which one, if there are several, such as the id of a screen.';
comment on column home_wishes.show is 'Always when there is something to show, or never. Empty if it is chosen for them.';
comment on column home_wishes.size is 'small, medium, large or background.';
comment on column home_wishes.place is 'How many things are before it.';

create table if not exists home_looks (
    only_one  boolean primary key default true check (only_one),
    looked_at timestamptz not null default now(),
    time_zone text not null default 'UTC',
    clock_24  boolean not null default true,
    kept      jsonb
);

comment on table home_looks is 'When this person last looked at their Home page, in one row.';
comment on column home_looks.kept is
    'What stays on Home when they do not want it to change automatically. Empty if it is chosen for them.';

create table if not exists home_opened (
    kind  text not null,
    id    text not null default '',
    part  text not null,
    day   date not null,
    times integer not null default 1,
    primary key (kind, id, part, day)
);

comment on table home_opened is
    'What this person opened at which time of the day (morning, day, evening, night), to know what is of use to them on Home.';
