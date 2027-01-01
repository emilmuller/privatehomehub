-- Calls that already waited for a person when 0059 came. Nothing says when that began, and the call itself is only
-- a moment older.
update calls set waits_since = created_at
where state = 'waiting' and waits_since is null and waits_for->>'type' <> 'computer';
