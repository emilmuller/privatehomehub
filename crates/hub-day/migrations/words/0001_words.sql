-- The words for this person's days, so that they are there when somebody looks.

create table if not exists day_words (
    day       date not null,
    facts     text not null,
    pieces    jsonb not null,
    time_zone text not null,
    clock_24  boolean not null default true,
    made_at   timestamptz not null default now(),
    primary key (day, facts)
);

comment on table day_words is
    'What the hub said about a day of this person, in one or two sentences. It is made again when the plans change, and thrown away after some days.';
