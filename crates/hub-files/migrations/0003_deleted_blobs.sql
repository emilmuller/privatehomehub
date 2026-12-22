-- Files that were deleted on purpose. Only these are removed from backups. A file that is merely missing is brought back
-- from them instead.
create table deleted_blobs (
    id         bytea primary key,
    deleted_at timestamptz not null default now()
);
