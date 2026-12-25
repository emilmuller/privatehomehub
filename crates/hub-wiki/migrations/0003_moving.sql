-- The account of whoever added it, also with the help of the AI. Only they can hide it from others again. Nobody for what a
-- keeper has added.
alter table pages add column added_by uuid;
update pages set added_by = (select by_person from edits where page = pages.id order by version limit 1);

-- Other people see it now, so it is in their wiki: `home` or the group, as apps call it. What is here is how it was before.
alter table pages add column moved_to text;
