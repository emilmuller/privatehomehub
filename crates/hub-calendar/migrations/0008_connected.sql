-- Calendars in accounts that people have at other services. Their events are rows like all others, and changes go both
-- ways. Which account it is and how to get in is in the safe of the hub, never here.
create table if not exists connected_calendars (
    calendar_id uuid primary key references calendars on delete cascade,
    token       text,
    worked_at   timestamptz not null default now(),
    problem     text,
    needs_help  boolean not null default false
);

comment on table connected_calendars is
    'What the hub remembers about calendars at other services. It keeps this itself.';
comment on column connected_calendars.token is 'What the service said last. Null to compare everything again.';
comment on column connected_calendars.problem is 'Why the last look failed. Null if it did not.';
comment on column connected_calendars.needs_help is 'Whether a person has to do something about the problem.';

create table if not exists connected_events (
    calendar_id uuid not null references calendars on delete cascade,
    address     text not null,
    tag         text,
    file        text not null,
    events      uuid[] not null,
    mark        text not null,
    problem     text,
    primary key (calendar_id, address)
);

comment on table connected_events is
    'Each event of a connected calendar as it was at the service when both sides were last in line. The hub sees by this what changed on which side. Change or delete rows in events, never here.';
comment on column connected_events.events is 'The rows in events it became, without changed occurrences.';
comment on column connected_events.mark is 'The ids and versions of the rows it was in line with.';
comment on column connected_events.problem is 'Why the service did not take the last change.';

comment on column calendars.content is
    'Where its events come from. {"type":"events"}: rows in the table events. {"type":"followed","address":"https://..."}: rows in the table events too, but the hub overwrites them with what the calendar file at this address says. {"type":"connected","service":"iCloud","can_write":true}: rows in the table events too, which the hub keeps in line with a calendar that somebody has at another service: changes to them are made there too. Only the app can connect one. {"type":"combined","calendars":[ids]}: everything in other calendars. {"type":"special_days","days":[ids]}: days of the catalogue, such as full-moon. {"type":"holidays","country":"DK","region":null}: public holidays. Without a country, the ones where the home is. {"type":"live","view":"calendar_birthdays"}: a view in this database, which is how anything with a date can appear in a calendar without being copied. The name of the view starts with calendar_, and its columns are id uuid (the entity to open), title text, day date, and optionally yearly boolean and icon text, one emoji. {years} in the title of a yearly one becomes the number of years since day. {"type":"provided","by":"weather","options":{}}: another part of the hub fills it. Only the app offers these.';
