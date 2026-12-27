-- How often reading it has begun without coming to an end, because the hub stopped.
alter table papers add column starts smallint not null default 0;
comment on column papers.starts is 'Kept by the hub: how often it began to read this without coming to an end.';
