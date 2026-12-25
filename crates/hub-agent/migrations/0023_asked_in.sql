-- Where somebody asked for what is planned, so that what they said there also counts when it is done.
alter table schedules add column asked_in uuid references conversations on delete set null;
