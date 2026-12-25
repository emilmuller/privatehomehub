-- Whether everything that the task sends to someone waits for a yes, also where that is allowed for good.
alter table schedules add asks_first boolean not null default false;
