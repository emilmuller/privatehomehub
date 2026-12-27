-- What there is to do because of a conversation is a task on the lists of To-do, and this is its id there. What is here is
-- how Mail shows it. Both can change, see `to_dos.rs`.
alter table threads add column task uuid;
-- The person took it off the list (`removed`), or said that it was nothing to do (`wrong`).
alter table threads add column dropped text;
-- How the task was when both last agreed. Null if there is none on the list.
alter table threads add column told jsonb;
create unique index on threads (task) where task is not null;

-- Until now, archiving a conversation meant that there was nothing left to do.
update threads set to_do = null, due = null
where to_do is not null and done_at is null and not (roles @> '{inbox}' or back_at is not null);
update threads set task = gen_random_uuid() where to_do is not null and done_at is null;
