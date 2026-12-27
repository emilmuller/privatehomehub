-- Files that somebody uploaded without saying where they belong. The assistant of that person puts them away.
alter table items add unsorted_at timestamptz;
alter table items add unsorted_by uuid;
create index on items (unsorted_by, unsorted_at) where unsorted_at is not null;

-- What a file is, in a sentence that the assistant or a person wrote.
alter table items add about text not null default '';

-- It is found by that as well.
create or replace function find_items() returns trigger language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        perform say_found(audience, array_agg(id)) from new_rows group by audience;
    elsif tg_op = 'DELETE' then
        perform say_found(audience, array_agg(id)) from old_rows group by audience;
    else
        perform say_found(touched.audience, array_agg(touched.id)) from (
            with after as (
                     select id, audience, parent, kind, name, mime, blob, taken_at, location, trashed_at, stack, motion,
                            about
                     from new_rows),
                 before as (
                     select id, audience, parent, kind, name, mime, blob, taken_at, location, trashed_at, stack, motion,
                            about
                     from old_rows),
                 different as ((table after except table before) union all (table before except table after))
            select audience, id from different
            -- The video of a photo that moves is no video of its own.
            union select audience, motion from different where motion is not null
        ) touched group by touched.audience;
    end if;
    return null;
end $$;
