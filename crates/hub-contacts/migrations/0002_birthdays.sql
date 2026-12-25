-- The birthdays of contacts are in the calendar with those of the family. If somebody has changed the view that the
-- calendar shows, it stays the way they made it.
do $$
begin
    if to_regclass('calendar_birthdays') is not null then
        create temporary view calendar_birthdays_before as
        select e.id, e.name || ' turns {years}' as title, p.birthday as day, true as yearly
        from people p join entities e on e.id = p.id
        where p.birthday is not null;
        if pg_get_viewdef('calendar_birthdays'::regclass) <> pg_get_viewdef('calendar_birthdays_before'::regclass) then
            drop view calendar_birthdays_before;
            return;
        end if;
        drop view calendar_birthdays_before;
    end if;
    create or replace view calendar_birthdays as
    select e.id, e.name || ' turns {years}' as title, p.birthday as day, true as yearly
    from people p join entities e on e.id = p.id
    where p.birthday is not null
    union all
    select e.id, e.name || ' turns {years}', c.birthday, true
    from contacts c join entities e on e.id = c.id
    where c.birthday is not null and not exists (select from people p where p.id = c.id);
end $$;
