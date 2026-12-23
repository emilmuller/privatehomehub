-- Photos that move. Phones store the movement inside the photo, or, like iPhones, in a video of its own. Such a video
-- stays a file like any other, so that programs which keep files here still find what they brought. But Photos shows
-- one photo, and whatever happens to it there happens to its video too.

-- What an iPhone writes into both.
alter table items add column live_name text;
-- Where in the photo its video is.
alter table items add column motion_at bigint;
alter table items add column motion_len bigint;
-- The part or video that shows how this photo moves. Only `find_motion` sets it.
alter table items add column motion uuid references items on delete set null;

create function stem(name text) returns text language sql immutable parallel safe
    return lower(regexp_replace(name, '\.[^.]*$', ''));

create index on items (motion) where motion is not null;
create index on items (audience, live_name) where live_name is not null;
create index on items (audience, stem(name)) where kind in ('photo', 'video');

create function motion_of(photo items) returns uuid language sql stable as $$
    select id from (
        select m.id, m.name, 1 as choice from items m
        where m.parent = photo.id and m.kind = 'part' and m.mime like 'video/%'
        union all
        select v.id, v.name, 2 from items v
        where v.audience = photo.audience and v.live_name = photo.live_name and v.kind = 'video'
          and v.trashed_at is null and v.parent is not distinct from photo.parent and v.uploaded_by = photo.uploaded_by
        union all
        -- Some programs lose what the iPhone wrote. Then it takes the same name, the same moment and a short video.
        select v.id, v.name, 3 from items v
        where v.audience = photo.audience and stem(v.name) = stem(photo.name) and v.kind = 'video'
          and v.trashed_at is null and v.parent is not distinct from photo.parent and v.uploaded_by = photo.uploaded_by
          and v.seconds <= 4 and abs(extract(epoch from v.taken_at - photo.taken_at)) <= 5
          and (v.live_name is null or photo.live_name is null) and photo.motion_at is null
    ) found
    order by choice, stem(name) <> stem(photo.name), id limit 1
$$;

create function find_motion() returns trigger language plpgsql as $$
declare
    photo items;
    found uuid;
begin
    for photo in
        select p.* from items p where p.id = new.id and p.kind = 'photo'
        union
        select p.* from items p where new.kind in ('video', 'part') and p.kind = 'photo' and p.trashed_at is null
            and (p.motion = new.id or p.id = new.parent
                 or (p.audience = new.audience and p.live_name = new.live_name)
                 or (p.audience = new.audience and stem(p.name) = stem(new.name)))
    loop
        -- In the trash it keeps its video, so that both can come back.
        found := case when photo.trashed_at is null then motion_of(photo) else photo.motion end;
        if found is distinct from photo.motion then
            update items set motion = found where id = photo.id;
        end if;
        -- Whether the wall shows the video has changed too.
        if photo.id = new.id or found is distinct from photo.motion then
            update items set changed = pg_current_xact_id()
            where id in (found, photo.motion) and changed <> pg_current_xact_id();
        end if;
    end loop;
    return null;
end $$;
create trigger find_motion_of_new after insert on items for each row
    when (new.kind in ('photo', 'video', 'part')) execute function find_motion();
create trigger find_motion after update of audience, parent, kind, name, blob, live_name, taken_at, trashed_at
    on items for each row when (new.kind in ('photo', 'video', 'part')) execute function find_motion();

drop trigger note_change on items;
create trigger note_change before update on items for each row
    when ((old.audience, old.parent, old.kind, old.name, old.blob, old.taken_at, old.trashed_at, old.out_of_photos,
           old.motion)
        is distinct from
        (new.audience, new.parent, new.kind, new.name, new.blob, new.taken_at, new.trashed_at, new.out_of_photos,
         new.motion))
    execute function note_change();

-- Videos that are only there to make a photo move.
create view motions as select motion as id from items where motion is not null and trashed_at is null;
