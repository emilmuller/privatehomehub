create table received (
    id         uuid primary key default uuidv7(),
    home       uuid not null,
    home_name  text not null,
    package_id uuid not null,
    package    jsonb not null,
    note       text not null,
    at         timestamptz not null default now(),
    unique (home, package_id)
);
comment on table received is 'Add-ons from other homes that nobody has decided about. Only the newest version of each is kept.';

create table added (
    guest      uuid primary key,
    home       uuid not null,
    home_name  text not null,
    package_id uuid not null,
    package    jsonb not null,
    owner      uuid,
    screen     uuid not null,
    version    uuid not null,
    at         timestamptz not null default now(),
    by_person  uuid not null
);
comment on table added is 'Add-ons that run here.';
comment on column added.guest is 'What the database knows it by, see hub.guests there.';
comment on column added.owner is 'Whose database it is in: an account or a group. Null for the one of the family.';
comment on column added.version is 'The version of the page that came from the other home. A newer one means that it was changed here.';

create table trials (
    id         uuid primary key,
    received   uuid not null references received on delete cascade,
    user_id    uuid not null,
    owner      uuid,
    audience   jsonb not null,
    guest      uuid not null default uuidv7(),
    screen     uuid,
    since      timestamptz not null default now(),
    unique (received, user_id)
);
comment on table trials is 'Who tries out which add-on. Each trial has a copy of a database for itself, whose name ends with the id.';
comment on column trials.screen is 'Its page in the copy. Null while the copy is being made.';

create table requested (
    id           uuid primary key default uuidv7(),
    home         uuid not null,
    home_name    text not null,
    request      uuid not null,
    title        text not null,
    missing      text not null,
    idea         text not null,
    at           timestamptz not null default now(),
    dismissed_at timestamptz,
    unique (home, request)
);
comment on table requested is 'What other homes would like to have.';
comment on column requested.request is 'What it is called there, so that a newer text takes the place of an older one.';
