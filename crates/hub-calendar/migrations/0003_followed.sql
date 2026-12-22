-- Calendars that somebody else keeps, on the internet. Their events are rows like all others, which the hub keeps in
-- line with the file at the address.
create table if not exists followed_calendars (
    calendar_id uuid primary key references calendars on delete cascade,
    address     text not null,
    tag         text,
    modified    text,
    checked_at  timestamptz not null default now(),
    worked_at   timestamptz not null default now(),
    problem     text
);

comment on table followed_calendars is
    'What the hub remembers about its last look at each calendar it follows. Without a row, it looks again within minutes.';
comment on column followed_calendars.address is 'Where it looked. Which address to follow is in calendars.content.';
comment on column followed_calendars.worked_at is 'When it last got through, whether or not anything had changed.';
comment on column followed_calendars.problem is 'Why the last look failed. Null if it did not.';

comment on column calendars.content is
    'Where its events come from. {"type":"events"}: rows in the table events. {"type":"followed","address":"https://..."}: rows in the table events too, but the hub overwrites them with what the calendar file at this address says. {"type":"combined","calendars":[ids]}: everything in other calendars. {"type":"special_days","days":[ids]}: days of the catalogue, such as full-moon. {"type":"holidays","country":"DK","region":null}: public holidays. Without a country, the ones where the home is. {"type":"live","view":"calendar_birthdays"}: a view in this database, which is how anything with a date can appear in a calendar without being copied. The name of the view starts with calendar_, and its columns are id uuid (the entity to open), title text, day date, and optionally yearly boolean. {years} in the title of a yearly one becomes the number of years since day.';
