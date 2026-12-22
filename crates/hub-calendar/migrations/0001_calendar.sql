-- Calendars and events, in the home database and in everyone's private one. The AI may have been here first, so
-- nothing is assumed to be missing.

create table if not exists calendars (
    id          uuid primary key references entities on delete cascade,
    description text not null default '',
    color       text not null default '#3F7AE0' check (color ~ '^#[0-9A-Fa-f]{6}$'),
    content     jsonb not null default '{"type": "events"}' check (content ? 'type'),
    version     bigint not null default 1
);

comment on table calendars is
    'Calendars. The name is in entities, whose kind is calendar. Deleting one deletes its events.';
comment on column calendars.content is
    'Where its events come from. {"type":"events"}: rows in the table events. {"type":"combined","calendars":[ids]}: everything in other calendars. {"type":"special_days","days":[ids]}: days of the catalogue, such as full-moon. {"type":"holidays","country":"DK","region":null}: public holidays. Without a country, the ones where the home is. {"type":"live","view":"calendar_birthdays"}: a view in this database, which is how anything with a date can appear in a calendar without being copied. The name of the view starts with calendar_, and its columns are id uuid (the entity to open), title text, day date, and optionally yearly boolean. {years} in the title of a yearly one becomes the number of years since day.';

create table if not exists events (
    id            uuid primary key references entities on delete cascade,
    calendar_id   uuid not null references calendars on delete cascade,
    starts        timestamp not null,
    ends          timestamp not null,
    time_zone     text,
    end_time_zone text,
    repeat        jsonb,
    skipped       timestamp[] not null default '{}',
    series_id     uuid references events on delete cascade,
    original      timestamp,
    location      text not null default '',
    notes         text not null default '',
    color         text check (color ~ '^#[0-9A-Fa-f]{6}$'),
    busy          boolean not null default true,
    status        text not null default 'confirmed' check (status in ('confirmed', 'tentative', 'cancelled')),
    reminders     integer[] not null default '{}',
    uid           text,
    created_by    uuid,
    version       bigint not null default 1,
    check (ends >= starts),
    check ((series_id is null) = (original is null)),
    unique (series_id, original)
);
create index if not exists events_calendar_starts on events (calendar_id, starts);
create index if not exists events_repeating on events (calendar_id) where repeat is not null;
create index if not exists events_uid on events (uid) where uid is not null;

comment on table events is
    'Events. The title is the name in entities, whose kind is event. Links connect them: a person attends an event (attributes {"reply": "waiting"|"yes"|"maybe"|"no"}), and an event is about anything else.';
comment on column events.starts is 'As clocks show it in time_zone, not in UTC.';
comment on column events.ends is 'For whole days, midnight at the beginning of the last day.';
comment on column events.time_zone is 'Such as Europe/Copenhagen. Null means whole days.';
comment on column events.end_time_zone is 'Only if it ends in another time zone, like a flight.';
comment on column events.repeat is
    'Null if it happens once. {"type":"rule","rule":"FREQ=WEEKLY;BYDAY=TU"} is an iCalendar rule. {"type":"days","days":{"anchor":{"type":"easter","church":"western"},"shifts":[{"type":"days","days":-2}]}} is for days that move around.';
comment on column events.skipped is 'Starts of occurrences that were deleted.';
comment on column events.series_id is
    'Set if this replaces one occurrence of a repeating event, the one that would have started at original.';
comment on column events.uid is 'What the event is called in the calendar file it was imported from.';
comment on column events.created_by is 'The person who made it.';

-- An entity and its details are one thing. Deleting the entity already deletes the details, and this is the other way
-- around, so that a calendar never leaves the entities of its events behind, whoever deletes it.
create or replace function forget_entity() returns trigger language plpgsql as $$
begin
    delete from entities where id = old.id;
    return null;
end $$;

create or replace trigger calendar_deleted after delete on calendars for each row execute function forget_entity();
create or replace trigger event_deleted after delete on events for each row execute function forget_entity();

-- Counts changes no matter who makes them, so that an app never overwrites what the AI did a moment ago.
create or replace function count_version() returns trigger language plpgsql as $$
begin
    new.version := old.version + 1;
    return new;
end $$;

create or replace trigger calendar_changed before update on calendars for each row execute function count_version();
create or replace trigger event_changed before update on events for each row execute function count_version();

comment on column calendars.version is 'Goes up by itself with every change.';
comment on column events.version is 'Goes up by itself with every change.';

-- Everyone's birthday shows up by itself. New views like this one bring other things into calendars.
do $$
begin
    if to_regclass('calendar_birthdays') is null then
        create view calendar_birthdays as
        select e.id, e.name || ' turns {years}' as title, p.birthday as day, true as yearly
        from people p join entities e on e.id = p.id
        where p.birthday is not null;
    end if;
end $$;
