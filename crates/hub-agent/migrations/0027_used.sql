-- The tools that a task needed the last times, which are there from the start this time.
alter table conversations add column used text[] not null default '{}';
