-- A helper works for the assistant on the computer it runs on. It cannot ask the hub for anything else.
alter table devices add column is_helper boolean not null default false;
