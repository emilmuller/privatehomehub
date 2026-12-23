-- Lets a computer that keeps a copy of the tree ask only for what changed since the last time.

-- The transaction that last changed what a tree shows. Transactions finish in another order than they start, so
-- whoever reads the tree remembers the oldest one that was still running, and asks for everything from there on.
alter table items add column changed xid8 not null default pg_current_xact_id();
create index on items (audience, changed);

create function note_change() returns trigger language plpgsql as $$
begin
    new.changed := pg_current_xact_id();
    return new;
end $$;
create trigger note_change before update on items for each row
    when ((old.audience, old.parent, old.kind, old.name, old.blob, old.taken_at, old.trashed_at)
        is distinct from (new.audience, new.parent, new.kind, new.name, new.blob, new.taken_at, new.trashed_at))
    execute function note_change();

-- What an audience cannot see any more, because it was erased or moved to another one. What is in the trash still has
-- its row in `items`.
create table gone (
    item     uuid not null,
    audience uuid not null references audiences,
    changed  xid8 not null default pg_current_xact_id(),
    primary key (item, audience)
);
create index on gone (audience, changed);

create function note_gone() returns trigger language plpgsql as $$
begin
    insert into gone (item, audience) values (old.id, old.audience)
    on conflict (item, audience) do update set changed = pg_current_xact_id();
    return null;
end $$;
create trigger note_deleted after delete on items for each row execute function note_gone();
create trigger note_moved after update of audience on items for each row
    when (old.audience <> new.audience) execute function note_gone();
