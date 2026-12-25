-- Packing lists were a page of their own once.
insert into to_do_lists (id, kind, event, starts, ends) select id, 'packing', event, starts, ends from packing_lists;
update entities set kind = 'list' where id in (select id from packing_lists);
insert into to_dos (id, list, name, who, done_at, created_at)
select id, list, name, who, packed_at, created_at from packing_items where list is not null;

-- The tables stay as they were, only somewhere else, because somebody may have added more to them.
create schema if not exists former;
comment on schema former is 'Tables of earlier versions of the hub, as they were when their rows were moved. Nothing uses them any more.';
alter table packing_items set schema former;
alter table packing_lists set schema former;
