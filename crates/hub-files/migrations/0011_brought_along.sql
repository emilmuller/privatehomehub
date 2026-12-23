-- What people brought along from other services, so that they can do it again at any time. Whatever they deleted here
-- stays deleted, and what they changed here stays as it is.
create table brought (
    -- The private one of the person who brought it, wherever the photo is now.
    audience uuid not null references audiences on delete cascade,
    -- Made from the content and the key of the audience. So it says nothing about a photo that is gone.
    mark     bytea not null check (octet_length(mark) = 32),
    -- Null once it is deleted for good.
    item     uuid references items on delete set null,
    -- Whether the other service told us what it knew about it.
    complete boolean not null,
    -- Albums it was put into, by the names they had there. Somebody may have taken it out again.
    albums   text[] not null default '{}',
    primary key (audience, mark)
);
create index on brought (item);

create table brought_albums (
    audience uuid not null references audiences on delete cascade,
    -- What it was called where it comes from. Here it may have another name by now.
    name     text not null,
    -- Null once it is deleted.
    album    uuid references albums on delete set null,
    primary key (audience, name)
);

-- Something that belongs to a photo, which is its parent: the original of an edited one, or how a live photo moves.
-- Moving, copying and deleting take it along like the content of a folder.
alter table items drop constraint items_kind_check;
alter table items add constraint items_kind_check check (kind in ('folder', 'photo', 'video', 'file', 'part'));

-- Nobody links to a part, so the home databases do not know about them.
create or replace function note_home_row() returns trigger language plpgsql as $$
declare
    kind text;
begin
    if tg_op = 'DELETE' or (tg_op = 'UPDATE' and old.audience <> new.audience) then
        update home_rows set present = false, version = version + 1 where id = old.id and audience = old.audience;
    end if;
    if tg_op = 'DELETE' then
        return null;
    end if;
    kind := case tg_table_name when 'albums' then 'album' else to_jsonb(new) ->> 'kind' end;
    if kind = 'part' then
        return null;
    end if;
    insert into home_rows (id, audience, kind, name, present) values (new.id, new.audience, kind, new.name, true)
    on conflict (id, audience) do update
        set kind = excluded.kind, name = excluded.name, present = true, version = home_rows.version + 1
        where (home_rows.kind, home_rows.name, home_rows.present) is distinct from (excluded.kind, excluded.name, true);
    return null;
end $$;
