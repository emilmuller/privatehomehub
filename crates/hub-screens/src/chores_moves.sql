-- Chores were a page of their own once. They keep their ids, which others may have written down.
insert into to_dos (id, list, name, who, due, done_at, created_at)
select c.id, (select l.id from to_do_lists l join entities t using (id) order by t.name <> 'Chores', t.created_at limit 1),
       t.name, c.who, c.due, c.done_at, t.created_at
from chores c join entities t using (id);
delete from entities where id in (select id from chores);
drop table chores;
