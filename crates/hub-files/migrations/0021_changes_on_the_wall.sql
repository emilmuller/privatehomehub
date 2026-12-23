-- Apps keep the wall of photos and only ask for what changed since, as in `0020_tree.sql`. A home can have hundreds of
-- thousands of photos, and while somebody adds more, there is something new all the time.

-- A photo looks different once it has a preview.
alter table previews add column changed xid8 not null default pg_current_xact_id();
create index on previews (changed);

-- Taking a folder out of Photos concerns everything in it.
drop trigger note_change on items;
create trigger note_change before update on items for each row
    when ((old.audience, old.parent, old.kind, old.name, old.blob, old.taken_at, old.trashed_at, old.out_of_photos)
        is distinct from
        (new.audience, new.parent, new.kind, new.name, new.blob, new.taken_at, new.trashed_at, new.out_of_photos))
    execute function note_change();
