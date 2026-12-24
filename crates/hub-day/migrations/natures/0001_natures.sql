-- What plans are like, as far as their words tell, so that the hub can see what does not fit together. The AI may have
-- been here first, so nothing is assumed to be missing.

create table if not exists plan_natures (
    words   text primary key,
    outside boolean not null default false,
    visit   boolean not null default false,
    away    boolean not null default false,
    no_ride boolean not null default false,
    read_at timestamptz not null default now()
);

comment on table plan_natures is
    'What the events with these words are like. The hub fills it with a small AI the first time it meets them, and uses it to notice clashes, such as nobody being free to take a child somewhere. When it got one wrong, correct it here.';
comment on column plan_natures.words is 'The title and the place of an event, in lower case.';
comment on column plan_natures.outside is 'Rain would spoil it.';
comment on column plan_natures.visit is 'Somebody comes to the home and has to be let in, such as a plumber.';
comment on column plan_natures.away is 'Whoever goes is away from home, day and night.';
comment on column plan_natures.no_ride is 'Nobody has to take a child there: it is at home, online or during school.';
