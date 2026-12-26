-- Whether the keeper of the wiki was asked about memos that are on no page yet.
alter table tidying add column asked_again boolean not null default false;
