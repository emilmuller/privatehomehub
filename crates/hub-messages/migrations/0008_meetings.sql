-- Links either stop at some time, or they work whenever there is a meeting in their chat. Then `until` is null.
drop table guest_link_times;
delete from guest_links;
alter table guest_links add column until timestamptz;

-- When the meetings are that somebody planned in a calendar. This is all that a chat knows about the calendar.
create table meetings (
    chat   uuid not null references chats on delete cascade,
    -- The account whose private calendar this is from, or a zero for the calendars of the family.
    whose  uuid not null,
    opens  timestamptz not null,
    closes timestamptz not null check (closes > opens),
    primary key (chat, whose, opens)
);
create index on meetings (whose);
