-- What could tell others something private is asked for each time by now, so what was allowed for good does not count any
-- more.
delete from permissions
where conversation_id is null and (key in ('home:write', 'files:share') or key like 'hub:%');
