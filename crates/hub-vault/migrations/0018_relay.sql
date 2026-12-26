-- The relay of its own through which others find the hub. Null for the public ones.
alter table hub add column relay text;
