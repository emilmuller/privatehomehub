-- Files that are gone from the hub and have to leave the backups, too.
create table deleted_blobs (
    id bytea primary key,
    at timestamptz not null default now()
);

create function note_deleted_file() returns trigger language plpgsql as $$
begin
    if not exists (select from files where blob = old.blob) then
        insert into deleted_blobs (id) values (old.blob) on conflict do nothing;
    end if;
    return null;
end $$;
create trigger note_deleted_file after delete on files for each row execute function note_deleted_file();
