-- What somebody knew they were showing when they shared it, such as the tables that a page reads. If it shows more later,
-- the other home waits until somebody has agreed to that too.
alter table shares add column shows text[] not null default '{}';
