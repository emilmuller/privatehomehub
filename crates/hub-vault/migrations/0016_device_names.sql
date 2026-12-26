-- The name that somebody has given a device stays when it signs in again and says what it's called.
alter table devices add column is_named boolean not null default false;
