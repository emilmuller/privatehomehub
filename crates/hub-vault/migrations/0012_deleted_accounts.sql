-- Since when everything of a removed account is being deleted. It cannot be restored any more, and a hub that was switched
-- off in the middle goes on with it. The account itself goes last.
alter table users add column deleting_at timestamptz;
