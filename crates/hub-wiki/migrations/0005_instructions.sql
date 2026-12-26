-- When the AI goes by what is on the page: `everything`, `when_it_fits`, or a topic such as `mail` or `mail/` with the id
-- of an account. Nothing for a page that says what is known.
alter table pages add column applies_to text;
-- Everybody finds what they want about a topic in one place.
create unique index pages_topic on pages (applies_to)
    where gone_at is null and applies_to not in ('everything', 'when_it_fits');
alter table edits add column applies_to text;
