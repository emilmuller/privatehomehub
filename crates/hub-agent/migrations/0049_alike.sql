-- The pages on which a keeper was asked about entries that belong into a table, with how many there were.
alter table tidying add alike text[] not null default '{}';
