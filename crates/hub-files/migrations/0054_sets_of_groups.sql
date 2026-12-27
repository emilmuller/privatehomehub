-- The photos of a set are those of the household, and if only a group sees the set, also those of the group.
alter table sets add column audience uuid references audiences on delete cascade;
