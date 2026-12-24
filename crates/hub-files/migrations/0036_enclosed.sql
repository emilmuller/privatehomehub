-- Pictures, charts and files that are in a document. Each is an item with the document as its parent. So it belongs to
-- the same people, and is moved, copied, trashed and erased together with the document.
alter table items drop constraint items_kind_check;
alter table items add constraint items_kind_check
    check (kind in ('folder', 'photo', 'video', 'file', 'part', 'enclosed') and (kind <> 'enclosed' or parent is not null));

create table enclosed (
    item  uuid primary key references items on delete cascade,
    -- Its place among the others in the document.
    nr    integer not null,
    -- Where it is, counted from 1. It may be on several, or nobody can tell.
    pages integer[] not null default '{}',
    -- The heading or the name of the sheet above it.
    under text,
    -- Its caption and description.
    about text not null default '',
    -- What is written in it, if the document knows. Otherwise somebody has to look, see `texts`.
    words text
);

-- Which files somebody has looked into, to take out what is in them.
create table taken_apart (
    item    uuid primary key references items on delete cascade,
    -- The version of the reader that did it. 0 while nobody has managed to.
    version integer not null default 0,
    tries   integer not null default 0
);

-- Something else in the file, or another ending of its name, may mean something else within it. What is still in there
-- keeps its id.
create function take_apart_again() returns trigger language plpgsql as $$
begin
    delete from taken_apart where item = new.id;
    if new.kind not in ('file', 'enclosed') then
        delete from items where parent = new.id and kind = 'enclosed';
    end if;
    return null;
end $$;
create trigger take_apart_again after update of kind, blob, name on items for each row
    when (old.kind in ('file', 'enclosed')
          and (old.kind <> new.kind or old.blob is distinct from new.blob and old.audience = new.audience
               or substring(old.name from '\.[^.]*$') is distinct from substring(new.name from '\.[^.]*$')))
    execute function take_apart_again();

-- Nobody links to these either: the document is what the home databases know about.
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
    if kind in ('part', 'enclosed') then
        return null;
    end if;
    insert into home_rows (id, audience, kind, name, present) values (new.id, new.audience, kind, new.name, true)
    on conflict (id, audience) do update
        set kind = excluded.kind, name = excluded.name, present = true, version = home_rows.version + 1
        where (home_rows.kind, home_rows.name, home_rows.present) is distinct from (excluded.kind, excluded.name, true);
    return null;
end $$;
