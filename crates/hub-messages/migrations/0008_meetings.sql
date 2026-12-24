-- Links either stop at some time, or they work whenever there is a meeting in their chat. Then `until` is null.
drop table guest_link_times;
delete from guest_links;
alter table guest_links add column until timestamptz;

-- When the meetings are that somebody planned in a calendar. This is all that a chat knows about the calendar.
create table meetings (
    -- It can also be in another home, or the hub hears of it only after the event.
    chat   uuid not null,
    -- The account whose private calendar this is from, or a zero for the calendars of the family.
    whose  uuid not null,
    starts timestamptz not null,
    ends   timestamptz not null,
    primary key (chat, whose, starts)
);
create index on meetings (whose);
