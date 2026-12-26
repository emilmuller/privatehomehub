-- The memos and documents of which the keeper of the wiki has saved a detail about somebody.
alter table tidying add details uuid[] not null default '{}';
