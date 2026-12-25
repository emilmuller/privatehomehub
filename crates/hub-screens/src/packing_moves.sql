-- Packing lists were a page of their own once.
insert into to_do_lists (id, kind, event, starts, ends) select id, 'packing', event, starts, ends from packing_lists;
update entities set kind = 'list' where id in (select id from packing_lists);
insert into to_dos (id, list, name, who, done_at, created_at)
select id, list, name, who, packed_at, created_at from packing_items where list is not null;
drop table packing_items, packing_lists;
