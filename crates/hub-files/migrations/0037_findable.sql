-- Tells which files and albums somebody may find differently now, so that the search for everything reads them again. See
-- `findable.rs`. A message says whose they are and names up to 200 of them, or none if it could be any.
create function say_found(audience uuid, ids uuid[]) returns void language plpgsql as $$
declare
    whose text;
begin
    select coalesce(a.owner::text, 'home') into whose from audiences a where a.id = audience;
    if cardinality(ids) > 5000 then
        perform pg_notify('findable', whose);
    else
        for n in 0 .. (cardinality(ids) - 1) / 200 loop
            perform pg_notify('findable', whose || ' ' || array_to_string(ids[n * 200 + 1 : n * 200 + 200], ','));
        end loop;
    end if;
end $$;

-- Something that moves from one audience to another concerns both.
create function find_items() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        perform say_found(audience, array_agg(id)) from new_rows group by audience;
    elsif tg_op = 'DELETE' then
        perform say_found(audience, array_agg(id)) from old_rows group by audience;
    else
        perform say_found(touched.audience, array_agg(touched.id)) from (
            with after as (
                     select id, audience, parent, kind, name, mime, blob, taken_at, location, trashed_at, stack, motion
                     from new_rows),
                 before as (
                     select id, audience, parent, kind, name, mime, blob, taken_at, location, trashed_at, stack, motion
                     from old_rows),
                 different as ((table after except table before) union all (table before except table after))
            select audience, id from different
            -- The video of a photo that moves is no video of its own.
            union select audience, motion from different where motion is not null
        ) touched group by touched.audience;
    end if;
    return null;
end $$;

create function find_albums() returns trigger language plpgsql as $$
begin
    if tg_op <> 'INSERT' then perform say_found(audience, array_agg(id)) from old_rows group by audience; end if;
    if tg_op <> 'DELETE' then perform say_found(audience, array_agg(id)) from new_rows group by audience; end if;
    return null;
end $$;

-- For what belongs to an item. When the item itself is deleted, it has said so.
create function find_items_of() returns trigger language plpgsql as $$
begin
    if tg_op <> 'INSERT' then
        perform say_found(i.audience, array_agg(distinct i.id)) from old_rows r join items i on i.id = r.item group by i.audience;
    end if;
    if tg_op <> 'DELETE' then
        perform say_found(i.audience, array_agg(distinct i.id)) from new_rows r join items i on i.id = r.item group by i.audience;
    end if;
    return null;
end $$;

do $$
declare
    it record;
begin
    for it in
        select * from (values ('items', 'find_items'), ('albums', 'find_albums'), ('album_items', 'find_items_of'),
                              ('tags', 'find_items_of'), ('comments', 'find_items_of'), ('enclosed', 'find_items_of'))
            as it (tab, does)
    loop
        execute format(
            'create trigger find_new after insert on %1$s referencing new table as new_rows '
            'for each statement execute function %2$s();'
            'create trigger find_changed after update on %1$s referencing old table as old_rows new table as new_rows '
            'for each statement execute function %2$s();'
            'create trigger find_gone after delete on %1$s referencing old table as old_rows '
            'for each statement execute function %2$s()', it.tab, it.does);
    end loop;
end $$;

-- Somebody has read what is written in it.
create function find_texts() returns trigger language plpgsql as $$
begin
    perform say_found(i.audience, array_agg(i.id)) from items i where i.blob = new.source group by i.audience;
    return null;
end $$;
create trigger find_read after update of version on texts for each row execute function find_texts();

-- What other homes share is there for everybody here.
create function find_elsewhere() returns trigger language plpgsql as $$
begin
    perform pg_notify('findable', 'home ' || case when tg_op = 'DELETE' then old.id else new.id end);
    return null;
end $$;
create trigger find after insert or update of name or delete on albums_elsewhere
    for each row execute function find_elsewhere();
