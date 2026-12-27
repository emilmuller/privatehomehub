-- How often a call was started. More than once if the hub stopped in the middle of it.
alter table calls add column starts smallint not null default 0;
