-- Chores were a page of their own once. They keep their ids, which others may have written down.
insert into to_dos (id, list, name, who, due, done_at, created_at)
select c.id, (select l.id from to_do_lists l join entities t using (id) order by t.name <> 'Chores', t.created_at limit 1),
       t.name, c.who, c.due, c.done_at, t.created_at
from chores c join entities t using (id);

-- The table stays as it was, only somewhere else, because somebody may have added more to it.
create schema if not exists former;
comment on schema former is 'Tables of earlier versions of the hub, as they were when their rows were moved. Nothing uses them any more.';
alter table chores add column if not exists entity_name text;
update chores c set entity_name = t.name from entities t where t.id = c.id;
do $$
declare tied name;
begin
    for tied in select conname from pg_constraint
        where conrelid = 'chores'::regclass and contype = 'f' and confrelid = 'entities'::regclass
    loop
        execute format('alter table chores drop constraint %I', tied);
    end loop;
end
$$;
alter table chores add constraint chores_moved foreign key (id) references to_dos on delete cascade;
delete from entities where id in (select id from chores);
alter table chores set schema former;
