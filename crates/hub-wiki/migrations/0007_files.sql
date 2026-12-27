-- What belongs to a page besides its lines, such as the scripts of a skill. As with lines, a file that is changed is another
-- one, so every version of a page has the files that it had then.
create table page_files (
    page     uuid not null references pages on delete cascade,
    -- Such as `scripts/plan.py`.
    path     text collate "C" not null,
    content  bytea not null,
    made_in  integer not null,
    gone_in  integer,
    primary key (page, path, made_in)
);

-- Where a page was brought in from, with the version there, the hash of what was there and the license.
alter table pages add column origin jsonb;
alter table edits add column origin jsonb;
