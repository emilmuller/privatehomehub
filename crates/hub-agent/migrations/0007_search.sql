-- The search has an index of its own now, in hub-index.
drop table vectors;
alter table entries drop column search;
alter table memories drop column search;
