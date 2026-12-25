-- Whether somebody chose when it goes out, because then nobody may be looking when it does.
alter table drafts add column scheduled boolean not null default false;
-- Since when it can't be sent. The hub tries again for a day, and `problem` says what went wrong the last time.
alter table drafts add column failing_since timestamptz;
