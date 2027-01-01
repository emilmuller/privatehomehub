-- What the AI found out about using a website or a table stands among the other pages of the wiki, and what people want it to
-- do is with the assistant. So these pages are in a folder of their own, unless somebody has moved them.
update pages set folder = 'Websites and tables'
    where folder = 'Instructions' and (applies_to like 'site/%' or applies_to like 'table/%');
-- Only a topic has all of its instructions on one page. Any number of skills can be off, or used only when somebody asks.
drop index pages_topic;
create unique index pages_topic on pages (applies_to)
    where gone_at is null and applies_to not in ('everything', 'when_it_fits', 'when_asked', 'never');
