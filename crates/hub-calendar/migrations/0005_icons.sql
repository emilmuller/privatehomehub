alter table calendars add column if not exists icon text check (icon is null or char_length(icon) between 1 and 16);
alter table events add column if not exists icon text check (icon is null or char_length(icon) between 1 and 16);

comment on column calendars.icon is
    'One emoji, such as ⚽ for football practice. Its events are shown with it. Null for none.';
comment on column events.icon is 'One emoji, instead of the icon of the calendar. Null for the one of the calendar.';

comment on column calendars.content is
    'Where its events come from. {"type":"events"}: rows in the table events. {"type":"followed","address":"https://..."}: rows in the table events too, but the hub overwrites them with what the calendar file at this address says. {"type":"combined","calendars":[ids]}: everything in other calendars. {"type":"special_days","days":[ids]}: days of the catalogue, such as full-moon. {"type":"holidays","country":"DK","region":null}: public holidays. Without a country, the ones where the home is. {"type":"live","view":"calendar_birthdays"}: a view in this database, which is how anything with a date can appear in a calendar without being copied. The name of the view starts with calendar_, and its columns are id uuid (the entity to open), title text, day date, and optionally yearly boolean and icon text, one emoji. {years} in the title of a yearly one becomes the number of years since day. {"type":"provided","by":"weather","options":{}}: another part of the hub fills it. Only the app offers these.';
