-- The change in Activity that an edit belongs to. Everything that somebody did at once is one there. Nothing for what the
-- hub did by itself, and for what only undid another edit.
alter table edits add column change uuid;
-- Who did it, or for whom the assistant did it, as the family knows them.
alter table edits add column person uuid;
alter table edits add column is_assistant boolean not null default false;
-- The page came from other people, so only sharing it anew takes that back.
alter table edits add column is_move boolean not null default false;
-- The version in which somebody undid it.
alter table edits add column undone_in integer;
alter table edits add column undone_by uuid;
alter table edits add column undone_at timestamptz;
-- The version in which somebody did it again after that.
alter table edits add column redone_in integer;
update edits set change = gen_random_uuid(), is_assistant = by_person is null;
create index on edits (change);
