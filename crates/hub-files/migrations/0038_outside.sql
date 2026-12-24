-- Somebody who does not live here made it, as far as the hub knows. It belongs to the content, so that copies have it too.
-- What the family had already before it came from there stays theirs.
alter table blobs add column outside boolean not null default false;

create function find_outside() returns trigger language plpgsql as $$
begin
    perform say_found(i.audience, array_agg(i.id)) from items i where i.blob = new.id group by i.audience;
    return null;
end $$;
create trigger find_outside after update of outside on blobs for each row
    when (old.outside <> new.outside) execute function find_outside();

-- Marks these files with everything that is in them.
create function comes_from_outside(files uuid[]) returns void language sql as $$
    with recursive these as (
        select id, blob from items where id = any(files)
        union select i.id, i.blob from items i join these on i.parent = these.id where i.kind = 'enclosed'
    )
    update blobs b set outside = true
    where not b.outside and b.id in (select blob from these)
      and not exists (select from items i where i.blob = b.id and i.id not in (select id from these))
$$;
