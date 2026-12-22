-- Whether the hub may ask a weather service about the area it is in. Only the owner decides that, so it is not in the
-- home database, where the AI could change it.
alter table hub add column weather boolean not null default false;
