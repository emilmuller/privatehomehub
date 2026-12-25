-- The hub has known who added something only since the last version. What it wrote down about the last 30 days says so for
-- more of it.
do $$
begin
    if to_regclass('hub.changes') is null then
        return;
    end if;
    update entities e set added_by = c.person
    from (
        select distinct on (became ->> 'id') became ->> 'id' as id, person
        from hub.changes where tab = 'entities' and was is null and undoes is null
        order by became ->> 'id', hub.changes.id
    ) c
    where e.added_by is null and c.person is not null and e.id::text = c.id;
end $$;
