-- The name under which it was offered. When that changes, the calendar follows, unless somebody gave it another one.
alter table offered_calendars add column if not exists name text;

update offered_calendars o set name = e.name
from calendars c join entities e using (id)
where o.name is null and c.content ->> 'by' = o.provider;
